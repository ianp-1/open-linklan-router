#!/usr/bin/env python3
"""Verify all Java reflective lookups in boot-stub and lcd against OEM framework signatures.

Reads the clean-room descriptor manifest produced by extract-framework-manifest.py
(zero OEM JARs needed at CI time), scans every reflective call site across
apps/api/boot-stub/src/ and apps/lcd/src/, verifies class existence, member
name, JVM parameter descriptor, access flags, enum constants, and Proxy interface
constraints, and ensures no reflective call site is silently unmapped.
"""

from __future__ import annotations

import argparse
import copy
import json
import re
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
BOOT_STUB_DIR = SCRIPT_DIR.parent
REPO_ROOT = BOOT_STUB_DIR.parent.parent.parent

DEFAULT_MANIFEST = BOOT_STUB_DIR / "tests" / "oem-framework-signatures.json"
DEFAULT_SCAN_DIRS: Tuple[Path, ...] = (
    BOOT_STUB_DIR / "src",
    REPO_ROOT / "apps" / "lcd" / "src",
)

# Maps Java source type tokens to Android binary class names.
JAVA_TYPE_TO_DESC: Dict[str, str] = {
    "void": "V",
    "boolean": "Z",
    "byte": "B",
    "short": "S",
    "char": "C",
    "int": "I",
    "long": "J",
    "float": "F",
    "double": "D",
    "String": "Ljava/lang/String;",
    "Object": "Ljava/lang/Object;",
    "Executor": "Ljava/util/concurrent/Executor;",
    "InetAddress": "Ljava/net/InetAddress;",
    # Local variable Class<?> aliases used in reflective call sites:
    "softApClass": "Landroid/net/wifi/SoftApConfiguration;",
    "reqClass": "Landroid/net/TetheringManager$TetheringRequest;",
    "cbClass": "Landroid/net/TetheringManager$StartTetheringCallback;",
    "listenerClass": "Landroid/net/wifi/WifiManager$ActionListener;",
    "ipCfgClass": "Landroid/net/IpConfiguration;",
    "ipAssignClass": "Landroid/net/IpConfiguration$IpAssignment;",
    "proxyClass": "Landroid/net/IpConfiguration$ProxySettings;",
    "staticClass": "Landroid/net/StaticIpConfiguration;",
}

# Maps local Class<?> / receiver expressions in known methods to Android binary class names.
# Keyed by (filename, enclosing_receiver_expr) so new unmapped sites fail loudly.
RECEIVER_CLASSES: Dict[Tuple[str, str], str] = {
    ("BootReceiver.java", "sm"): "android.os.ServiceManager",
    ("BootReceiver.java", "sp"): "android.os.SystemProperties",
    ("ControlReceiver.java", "sm.getClass()"): "android.telephony.SubscriptionManager",
    ("ControlReceiver.java", "info.getClass()"): "android.telephony.SubscriptionInfo",
    ("ControlReceiver.java", "softApClass"): "android.net.wifi.SoftApConfiguration",
    ("ControlReceiver.java", "builderClass"): "android.net.wifi.SoftApConfiguration$Builder",
    ("ControlReceiver.java", "WifiManager.class"): "android.net.wifi.WifiManager",
    ("ControlReceiver.java", "tmClass"): "android.net.TetheringManager",
    ("ControlReceiver.java", "TelephonyManager.class"): "android.telephony.TelephonyManager",
    ("ControlReceiver.java", "cbClass"): "android.net.TetheringManager$StartTetheringCallback",
    ("WanBridge.java", "ipCfgClass"): "android.net.IpConfiguration",
    ("WanBridge.java", "ipAssignClass"): "android.net.IpConfiguration$IpAssignment",
    ("WanBridge.java", "proxyClass"): "android.net.IpConfiguration$ProxySettings",
    ("WanBridge.java", "staticClass"): "android.net.StaticIpConfiguration",
    ("WanBridge.java", "linkAddrClass"): "android.net.LinkAddress",
    ("WanBridge.java", "ethMgr.getClass()"): "android.net.EthernetManager",
    ("WanBridge.java", "WifiConfiguration.class"): "android.net.wifi.WifiConfiguration",
    ("WanBridge.java", "WifiConfiguration.KeyMgmt.class"): "android.net.wifi.WifiConfiguration$KeyMgmt",
    ("WanBridge.java", "WifiManager.class"): "android.net.wifi.WifiManager",
    ("WanBridge.java", "listenerClass"): "android.net.wifi.WifiManager$ActionListener",
    ("WanBridge.java", "LinkProperties.class"): "android.net.LinkProperties",
    ("WanBridge.java", "data.getClass()"): "android.net.CaptivePortalData",
    ("LcdActivity.java", "PowerManager.class"): "android.os.PowerManager",
}

# Disambiguates reused local variable names (like `builderClass`) by method line context.
SCOPED_RECEIVER_OVERRIDES: List[Tuple[str, str, str, str]] = [
    # (filename, surrounding_anchor_substring, receiver_expr, binary_class)
    ("ControlReceiver.java", "TetheringRequest$Builder", "builderClass", "android.net.TetheringManager$TetheringRequest$Builder"),
]

# Helper methods that forward string literals to reflection internally.
HELPER_DYNAMIC_SITES: Set[Tuple[str, str, str]] = {
    ("ControlReceiver.java", "cls", "getField"),
    ("WanBridge.java", "cls", "getMethod"),
    ("WanBridge.java", "cls", "getField"),
    ("WanBridge.java", "WifiConfiguration.class", "getField"),
    ("WanBridge.java", "WifiConfiguration.KeyMgmt.class", "getField"),
}

# Fallback group IDs: members in the same group only require >= 1 match (e.g.,
# Android version primary/fallback inside catch (NoSuchMethodException)).
FALLBACK_GROUPS: Dict[Tuple[str, str, str], str] = {
    ("android.net.wifi.WifiManager", "setSoftApConfiguration", "(Landroid/net/wifi/SoftApConfiguration;)"): "softap_set_cfg",
    ("android.net.wifi.WifiManager", "setApConfiguration", "(Landroid/net/wifi/SoftApConfiguration;Z)"): "softap_set_cfg",
    ("android.net.IpConfiguration", "setProxySettings", "(Landroid/net/IpConfiguration$ProxySettings;)"): "ipcfg_proxy",
    ("android.net.IpConfiguration", "proxySettings", ""): "ipcfg_proxy",
    ("android.net.IpConfiguration", "setIpAssignment", "(Landroid/net/IpConfiguration$IpAssignment;)"): "ipcfg_assign",
    ("android.net.IpConfiguration", "ipAssignment", ""): "ipcfg_assign",
    ("android.net.IpConfiguration", "setStaticIpConfiguration", "(Landroid/net/StaticIpConfiguration;)"): "ipcfg_static",
    ("android.net.IpConfiguration", "staticIpConfiguration", ""): "ipcfg_static",
    ("android.os.PowerManager", "wakeUp", "(JILjava/lang/String;)"): "pm_wakeup",
    ("android.os.PowerManager", "wakeUp", "(J)"): "pm_wakeup",
    ("android.os.PowerManager", "userActivity", "(JII)"): "pm_user_activity",
    ("android.os.PowerManager", "userActivity", "(JZ)"): "pm_user_activity",
    # Optional guarded API 30+/OEM fields with explicit catch fallbacks:
    ("android.net.wifi.SoftApConfiguration", "SECURITY_TYPE_WPA3_SAE_TRANSITION", ""): "softap_wpa3_transition",
    ("android.net.wifi.SoftApConfiguration", "SECURITY_TYPE_WPA3_SAE", ""): "softap_wpa3",
    ("android.net.wifi.WifiConfiguration", "SECURITY_TYPE_OPEN", ""): "wificfg_open",
    ("android.net.wifi.WifiConfiguration", "SECURITY_TYPE_OWE", ""): "wificfg_owe",
    ("android.net.wifi.WifiConfiguration", "SECURITY_TYPE_PSK", ""): "wificfg_psk",
    ("android.net.wifi.WifiConfiguration", "SECURITY_TYPE_SAE", ""): "wificfg_sae",
    ("android.net.wifi.WifiConfiguration", "requirePmf", ""): "wificfg_require_pmf",
    ("android.net.wifi.WifiConfiguration", "macRandomizationSetting", ""): "wificfg_mac_rand",
}

# Verified absent on LA7-5G (Android 11 / API 30) where caller catches NoSuchMethodException.
# Kept explicit and logged loudly so CI stays green without silently hiding hardware gaps.
KNOWN_ABSENT_OPTIONAL: Dict[Tuple[str, str, str], str] = {
    (
        "android.net.wifi.WifiManager",
        "setCountryCode",
        "(Ljava/lang/String;)",
    ): (
        "LA7-5G (Android 11 / API 30): absent from WifiManager/IWifiManager in framework-wifi.jar; "
        "SoftApIntentMapper.applyCountryCode catches NoSuchMethodException cleanly while "
        "apps/api enforces regulatory country via 'cmd wifi force-country-code enabled <CC>' + 'iw reg set'."
    ),
    (
        "android.net.wifi.SoftApConfiguration$Builder",
        "setClientIsolationEnabled",
        "(Z)",
    ): (
        "LA7-5G (Android 11 / API 30): absent from SoftApConfiguration$Builder in framework-wifi.jar; "
        "SoftApIntentMapper catches NoSuchMethodException cleanly while apps/api enforces AP isolation via "
        "LINKLAN_AP_ISOLATE iptables/ip6tables + hostapd_cli set ap_isolate (re-applied after restart)."
    ),
    (
        "android.net.wifi.SoftApConfiguration$Builder",
        "setApIsolationEnabled",
        "(Z)",
    ): (
        "LA7-5G (Android 11 / API 30): absent from SoftApConfiguration$Builder in framework-wifi.jar; "
        "SoftApIntentMapper catches NoSuchMethodException cleanly while apps/api enforces AP isolation via "
        "LINKLAN_AP_ISOLATE iptables/ip6tables + hostapd_cli set ap_isolate (re-applied after restart)."
    ),
}

# Regexes for reflective call sites in Java source (comments stripped first).
RE_FOR_NAME = re.compile(r'\bClass\.forName\(\s*"([^"]+)"\s*\)')
RE_GET_METHOD = re.compile(
    r'([A-Za-z0-9_.$]+(?:\(\))?)\s*\.\s*(getDeclaredMethod|getMethod)\(\s*([^)]*?)\s*\)',
    re.DOTALL,
)
RE_GET_CTOR = re.compile(
    r'([A-Za-z0-9_.$]+(?:\(\))?)\s*\.\s*(getDeclaredConstructor|getConstructor)\(\s*([^)]*?)\s*\)',
    re.DOTALL,
)
RE_GET_FIELD = re.compile(
    r'([A-Za-z0-9_.$]+(?:\(\))?)\s*\.\s*(getDeclaredField|getField)\(\s*([^)]*?)\s*\)',
    re.DOTALL,
)
RE_ENUM_VALUE_OF = re.compile(
    r'\bEnum\.valueOf\(\s*(?:\([^)]+\)\s*)?([A-Za-z0-9_.$]+)\s*,\s*"([^"]+)"\s*\)'
)
RE_PROXY_NEW = re.compile(
    r'\bProxy\.newProxyInstance\s*\([^;]*?new\s+Class(?:<\?>)?\[\]\s*\{\s*([A-Za-z0-9_.$]+)\s*\}',
    re.DOTALL,
)
RE_HELPER_CALLS = (
    (re.compile(r'\bgetIntFieldOrDefault\(\s*([A-Za-z0-9_.$]+)\s*,\s*"([^"]+)"\s*,'), "field", "ControlReceiver.java"),
    (
        re.compile(
            r'\bsetIpCfgProperty\(\s*([A-Za-z0-9_.$]+)\s*,\s*[^,]+\s*,\s*"([^"]+)"\s*,\s*"([^"]+)"\s*,\s*([A-Za-z0-9_.$]+)\.class|\bsetIpCfgProperty\(\s*([A-Za-z0-9_.$]+)\s*,\s*[^,]+\s*,\s*"([^"]+)"\s*,\s*"([^"]+)"\s*,\s*([A-Za-z0-9_.$]+)\s*,'
        ),
        "ipcfg_prop",
        "WanBridge.java",
    ),
    (re.compile(r'\btrySetSecurityParams\(\s*[^,]+\s*,\s*"([^"]+)"\s*\)'), "wificfg_sec", "WanBridge.java"),
    (re.compile(r'\bsetKeyMgmtField\(\s*[^,]+\s*,\s*"([^"]+)"\s*\)'), "wificfg_keymgmt", "WanBridge.java"),
)
RE_CONTENT_URI = re.compile(r'"(content://[^"]+)"')


@dataclass
class CheckResult:
    file: str
    line: int
    kind: str  # class | method | ctor | field | enum | proxy_interface | dynamic_helper
    target_class: str
    member: str
    param_desc: str
    status: str  # matched | fallback_absent | mismatched | unmapped
    detail: str = ""
    fallback_group: Optional[str] = None


@dataclass
class AuditReport:
    results: List[CheckResult] = field(default_factory=list)
    content_uris: List[Tuple[str, int, str]] = field(default_factory=list)

    @property
    def matched(self) -> int:
        return sum(1 for r in self.results if r.status == "matched")

    @property
    def fallback_absent(self) -> int:
        return sum(1 for r in self.results if r.status == "fallback_absent")

    @property
    def mismatched(self) -> int:
        return sum(1 for r in self.results if r.status == "mismatched")

    @property
    def unmapped(self) -> int:
        return sum(1 for r in self.results if r.status == "unmapped")

    @property
    def ok(self) -> bool:
        return self.mismatched == 0 and self.unmapped == 0


def strip_java_comments(text: str) -> str:
    """Replace comments with spaces/newlines while preserving line numbers."""
    out: List[str] = []
    i = 0
    n = len(text)
    in_str = False
    in_char = False
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if in_str:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(nxt)
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
        elif in_char:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(nxt)
                i += 2
                continue
            if ch == "'":
                in_char = False
            i += 1
        elif ch == "/" and nxt == "/":
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
        elif ch == "/" and nxt == "*":
            out.append("  ")
            i += 2
            while i < n and not (text[i] == "*" and (i + 1 < n and text[i + 1] == "/")):
                out.append("\n" if text[i] == "\n" else " ")
                i += 1
            if i + 1 < n:
                out.append("  ")
                i += 2
        else:
            if ch == '"':
                in_str = True
            elif ch == "'":
                in_char = True
            out.append(ch)
            i += 1
    return "".join(out)


def line_of(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def arg_token_to_desc(token: str) -> Optional[str]:
    t = re.sub(r"\s+", "", token)
    if not t:
        return None
    if t.endswith(".class"):
        t = t[:-6]
    if t in JAVA_TYPE_TO_DESC:
        return JAVA_TYPE_TO_DESC[t]
    return None


def resolve_receiver(filename: str, receiver: str, text: str, offset: int) -> Optional[str]:
    window_start = max(0, offset - 600)
    window = text[window_start:offset]
    for f_name, anchor, recv_expr, cls_name in SCOPED_RECEIVER_OVERRIDES:
        if f_name == filename and recv_expr == receiver and anchor in window:
            return cls_name
    if (filename, receiver) in RECEIVER_CLASSES:
        return RECEIVER_CLASSES[(filename, receiver)]
    # Fallback: if receiver is a literal FQN or known SimpleName.class, accept it.
    if receiver.endswith(".class"):
        simple = receiver[:-6]
        if simple in JAVA_TYPE_TO_DESC:
            desc = JAVA_TYPE_TO_DESC[simple]
            if desc.startswith("L") and desc.endswith(";"):
                return desc[1:-1].replace("/", ".")
        if "." in simple:
            return simple
    return None


def find_method(
    classes: Dict[str, dict],
    cls_name: str,
    method_name: str,
    param_prefix: str,
    declared_only: bool,
) -> Tuple[bool, str]:
    """Return (found, detail). For public getMethod(), require 'public' flag."""
    cur: Optional[str] = cls_name
    visited = set()
    while cur and cur not in visited:
        visited.add(cur)
        info = classes.get(cur)
        if info is None:
            if cur == "java.lang.Object":
                return False, f"not found before java.lang.Object"
            return False, f"class {cur} missing from manifest"
        matches = [
            m
            for m in info["methods"]
            if m["name"] == method_name and m["descriptor"].startswith(param_prefix)
        ]
        if matches:
            for m in matches:
                if declared_only or "public" in m["access_flags"]:
                    return True, f"{cur}.{method_name}{m['descriptor']} {m['access_flags']}"
            return (
                False,
                f"found non-public match on {cur}: {[m['access_flags'] for m in matches]}",
            )
        if declared_only:
            return False, f"not declared on {cls_name}"
        cur = info.get("superclass")
    return False, f"{cls_name}.{method_name}{param_prefix}* not found"


def find_field(
    classes: Dict[str, dict],
    cls_name: str,
    field_name: str,
    declared_only: bool,
) -> Tuple[bool, str, Optional[dict]]:
    cur: Optional[str] = cls_name
    visited = set()
    while cur and cur not in visited:
        visited.add(cur)
        info = classes.get(cur)
        if info is None:
            return False, f"class {cur} missing from manifest", None
        for f in info["fields"]:
            if f["name"] == field_name:
                if declared_only or "public" in f["access_flags"]:
                    return True, f"{cur}.{field_name}:{f['descriptor']} {f['access_flags']}", f
                return False, f"non-public field {cur}.{field_name}: {f['access_flags']}", f
        if declared_only:
            return False, f"field {field_name} not declared on {cls_name}", None
        cur = info.get("superclass")
    return False, f"{cls_name}.{field_name} not found", None


def parse_java_sources(scan_dirs: Sequence[Path]) -> Tuple[List[Path], List[Tuple[str, int, str]]]:
    files: List[Path] = []
    for d in scan_dirs:
        if d.is_dir():
            files.extend(sorted(d.rglob("*.java")))
        elif d.is_file() and d.suffix == ".java":
            files.append(d)
    uris: List[Tuple[str, int, str]] = []
    for path in files:
        cleaned = strip_java_comments(path.read_text(encoding="utf-8"))
        for m in RE_CONTENT_URI.finditer(cleaned):
            uris.append((path.name, line_of(cleaned, m.start()), m.group(1)))
    return files, uris


def verify_sources(manifest: dict, scan_dirs: Sequence[Path]) -> AuditReport:
    classes: Dict[str, dict] = manifest["classes"]
    report = AuditReport()
    files, uris = parse_java_sources(scan_dirs)
    report.content_uris = uris

    def add_check(
        filename: str,
        ln: int,
        kind: str,
        cls_name: str,
        member: str,
        param_desc: str,
        ok: bool,
        detail: str,
    ) -> None:
        group = FALLBACK_GROUPS.get((cls_name, member, param_desc))
        report.results.append(
            CheckResult(
                file=filename,
                line=ln,
                kind=kind,
                target_class=cls_name,
                member=member,
                param_desc=param_desc,
                status="matched" if ok else "mismatched",
                detail=detail,
                fallback_group=group,
            )
        )

    for path in files:
        raw = path.read_text(encoding="utf-8")
        text = strip_java_comments(raw)
        fname = path.name

        # 1. Class.forName("...")
        for m in RE_FOR_NAME.finditer(text):
            cls_name = m.group(1)
            ln = line_of(text, m.start())
            info = classes.get(cls_name)
            add_check(
                fname,
                ln,
                "class",
                cls_name,
                "<class>",
                "",
                info is not None,
                f"{info['source_jar']}!{info['dex_entry']}" if info else "missing from manifest",
            )

        # 2. getMethod / getDeclaredMethod
        for m in RE_GET_METHOD.finditer(text):
            recv, api, raw_args = m.group(1), m.group(2), m.group(3)
            ln = line_of(text, m.start())
            parts = [p.strip() for p in raw_args.split(",") if p.strip()]
            if not parts:
                continue
            name_tok = parts[0]
            if not (name_tok.startswith('"') and name_tok.endswith('"')):
                if (fname, recv, api) in HELPER_DYNAMIC_SITES:
                    continue
                loop_m = re.search(
                    rf"for\s*\(\s*String\s+{re.escape(name_tok)}\s*:\s*new\s+String\[\]\s*\{{([^}}]+)\}}\s*\)",
                    text[max(0, m.start() - 240):m.start()],
                )
                if loop_m:
                    lits = re.findall(r'"([^"]+)"', loop_m.group(1))
                    cls_name = resolve_receiver(fname, recv, text, m.start())
                    param_descs: List[str] = []
                    unknown_param = None
                    for pt in parts[1:]:
                        pd = arg_token_to_desc(pt)
                        if pd is None:
                            unknown_param = pt
                            break
                        param_descs.append(pd)
                    if lits and cls_name and unknown_param is None:
                        param_prefix = f"({''.join(param_descs)})"
                        for lit in lits:
                            ok, detail = find_method(
                                classes, cls_name, lit, param_prefix, declared_only=(api == "getDeclaredMethod")
                            )
                            add_check(fname, ln, "method", cls_name, lit, param_prefix, ok, detail)
                        continue
                report.results.append(
                    CheckResult(fname, ln, "method", recv, name_tok, "", "unmapped", "dynamic method name")
                )
                continue
            method_name = name_tok[1:-1]
            cls_name = resolve_receiver(fname, recv, text, m.start())
            if not cls_name:
                report.results.append(
                    CheckResult(fname, ln, "method", recv, method_name, "", "unmapped", f"unmapped receiver {recv}")
                )
                continue
            param_descs: List[str] = []
            unknown_param = None
            for pt in parts[1:]:
                pd = arg_token_to_desc(pt)
                if pd is None:
                    unknown_param = pt
                    break
                param_descs.append(pd)
            if unknown_param is not None:
                report.results.append(
                    CheckResult(fname, ln, "method", cls_name, method_name, "", "unmapped", f"unknown param type {unknown_param}")
                )
                continue
            param_prefix = f"({''.join(param_descs)})"
            ok, detail = find_method(
                classes, cls_name, method_name, param_prefix, declared_only=(api == "getDeclaredMethod")
            )
            add_check(fname, ln, "method", cls_name, method_name, param_prefix, ok, detail)

        # 3. getConstructor / getDeclaredConstructor
        for m in RE_GET_CTOR.finditer(text):
            recv, api, raw_args = m.group(1), m.group(2), m.group(3)
            ln = line_of(text, m.start())
            cls_name = resolve_receiver(fname, recv, text, m.start())
            if not cls_name:
                report.results.append(
                    CheckResult(fname, ln, "ctor", recv, "<init>", "", "unmapped", f"unmapped receiver {recv}")
                )
                continue
            parts = [p.strip() for p in raw_args.split(",") if p.strip()]
            param_descs = []
            unknown_param = None
            for pt in parts:
                pd = arg_token_to_desc(pt)
                if pd is None:
                    unknown_param = pt
                    break
                param_descs.append(pd)
            if unknown_param is not None:
                report.results.append(
                    CheckResult(fname, ln, "ctor", cls_name, "<init>", "", "unmapped", f"unknown param type {unknown_param}")
                )
                continue
            param_prefix = f"({''.join(param_descs)})V"
            ok, detail = find_method(
                classes, cls_name, "<init>", param_prefix, declared_only=(api == "getDeclaredConstructor")
            )
            add_check(fname, ln, "ctor", cls_name, "<init>", param_prefix, ok, detail)

        # 4. getField / getDeclaredField
        for m in RE_GET_FIELD.finditer(text):
            recv, api, raw_args = m.group(1), m.group(2), m.group(3)
            ln = line_of(text, m.start())
            field_tok = raw_args.strip()
            if not (field_tok.startswith('"') and field_tok.endswith('"')):
                if (fname, recv, api) in HELPER_DYNAMIC_SITES:
                    continue
                report.results.append(
                    CheckResult(fname, ln, "field", recv, field_tok, "", "unmapped", "dynamic field name")
                )
                continue
            field_name = field_tok[1:-1]
            cls_name = resolve_receiver(fname, recv, text, m.start())
            if not cls_name:
                report.results.append(
                    CheckResult(fname, ln, "field", recv, field_name, "", "unmapped", f"unmapped receiver {recv}")
                )
                continue
            ok, detail, _ = find_field(classes, cls_name, field_name, declared_only=(api == "getDeclaredField"))
            add_check(fname, ln, "field", cls_name, field_name, "", ok, detail)

        # 5. Enum.valueOf(cls, "CONSTANT")
        for m in RE_ENUM_VALUE_OF.finditer(text):
            recv, const_name = m.group(1), m.group(2)
            ln = line_of(text, m.start())
            cls_name = resolve_receiver(fname, recv, text, m.start())
            if not cls_name:
                report.results.append(
                    CheckResult(fname, ln, "enum", recv, const_name, "", "unmapped", f"unmapped enum class {recv}")
                )
                continue
            info = classes.get(cls_name)
            if not info or "enum" not in info["access_flags"]:
                add_check(fname, ln, "enum", cls_name, const_name, "", False, "target class missing or not an enum")
                continue
            ok, detail, f_info = find_field(classes, cls_name, const_name, declared_only=True)
            if ok and f_info and "enum" not in f_info["access_flags"]:
                ok = False
                detail = f"field exists but lacks 'enum' flag: {f_info['access_flags']}"
            add_check(fname, ln, "enum", cls_name, const_name, "", ok, detail)

        # 6. Proxy.newProxyInstance(..., new Class<?>[]{cb}, ...)
        for m in RE_PROXY_NEW.finditer(text):
            recv = m.group(1)
            ln = line_of(text, m.start())
            cls_name = resolve_receiver(fname, recv, text, m.start())
            if not cls_name:
                report.results.append(
                    CheckResult(fname, ln, "proxy_interface", recv, "<interface>", "", "unmapped", f"unmapped proxy target {recv}")
                )
                continue
            info = classes.get(cls_name)
            is_iface = bool(info and "interface" in info["access_flags"])
            detail = (
                f"interface confirmed {info['access_flags']}"
                if is_iface
                else f"NOT an interface: {info['access_flags'] if info else 'missing'}"
            )
            add_check(fname, ln, "proxy_interface", cls_name, "<interface>", "", is_iface, detail)

        # 7. Helper-dispatched literal sites (expanded explicitly)
        for pat, mode, expected_fname in RE_HELPER_CALLS:
            if fname != expected_fname:
                continue
            for m in pat.finditer(text):
                ln = line_of(text, m.start())
                if mode == "field":
                    cls_name = resolve_receiver(fname, m.group(1), text, m.start())
                    field_name = m.group(2)
                    if not cls_name:
                        report.results.append(
                            CheckResult(fname, ln, "dynamic_helper", m.group(1), field_name, "", "unmapped", "unmapped helper receiver")
                        )
                        continue
                    ok, detail, _ = find_field(classes, cls_name, field_name, declared_only=False)
                    add_check(fname, ln, "dynamic_helper", cls_name, field_name, "", ok, detail)
                elif mode == "ipcfg_prop":
                    cls_tok = m.group(1) or m.group(5)
                    method_name = m.group(2) or m.group(6)
                    field_name = m.group(3) or m.group(7)
                    param_tok = m.group(4) or m.group(8)
                    cls_name = resolve_receiver(fname, cls_tok, text, m.start())
                    pd = arg_token_to_desc(param_tok)
                    if not cls_name or not pd:
                        report.results.append(
                            CheckResult(fname, ln, "dynamic_helper", cls_tok, method_name, "", "unmapped", f"unmapped {cls_tok}/{param_tok}")
                        )
                        continue
                    m_ok, m_detail = find_method(classes, cls_name, method_name, f"({pd})", declared_only=False)
                    add_check(fname, ln, "dynamic_helper", cls_name, method_name, f"({pd})", m_ok, m_detail)
                    f_ok, f_detail, _ = find_field(classes, cls_name, field_name, declared_only=False)
                    add_check(fname, ln, "dynamic_helper", cls_name, field_name, "", f_ok, f_detail)
                elif mode == "wificfg_sec":
                    field_name = m.group(1)
                    ok, detail, _ = find_field(classes, "android.net.wifi.WifiConfiguration", field_name, declared_only=False)
                    add_check(fname, ln, "dynamic_helper", "android.net.wifi.WifiConfiguration", field_name, "", ok, detail)
                elif mode == "wificfg_keymgmt":
                    field_name = m.group(1)
                    ok, detail, _ = find_field(classes, "android.net.wifi.WifiConfiguration$KeyMgmt", field_name, declared_only=False)
                    add_check(fname, ln, "dynamic_helper", "android.net.wifi.WifiConfiguration$KeyMgmt", field_name, "", ok, detail)

    # Post-pass: relax mismatched members that belong to a fallback group where >= 1 matched.
    # For single-item optional guarded groups (e.g., SoftApConfiguration WPA3 on API 30),
    # only relax if the class itself is present.
    group_hits: Dict[str, int] = {}
    group_counts: Dict[str, int] = {}
    for r in report.results:
        if r.fallback_group:
            group_counts[r.fallback_group] = group_counts.get(r.fallback_group, 0) + 1
            if r.status == "matched":
                group_hits[r.fallback_group] = group_hits.get(r.fallback_group, 0) + 1

    OPTIONAL_GUARDED_GROUPS = {
        "softap_wpa3_transition",
        "softap_wpa3",
        "wificfg_open",
        "wificfg_owe",
        "wificfg_psk",
        "wificfg_sae",
        "wificfg_require_pmf",
        "wificfg_mac_rand",
    }

    for r in report.results:
        if r.status == "mismatched" and (r.target_class, r.member, r.param_desc) in KNOWN_ABSENT_OPTIONAL:
            if r.target_class in classes:
                r.status = "fallback_absent"
                r.detail = KNOWN_ABSENT_OPTIONAL[(r.target_class, r.member, r.param_desc)]
        elif r.status == "mismatched" and r.fallback_group:
            if group_hits.get(r.fallback_group, 0) > 0:
                r.status = "fallback_absent"
                r.detail = f"fallback absent (group '{r.fallback_group}' satisfied): {r.detail}"
            elif r.fallback_group in OPTIONAL_GUARDED_GROUPS and r.target_class in classes:
                r.status = "fallback_absent"
                r.detail = f"optional guarded member absent on target API: {r.detail}"

    return report


def run_self_test(manifest: dict, scan_dirs: Sequence[Path]) -> int:
    """Negative-control suite proving broken signatures/classes/proxies fail."""
    cases: List[Tuple[str, object]] = []

    def drop_method(m: dict, cls_name: str, name: str) -> None:
        m["classes"][cls_name]["methods"] = [
            item for item in m["classes"][cls_name]["methods"] if item["name"] != name
        ]

    # 1. Both PowerManager.wakeUp overloads removed
    m1 = copy.deepcopy(manifest)
    drop_method(m1, "android.os.PowerManager", "wakeUp")
    cases.append(("missing PowerManager.wakeUp (both overloads)", m1))

    # 2. Parameter signature mismatch on SoftApConfiguration$Builder.setBand
    m2 = copy.deepcopy(manifest)
    for item in m2["classes"]["android.net.wifi.SoftApConfiguration$Builder"]["methods"]:
        if item["name"] == "setBand":
            item["descriptor"] = "(Ljava/lang/String;)Landroid/net/wifi/SoftApConfiguration$Builder;"
    cases.append(("signature mismatch SoftApConfiguration$Builder.setBand(String)", m2))

    # 3. Non-interface passed to Proxy.newProxyInstance
    m3 = copy.deepcopy(manifest)
    flags = m3["classes"]["android.net.TetheringManager$StartTetheringCallback"]["access_flags"]
    m3["classes"]["android.net.TetheringManager$StartTetheringCallback"]["access_flags"] = [
        f for f in flags if f != "interface"
    ]
    cases.append(("StartTetheringCallback not an interface", m3))

    # 4. Missing class android.os.ServiceManager
    m4 = copy.deepcopy(manifest)
    del m4["classes"]["android.os.ServiceManager"]
    cases.append(("missing class android.os.ServiceManager", m4))

    # 5. Missing fallback pair (both setSoftApConfiguration and setApConfiguration removed)
    m5 = copy.deepcopy(manifest)
    drop_method(m5, "android.net.wifi.WifiManager", "setSoftApConfiguration")
    drop_method(m5, "android.net.wifi.WifiManager", "setApConfiguration")
    cases.append(("missing WifiManager softap setter fallback pair", m5))

    # 6. Bogus method call scanned from a synthetic Java source file
    with tempfile.TemporaryDirectory(prefix="linklan-refl-selftest-") as td:
        bogus_java = Path(td) / "LcdActivity.java"
        bogus_java.write_text(
            'class LcdActivity { void f() throws Exception { PowerManager.class.getMethod("nonExistentWakeUp", long.class); } }\n',
            encoding="utf-8",
        )
        bogus_report = verify_sources(manifest, [Path(td)])
        if bogus_report.ok:
            print("SELF-TEST FAIL: bogus Java source unexpectedly passed!", file=sys.stderr)
            return 1
        print(
            f"self-test PASS [bogus Java method in temp dir]: rejected "
            f"(mismatched={bogus_report.mismatched}, unmapped={bogus_report.unmapped})"
        )

    for label, mutated in cases:
        rep = verify_sources(mutated, scan_dirs)
        if rep.ok:
            print(f"SELF-TEST FAIL [{label}]: unexpectedly passed!", file=sys.stderr)
            return 1
        print(
            f"self-test PASS [{label}]: rejected "
            f"(mismatched={rep.mismatched}, unmapped={rep.unmapped})"
        )

    print(f"self-test complete: {len(cases) + 1}/{len(cases) + 1} negative controls rejected")
    return 0


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument(
        "--src-root",
        action="append",
        type=Path,
        help="Java source directory or file to scan (repeatable; defaults to boot-stub/src and lcd/src)",
    )
    parser.add_argument("--json", action="store_true", help="Emit JSON summary to stdout")
    parser.add_argument("--verbose", action="store_true", help="Print every checked reflective site")
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in negative-control mutations and exit non-zero if any fails to reject",
    )
    args = parser.parse_args(argv)

    if not args.manifest.is_file():
        print(f"error: manifest not found: {args.manifest}", file=sys.stderr)
        return 1

    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    scan_dirs = tuple(args.src_root) if args.src_root else DEFAULT_SCAN_DIRS

    if args.self_test:
        return run_self_test(manifest, scan_dirs)

    report = verify_sources(manifest, scan_dirs)

    if args.json:
        payload = {
            "ok": report.ok,
            "total": len(report.results),
            "matched": report.matched,
            "fallback_absent": report.fallback_absent,
            "mismatched": report.mismatched,
            "unmapped": report.unmapped,
            "content_uris": [{"file": f, "line": ln, "uri": u} for f, ln, u in report.content_uris],
            "results": [r.__dict__ for r in report.results],
        }
        print(json.dumps(payload, indent=2))
    else:
        for r in report.results:
            if args.verbose or r.status in ("mismatched", "unmapped", "fallback_absent"):
                tag = r.status.upper()
                print(
                    f"  [{tag}] {r.file}:{r.line} {r.kind} {r.target_class}.{r.member}{r.param_desc} — {r.detail}"
                )
        print(
            f"verify-reflection: total={len(report.results)} matched={report.matched} "
            f"fallback_absent={report.fallback_absent} mismatched={report.mismatched} "
            f"unmapped={report.unmapped} content_uris={len(report.content_uris)}"
        )

    return 0 if report.ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
