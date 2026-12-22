#!/usr/bin/env python3
"""Clean-room LA7-5G init *.rc dependency graph builder & debloat validator.

Validates Tier 1/2 debloat service lists in apps/api/src/services/debloat.rs against
contracts/oem-init-graph.json (critical, vital/transitive onrestart, kted/skte, protected).
"""

from __future__ import annotations

import argparse
import json
import re
import shlex
import sys
from collections import deque
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_GRAPH = REPO_ROOT / "contracts" / "oem-init-graph.json"
DEFAULT_DEBLOAT_RS = REPO_ROOT / "apps" / "api" / "src" / "services" / "debloat.rs"

VITAL_SERVICES = frozenset({
    "zygote", "zygote64", "zygote_secondary", "netd", "rild", "mtkfusionrild",
    "surfaceflinger", "servicemanager", "hwservicemanager", "vold",
})
KTED_CONTRACT_SERVICES = frozenset({"kted", "kteexeccmd", "kteexeccmd1"})
RESTART_ACTIONS = frozenset({"restart", "start", "stop", "class_restart", "class_reset", "class_stop"})
CLASS_ACTIONS = frozenset({"class_restart", "class_reset", "class_stop"})

MAC_RE = re.compile(r"\b(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}\b")
LONG_NUM_RE = re.compile(r"\b\d{14,}\b")
PROP_SAFE_RE = re.compile(r"^[A-Za-z0-9._:/=*,+-]{1,96}$")
TARGET_DEF_RE = re.compile(
    r'TargetDef\s*\{\s*id:\s*"([^"]+)"\s*,\s*kind:\s*"([^"]+)"\s*,\s*tier:\s*(\d+)\s*,'
    r'\s*title:\s*"[^"]*"\s*,\s*pss_mb:\s*([0-9.]+)',
    re.DOTALL,
)
PROTECTED_FN_RE = re.compile(r"pub\s+fn\s+is_protected_daemon\s*\([^)]*\)\s*->\s*bool\s*\{(.*?)\n\}", re.DOTALL)
QUOTED_STR_RE = re.compile(r'"([^"]+)"')


def _tokenize_rc_line(line: str) -> list[str]:
    try:
        return shlex.split(line, comments=True, posix=True)
    except ValueError:
        stripped = line.split("#", 1)[0].strip()
        return stripped.split() if stripped else []


def _scrub(value: str) -> str:
    return LONG_NUM_RE.sub("<ID>", MAC_RE.sub("<MAC>", value))


def _parse_onrestart(tokens: list[str]) -> dict[str, str]:
    if not tokens:
        return {"action": "unknown", "target": ""}
    action = tokens[0]
    if action in RESTART_ACTIONS | {"class_start", "setprop", "write"}:
        return {"action": action, "target": _scrub(tokens[1] if len(tokens) > 1 else "")}
    if action.startswith("exec"):
        binary = tokens[tokens.index("--") + 1] if "--" in tokens and tokens.index("--") + 1 < len(tokens) else (tokens[-1] if len(tokens) > 1 else "")
        return {"action": "exec", "target": _scrub(binary)}
    return {"action": _scrub(action), "target": ""}


def _sanitize_event(event_tokens: list[str]) -> str:
    joined = " ".join(event_tokens)
    if joined.startswith("property:") and "=" in joined:
        key, val = joined.split("=", 1)
        return _scrub(f"{key}={val}") if PROP_SAFE_RE.match(val) else f"{key}=<REDACTED>"
    return _scrub(joined)


def generate_graph(init_rc_dir: Path) -> dict[str, Any]:
    """Parse pulled *.rc files into a clean-room JSON graph (no raw lines)."""
    if not init_rc_dir.is_dir():
        raise FileNotFoundError(f"init-rc directory not found: {init_rc_dir}")

    rc_files = sorted(init_rc_dir.rglob("*.rc"))
    services: dict[str, dict[str, Any]] = {}
    imports: list[tuple[str, str]] = []
    wpa_conf_rel = "vendor/etc/wifi/wpa_supplicant.conf"
    wpa_present = (init_rc_dir / wpa_conf_rel).is_file()

    def ensure_service(name: str) -> dict[str, Any]:
        return services.setdefault(name, {
            "files": set(), "binary": "", "has_dynamic_arg_exec": False, "class": set(),
            "user": None, "group": [], "critical": False, "oneshot": False,
            "disabled": False, "override": False, "sockets": [], "onrestart_actions": [], "triggered_by": [],
        })

    for rc_path in rc_files:
        rel = rc_path.relative_to(init_rc_dir).as_posix()
        merged_lines: list[str] = []
        buf = ""
        for raw in rc_path.read_text(encoding="utf-8", errors="replace").splitlines():
            stripped = raw.rstrip()
            if stripped.endswith("\\"):
                buf += stripped[:-1] + " "
            else:
                merged_lines.append((buf + raw).strip())
                buf = ""
        if buf:
            merged_lines.append(buf.strip())

        cur_service: str | None = None
        cur_event: str | None = None
        for line in merged_lines:
            if not line or line.startswith("#"):
                continue
            tokens = _tokenize_rc_line(line)
            if not tokens:
                continue
            head = tokens[0]
            if head == "import" and len(tokens) > 1:
                imports.append((rel, _scrub(tokens[1])))
                cur_service = cur_event = None
            elif head == "service" and len(tokens) >= 3:
                svc_name, binary, args = tokens[1], _scrub(tokens[2]), tokens[3:]
                entry = ensure_service(svc_name)
                entry["files"].add(rel)
                if not entry["binary"] or "override" not in args:
                    entry["binary"] = binary
                if any("${" in a for a in args):
                    entry["has_dynamic_arg_exec"] = True
                cur_service, cur_event = svc_name, None
            elif head == "on" and len(tokens) >= 2:
                cur_service, cur_event = None, _sanitize_event(tokens[1:])
            elif cur_service is not None:
                entry = ensure_service(cur_service)
                if head == "class":
                    entry["class"].update(_scrub(c) for c in tokens[1:])
                elif head == "user" and len(tokens) > 1:
                    entry["user"] = _scrub(tokens[1])
                elif head == "group" and len(tokens) > 1:
                    for g in (_scrub(x) for x in tokens[1:]):
                        if g not in entry["group"]:
                            entry["group"].append(g)
                elif head in {"critical", "oneshot", "disabled", "override"}:
                    entry[head] = True
                elif head == "socket" and len(tokens) >= 4:
                    sock_meta = {
                        "name": _scrub(tokens[1]), "type": _scrub(tokens[2]), "perm": _scrub(tokens[3]),
                        "user": _scrub(tokens[4]) if len(tokens) > 4 else "",
                        "group": _scrub(tokens[5]) if len(tokens) > 5 else "",
                    }
                    if sock_meta not in entry["sockets"]:
                        entry["sockets"].append(sock_meta)
                elif head == "onrestart" and len(tokens) > 1:
                    act = _parse_onrestart(tokens[1:])
                    if act not in entry["onrestart_actions"]:
                        entry["onrestart_actions"].append(act)
            elif cur_event is not None and head in {"start", "stop", "restart"} and len(tokens) > 1:
                entry = ensure_service(tokens[1])
                trig = {"event": cur_event, "action": head}
                if trig not in entry["triggered_by"]:
                    entry["triggered_by"].append(trig)

    known_relpaths = {f"/{p.relative_to(init_rc_dir).as_posix()}" for p in rc_files}
    missing_imports = [
        {"from": src_rel, "target": imp_target}
        for src_rel, imp_target in sorted(set(imports))
        if "${" not in imp_target and not imp_target.endswith("/") and imp_target not in known_relpaths
    ]
    serialized = {
        name: {
            **s,
            "files": sorted(s["files"]),
            "class": sorted(s["class"]),
            "triggered_by": sorted(s["triggered_by"], key=lambda item: (item["event"], item["action"])),
        }
        for name, s in sorted(services.items())
    }
    kted = serialized.get("kted", {})
    return {
        "schema_version": 1,
        "source": "clean-room metadata extracted from LA7-5G init *.rc files (no raw OEM lines, secrets, MACs, or PII)",
        "summary": {
            "rc_file_count": len(rc_files),
            "service_count": len(serialized),
            "critical_service_count": sum(1 for s in serialized.values() if s["critical"]),
            "onrestart_service_count": sum(1 for s in serialized.values() if s["onrestart_actions"]),
            "missing_import_count": len(missing_imports),
        },
        "wpa_supplicant_config": {
            "present_path": f"/{wpa_conf_rel}" if wpa_present else None,
            "absent_legacy_path": "/system/etc/wifi/wpa_supplicant.conf",
        },
        "kted_contract": {
            "service_name": "kted",
            "source_rc": kted.get("files", [None])[0] if kted.get("files") else None,
            "binary": kted.get("binary", "/system/bin/kted"),
            "class": kted.get("class", []),
            "user": kted.get("user"),
            "group": kted.get("group", []),
            "critical": kted.get("critical", False),
            "oneshot": kted.get("oneshot", False),
            "disabled": kted.get("disabled", False),
            "socket_path": "/data/skte",
            "socket_declared_in_rc": any("skte" in sk["name"] for sk in kted.get("sockets", [])),
            "binder_service": "kte.nativeserver",
            "exec_services": [n for n in ("kteexeccmd", "kteexeccmd1") if n in serialized],
            "exec_rc": serialized.get("kteexeccmd", {}).get("files", [None])[0],
            "exec_triggers": sorted({
                t["event"] for n in ("kteexeccmd", "kteexeccmd1")
                for t in serialized.get(n, {}).get("triggered_by", [])
            }),
            "dangling_imports": [m["target"] for m in missing_imports if "kte" in m["from"].lower()],
            "protected_paths": ["/system/bin/kted", "/system/bin/ktecmdexec", "/data/skte"],
        },
        "missing_imports": missing_imports,
        "services": serialized,
    }


def load_debloat_policy(debloat_rs: Path) -> tuple[list[dict[str, Any]], set[str], tuple[str, ...]]:
    """Extract DEBLOAT_CATALOG and is_protected_daemon() from debloat.rs."""
    src = debloat_rs.read_text(encoding="utf-8")
    catalog = [
        {"id": m.group(1), "kind": m.group(2), "tier": int(m.group(3)), "pss_mb": float(m.group(4))}
        for m in TARGET_DEF_RE.finditer(src)
    ]
    if not catalog:
        raise ValueError(f"failed to parse DEBLOAT_CATALOG from {debloat_rs}")
    fn_match = PROTECTED_FN_RE.search(src)
    if not fn_match:
        raise ValueError(f"failed to parse is_protected_daemon() from {debloat_rs}")
    fn_body = fn_match.group(1)
    prefix_set = set(re.findall(r'starts_with\(\s*"([^"]+)"\s*\)', fn_body))
    exact_names = {s for s in QUOTED_STR_RE.findall(fn_body.split("starts_with", 1)[0]) if s not in prefix_set}
    return catalog, exact_names, tuple(sorted(prefix_set))


def is_protected(svc: str, exact: set[str], prefixes: tuple[str, ...]) -> bool:
    return svc in exact or svc.startswith(prefixes)


def _build_class_index(services: dict[str, Any]) -> dict[str, list[str]]:
    class_index: dict[str, list[str]] = {}
    for svc_name, meta in services.items():
        for cls in meta.get("class", []):
            class_index.setdefault(cls, []).append(svc_name)
    return class_index


def _expand_onrestart_targets(
    svc_meta: dict[str, Any],
    services: dict[str, Any],
    class_index: dict[str, list[str]],
) -> list[tuple[str, str]]:
    expanded: list[tuple[str, str]] = []
    for item in svc_meta.get("onrestart_actions", []):
        action, target = item.get("action", ""), item.get("target", "")
        if action in {"restart", "start", "stop"} and target:
            expanded.append((action, target))
        elif action in CLASS_ACTIONS and target:
            expanded.extend((action, m) for m in class_index.get(target, []) if m in services)
        elif action == "write" and "/data/skte" in target:
            expanded.append(("write", target))
    return expanded


def validate_graph_integrity(graph: dict[str, Any]) -> list[str]:
    """Ensure the graph has real LA7-5G hazards so an empty graph cannot pass."""
    errors: list[str] = []
    services = graph.get("services", {})
    if len(services) < 50:
        errors.append(f"oem-init-graph.json unexpectedly small ({len(services)} services < 50)")
    kted = graph.get("kted_contract", {})
    if kted.get("service_name") != "kted" or "kted" not in services:
        errors.append("oem-init-graph.json missing kted_contract / kted service")
    elif services["kted"].get("oneshot") or services["kted"].get("disabled"):
        errors.append("kted unexpectedly marked oneshot/disabled in graph")
    if "zygote" not in {a.get("target") for a in services.get("zygote_secondary", {}).get("onrestart_actions", [])}:
        errors.append("oem-init-graph.json missing expected zygote_secondary onrestart->zygote trap")
    sf = services.get("surfaceflinger", {})
    if not sf or (not sf.get("critical") and "zygote" not in {a.get("target") for a in sf.get("onrestart_actions", [])}):
        errors.append("oem-init-graph.json missing expected surfaceflinger critical/onrestart trap")
    return errors


def validate_debloat_services(
    debloat_services: list[str],
    graph: dict[str, Any],
    protected_exact: set[str],
    protected_prefixes: tuple[str, ...],
    class_index: dict[str, list[str]] | None = None,
) -> tuple[list[str], list[str]]:
    """Validate debloated init_service names. Returns (errors, warnings)."""
    services: dict[str, Any] = graph.get("services", {})
    if class_index is None:
        class_index = _build_class_index(services)
    errors = validate_graph_integrity(graph)
    warnings: list[str] = []

    for svc in sorted(set(debloat_services)):
        if is_protected(svc, protected_exact, protected_prefixes):
            errors.append(f"[protected] {svc} matches is_protected_daemon()")
        if svc in KTED_CONTRACT_SERVICES:
            errors.append(f"[kted-contract] {svc} is part of the kted /data/skte root launch contract")
        if svc in VITAL_SERVICES:
            errors.append(f"[vital] {svc} is a vital system service and cannot be debloated")

        meta = services.get(svc)
        if meta is None:
            warnings.append(f"[absent] {svc} not found in oem-init-graph.json (may live outside pulled *.rc)")
            continue
        if meta.get("critical"):
            errors.append(f"[critical] {svc} is marked `critical` in {meta.get('files', [])}")

        visited = {svc}
        queue: deque[tuple[str, list[str]]] = deque([(svc, [svc])])
        while queue:
            cur, path = queue.popleft()
            cur_meta = services.get(cur)
            if not cur_meta:
                continue
            for action, target in _expand_onrestart_targets(cur_meta, services, class_index):
                if action == "write" and "/data/skte" in target:
                    errors.append(f"[kted-contract] {svc} triggers /data/skte mutation: {' -> '.join(path + [f'write:{target}'])}")
                    continue
                if target in KTED_CONTRACT_SERVICES:
                    errors.append(f"[kted-contract] {svc} breaks kted contract via onrestart: {' -> '.join(path + [f'{action}:{target}'])}")
                if target in VITAL_SERVICES:
                    errors.append(f"[onrestart-vital] {svc} triggers vital service via onrestart: {' -> '.join(path + [f'{action}:{target}'])}")
                if target in services and target not in visited and action in RESTART_ACTIONS:
                    visited.add(target)
                    queue.append((target, path + [f"{action}:{target}"]))

    return errors, warnings


def run_self_test(
    base_services: list[str],
    graph: dict[str, Any],
    protected_exact: set[str],
    protected_prefixes: tuple[str, ...],
    class_index: dict[str, list[str]] | None = None,
) -> int:
    """Negative-control suite proving hazards fail validation."""
    services = graph.get("services", {})
    if class_index is None:
        class_index = _build_class_index(services)
    base_errors, _ = validate_debloat_services(base_services, graph, protected_exact, protected_prefixes, class_index)
    if base_errors:
        print("SELF-TEST FAIL: baseline debloat list already has errors:", file=sys.stderr)
        for err in base_errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    transitive_probe = "vendor.hwcomposer-2-1"
    if transitive_probe not in services:
        for name, meta in sorted(services.items()):
            if name not in VITAL_SERVICES and name not in KTED_CONTRACT_SERVICES and any(
                a.get("target") in VITAL_SERVICES for a in meta.get("onrestart_actions", [])
            ):
                transitive_probe = name
                break

    cases = [
        ("zygote_secondary", ["onrestart-vital", "vital"]),
        ("surfaceflinger", ["vital", "onrestart-vital", "protected"]),
        ("kted", ["kted-contract", "protected"]),
        (transitive_probe, ["onrestart-vital"]),
    ]
    all_ok = True
    for bad_svc, expected_tags in cases:
        errs, _ = validate_debloat_services(list(base_services) + [bad_svc], graph, protected_exact, protected_prefixes, class_index)
        if not errs or not any(f"[{t}]" in e for t in expected_tags for e in errs):
            print(f"SELF-TEST FAIL: simulated '{bad_svc}' was NOT caught (expected tags={expected_tags}, got={errs})", file=sys.stderr)
            all_ok = False
        else:
            print(f"SELF-TEST PASS: simulated '{bad_svc}' rejected ({len(errs)} error(s); sample: {errs[0]})")

    if not all_ok:
        return 1
    print(f"Self-test passed ({len(cases)}/{len(cases)} negative controls rejected).")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate LA7-5G debloat services against clean-room init *.rc graph.")
    parser.add_argument("--graph", type=Path, default=DEFAULT_GRAPH, help="Path to oem-init-graph.json")
    parser.add_argument("--debloat-rs", type=Path, default=DEFAULT_DEBLOAT_RS, help="Path to apps/api/src/services/debloat.rs")
    parser.add_argument("--generate-graph", type=Path, metavar="INIT_RC_DIR", help="Generate clean-room oem-init-graph.json from pulled init-rc/ directory")
    parser.add_argument("--out", type=Path, default=DEFAULT_GRAPH, help="Output path for --generate-graph")
    parser.add_argument("--self-test", action="store_true", help="Run built-in negative control suite and exit 0 iff all hazards are caught")
    parser.add_argument("--check-and-self-test", action="store_true", help="Run normal validation AND negative-control self-test in a single process")
    parser.add_argument("--simulate-debloat", action="append", default=[], metavar="SERVICE", help="Simulate adding SERVICE to Tier 1/2 debloat list")
    args = parser.parse_args()

    if args.generate_graph is not None:
        graph = generate_graph(args.generate_graph)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(graph, indent=2, sort_keys=False) + "\n", encoding="utf-8")
        s = graph["summary"]
        print(
            f"Generated {args.out}: {s['rc_file_count']} rc files, {s['service_count']} services, "
            f"{s['critical_service_count']} critical, {s['onrestart_service_count']} with onrestart, "
            f"{s['missing_import_count']} missing imports."
        )
        return 0

    if not args.graph.is_file():
        print(f"ERROR: graph file not found: {args.graph}", file=sys.stderr)
        return 2
    graph = json.loads(args.graph.read_text(encoding="utf-8"))
    catalog, protected_exact, protected_prefixes = load_debloat_policy(args.debloat_rs)
    t12_services = [d["id"] for d in catalog if d["kind"] == "init_service" and d["tier"] in {1, 2}]
    t12_apks = [d["id"] for d in catalog if d["kind"] == "apk" and d["tier"] in {1, 2}]
    class_index = _build_class_index(graph.get("services", {}))

    if args.self_test:
        return run_self_test(t12_services, graph, protected_exact, protected_prefixes, class_index)

    effective_services = list(t12_services) + list(args.simulate_debloat)
    errors, warnings = validate_debloat_services(effective_services, graph, protected_exact, protected_prefixes, class_index)
    for w in warnings:
        print(f"WARN: {w}")
    if errors:
        for e in errors:
            print(f"FAIL: {e}", file=sys.stderr)
        print(f"verify-rc-debloat FAILED ({len(errors)} error(s) across {len(effective_services)} init_service target(s)).", file=sys.stderr)
        return 1

    print(
        f"verify-rc-debloat PASSED: {len(t12_services)} Tier 1/2 init_service target(s) (+{len(t12_apks)} APK target(s)) "
        f"checked against {graph['summary']['service_count']} OEM services ({graph['summary']['rc_file_count']} *.rc files), "
        f"0 errors, {len(warnings)} warning(s)."
    )
    if args.check_and_self_test:
        return run_self_test(t12_services, graph, protected_exact, protected_prefixes, class_index)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
