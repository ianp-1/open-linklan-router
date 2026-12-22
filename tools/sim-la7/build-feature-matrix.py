#!/usr/bin/env python3
"""Aggregate Feature x Tier Coverage Matrix from OpenAPI, live coverage logs, and Tier 1-4 reports."""
import argparse
import json
import os
import re
import time


def load_json(path):
    if path and os.path.isfile(path):
        try:
            return json.load(open(path, "r", encoding="utf-8"))
        except Exception:
            return None
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo-root", required=True)
    parser.add_argument("--out-dir", required=True)
    args = parser.parse_args()

    spec = load_json(os.path.join(args.repo_root, "contracts", "openapi.json")) or {}
    allow_raw = load_json(os.path.join(args.repo_root, "contracts", "coverage-allowlist.json")) or {}
    allow_map = {e["op"]: e for e in allow_raw.get("allowlist", [])}

    netns = load_json(os.path.join(args.out_dir, "netns-report.json"))
    aarch64 = load_json(os.path.join(args.out_dir, "aarch64-report.json"))
    k414 = load_json(os.path.join(args.out_dir, "kernel414-report.json"))
    avd = load_json(os.path.join(args.out_dir, "avd-report.json"))
    cov = load_json(os.path.join(args.out_dir, "coverage-report.json"))
    audit = load_json(os.path.join(args.out_dir, "audit-report.json"))

    cov_statuses = (cov or {}).get("status_codes_by_op", {})
    sse_hit = set((cov or {}).get("sse_hit", []))

    # Extract iOS API paths referenced
    ios_paths = set()
    ios_dir = os.path.join(args.repo_root, "apps", "ios")
    for root, _, files in os.walk(ios_dir):
        if "Tests" in root:
            continue
        for fn in files:
            if not fn.endswith(".swift"):
                continue
            txt = open(os.path.join(root, fn), "r", encoding="utf-8", errors="ignore").read()
            for m in re.finditer(r'"(/api/[^"?]*)"', txt):
                p = re.sub(r"\\\([^)]*\)", "{param}", m.group(1)).rstrip("/")
                ios_paths.add(p)

    def norm_p(p):
        return re.sub(r"\{[^}]+\}", "{param}", p)

    openapi_rows = []
    for path, obj in sorted(spec.get("paths", {}).items()):
        for method in ("get", "post", "put", "patch", "delete"):
            if method not in obj:
                continue
            op = f"{method.upper()} {path}"
            info = obj[method]
            statuses = cov_statuses.get(op, [])
            allow_entry = allow_map.get(op)
            openapi_rows.append({
                "op": op,
                "tag": (info.get("tags") or ["untagged"])[0],
                "summary": info.get("summary", ""),
                "live_coverage_statuses": statuses,
                "covered_live": bool(statuses),
                "ios_referenced": norm_p(path) in ios_paths,
                "allowlisted_hil_only": bool(allow_entry),
                "hil_reason": allow_entry["reason"] if allow_entry else None,
            })

    sse_expected = sorted(
        spec.get("components", {})
        .get("schemas", {})
        .get("SseEvent", {})
        .get("discriminator", {})
        .get("mapping", {})
        .keys()
    )
    sse_rows = [
        {"event": ev, "covered_live": ev in sse_hit, "in_kernel414": ev == "Telemetry" and bool((k414 or {}).get("sse_ok"))}
        for ev in sse_expected
    ]

    irreducible_hil = [
        "MediaTek MT6877 modem DSP / md1img / mtkfusionrild carrier timing & live RF band/cell lock",
        "Physical eUICC AT+CGLA max chunk size & live carrier SM-DP+ TLS quirks",
        "MT6635 Wi-Fi radio firmware 5 GHz SCC CSA vs 2.4+5 GHz dynamic DBDC concurrency",
        "mt6360 PMIC Smart Charging cutoff at <100% SOC & thermal PA throttling",
        "musb-hdrc USB-C DRP / PD passthrough / eth0 dongle & travel-router rndis0 throughput",
        "Stock ROM traps: kted/ktecmdexec boot trigger, physical mtk-kpd side-button PhoneWindowManager, vendor system_server bindings",
    ]

    matrix = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "tiers": {
            "netns_ok": bool((netns or {}).get("ok")),
            "aarch64_ok": bool((aarch64 or {}).get("ok")),
            "kernel414_ok": bool((k414 or {}).get("ok")),
            "avd_ok": bool((avd or {}).get("ok")),
            "coverage_ok": bool((cov or {}).get("ok")),
            "audit_ok": bool((audit or {}).get("ok")),
        },
        "openapi_ops_total": len(openapi_rows),
        "openapi_ops_covered_live": sum(1 for r in openapi_rows if r["covered_live"]),
        "openapi_ops_allowlisted": sum(1 for r in openapi_rows if r["allowlisted_hil_only"]),
        "openapi_ops": openapi_rows,
        "sse_events": sse_rows,
        "surfaces": {
            "web": {
                "routes": ((audit or {}).get("summary", {}).get("web_routes", {}).get("app_routes", [])),
                "unreferenced_files": ((audit or {}).get("summary", {}).get("web_unreferenced_files", [])),
            },
            "lcd": {
                "java_files": ((audit or {}).get("summary", {}).get("lcd_java", {}).get("total", 0)),
                "avd_pages_captured": len(((avd or {}).get("lcd_captures", {}).get("dims", {}))),
                "avd_pss_kb": (avd or {}).get("lcd_total_pss_kb"),
            },
            "boot_stub": {
                "java_files": ((audit or {}).get("summary", {}).get("boot_stub_java", {}).get("total", 0)),
                "boot_receiver_ok": bool((avd or {}).get("boot_receiver_ok")),
                "sms_receiver_ok": bool((avd or {}).get("sms_receiver_ok")),
                "control_receiver_ok": bool((avd or {}).get("control_receiver_ok")),
            },
            "ios": (audit or {}).get("summary", {}).get("ios", {}),
        },
        "irreducible_hil_only": irreducible_hil,
    }

    out_path = os.path.join(args.out_dir, "feature-matrix.json")
    os.makedirs(args.out_dir, exist_ok=True)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(matrix, f, indent=2)
    print(f"[feature-matrix] wrote {out_path} ({matrix['openapi_ops_covered_live']}/{matrix['openapi_ops_total']} OpenAPI ops live, {sum(1 for e in sse_rows if e['covered_live'])}/{len(sse_rows)} SSE events live)")


if __name__ == "__main__":
    main()
