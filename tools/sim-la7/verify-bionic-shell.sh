#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
OUT_DIR="${REPO_ROOT}/.audit/verify/ceiling"
BIONIC_DIR="${OEM_BIONIC_DIR:-${XDG_CACHE_HOME:-${HOME}/.cache}/open-linklan/oem-private/bionic}"
REQUIRE_BIONIC="${CI_REQUIRE_BIONIC:-0}"
TMP_ROOT="${TMPDIR:-/tmp}/open-linklan-tmp"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) OUT_DIR="$2"; shift 2 ;;
        --bionic-dir) BIONIC_DIR="$2"; shift 2 ;;
        --require) REQUIRE_BIONIC=1; shift ;;
        -h|--help)
            cat <<'USAGE'
Usage: verify-bionic-shell.sh [--out <dir>] [--bionic-dir <dir>] [--require]
Env:
  OEM_BIONIC_DIR      Override path to pulled LA7-5G Bionic closure
  CI_REQUIRE_BIONIC=1 Fail instead of skipping when Bionic closure or qemu-aarch64-static is missing
USAGE
            exit 0 ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done

mkdir -p "${OUT_DIR}"
REPORT_JSON="${OUT_DIR}/bionic-shell-report.json"

write_skip() {
    local reason="$1" is_strict="false"
    [[ "${REQUIRE_BIONIC}" == "1" || "${REQUIRE_BIONIC}" == "true" ]] && is_strict="true"
    python3 - "${REPORT_JSON}" "${reason}" "${is_strict}" <<'PY'
import json, sys, time
out_path, reason, is_strict = sys.argv[1], sys.argv[2], sys.argv[3] == "true"
rep = {"tier": "bionic-shell", "ok": not is_strict, "skipped": True, "skipped_reason": reason,
       "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
open(out_path, "w", encoding="utf-8").write(json.dumps(rep, indent=2))
print(json.dumps(rep, indent=2))
PY
    if [[ "${is_strict}" == "true" ]]; then
        echo "[bionic-shell] ERROR: CI_REQUIRE_BIONIC=1 but skipped: ${reason}" >&2
        exit 1
    fi
    echo "[bionic-shell] SKIP: ${reason}"
    exit 0
}

export PATH="${HOME}/.local/bin:${PATH}"
QEMU_BIN="$(command -v qemu-aarch64-static || true)"
[[ -n "${QEMU_BIN}" ]] || write_skip "qemu-aarch64-static not found in PATH or ~/.local/bin"

for req in \
    "${BIONIC_DIR}/system/bin/sh" "${BIONIC_DIR}/system/bin/toybox" \
    "${BIONIC_DIR}/apex/com.android.runtime/bin/linker64" \
    "${BIONIC_DIR}/apex/com.android.runtime/lib64/bionic/libc.so"; do
    [[ -e "${req}" ]] || write_skip "LA7-5G Bionic closure incomplete or absent (missing ${req})"
done

mkdir -p "${TMP_ROOT}" 2>/dev/null || TMP_ROOT="/tmp"
WORK="$(mktemp -d "${TMP_ROOT}/bionic-shell.XXXXXX")"
ROOTFS="${WORK}/rootfs"
WRAP_BIN="${WORK}/bionic-bin"
PGID_FILE="${WORK}/pgids.txt"
: >"${PGID_FILE}"

kill_pgid() {
    local p="$1"
    [[ -n "${p}" ]] || return 0
    kill -TERM -- "-${p}" 2>/dev/null || kill -TERM "${p}" 2>/dev/null || true
    local i=0
    while (( i < 25 )) && kill -0 "${p}" 2>/dev/null; do
        sleep 0.02
        i=$((i + 1))
    done
    kill -KILL -- "-${p}" 2>/dev/null || kill -KILL "${p}" 2>/dev/null || true
    wait "${p}" 2>/dev/null || true
}

cleanup() {
    local rc=$? p
    if [[ -f "${PGID_FILE}" ]]; then
        while read -r p; do
            [[ -n "${p}" ]] && { kill -TERM -- "-${p}" 2>/dev/null || kill -TERM "${p}" 2>/dev/null || true; }
        done <"${PGID_FILE}"
        sleep 0.05
        while read -r p; do
            [[ -n "${p}" ]] && { kill -KILL -- "-${p}" 2>/dev/null || kill -KILL "${p}" 2>/dev/null || true; }
        done <"${PGID_FILE}"
    fi
    rm -rf "${WORK}"
    exit "${rc}"
}
trap cleanup EXIT INT TERM

# 1. Construct isolated temporary rootfs via hardlinks (fallback cp -a) + batch-generate wrappers & stubs in 1 Python call
echo "[bionic-shell] Building isolated Bionic rootfs under ${ROOTFS}..."
mkdir -p "${ROOTFS}" "${WRAP_BIN}" "${WORK}/scripts"
cp -al "${BIONIC_DIR}/." "${ROOTFS}/" 2>/dev/null || cp -a "${BIONIC_DIR}/." "${ROOTFS}/"
if [[ ! -L "${ROOTFS}/system/bin/linker64" && ! -e "${ROOTFS}/system/bin/linker64" ]]; then
    ln -sf ../../apex/com.android.runtime/bin/linker64 "${ROOTFS}/system/bin/linker64"
fi

LDP="${ROOTFS}/apex/com.android.runtime/lib64/bionic:${ROOTFS}/apex/com.android.runtime/lib64:${ROOTFS}/system/lib64:${ROOTFS}/apex/com.android.vndk.v30/lib64:${ROOTFS}/apex/com.android.resolv/lib64"
APPLETS="$(LD_LIBRARY_PATH="${LDP}" "${QEMU_BIN}" -L "${ROOTFS}" "${ROOTFS}/system/bin/toybox" | tr '\n' ' ')"

python3 - "${WORK}" "${ROOTFS}" "${WRAP_BIN}" "${QEMU_BIN}" "${LDP}" "${APPLETS}" <<'PY'
import os, sys
work, rootfs, wrap_bin, qemu, ldp, applets_s = sys.argv[1:7]
applets = applets_s.split()
os.makedirs(os.path.join(rootfs, "system", "bin-applets"), exist_ok=True)

def write_exec(path, content):
    with open(path, "w", encoding="utf-8") as f:
        f.write(content)
    os.chmod(path, 0o755)

for ap in applets:
    dst = os.path.join(rootfs, "system", "bin-applets", ap)
    if os.path.lexists(dst):
        os.unlink(dst)
    os.symlink("../bin/toybox", dst)

write_exec(f"{wrap_bin}/sh", f'#!/bin/sh\nexec "{qemu}" -L "{rootfs}" -E "LD_LIBRARY_PATH={ldp}" "{rootfs}/system/bin/sh" "$@"\n')
write_exec(f"{wrap_bin}/toybox", f'#!/bin/sh\nexec "{qemu}" -L "{rootfs}" -E "LD_LIBRARY_PATH={ldp}" "{rootfs}/system/bin/toybox" "$@"\n')
for ap in applets:
    write_exec(f"{wrap_bin}/{ap}", f'#!/bin/sh\nexec "{qemu}" -L "{rootfs}" -0 "{ap}" -E "LD_LIBRARY_PATH={ldp}" "{rootfs}/system/bin/toybox" "$@"\n')

with open(f"{wrap_bin}/_stub_common.py", "w", encoding="utf-8") as f:
    f.write("""import json, os
STATE_DIR = os.environ["LINKLAN_MOCK_STATE"]
os.makedirs(STATE_DIR, exist_ok=True)
def log_call(tool, args):
    with open(os.path.join(STATE_DIR, "calls.log"), "a", encoding="utf-8") as f:
        f.write(json.dumps({"tool": tool, "args": args}) + "\\n")
def load_json(name, default):
    p = os.path.join(STATE_DIR, name)
    return json.load(open(p, "r", encoding="utf-8")) if os.path.isfile(p) else default
def save_json(name, data):
    p = os.path.join(STATE_DIR, name)
    tmp = f"{p}.{os.getpid()}.tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(data, f)
    os.replace(tmp, p)
""")

for tool in ("iptables", "ip6tables"):
    write_exec(f"{wrap_bin}/{tool}", f"""#!/usr/bin/python3
import sys
sys.path.insert(0, {wrap_bin!r})
import _stub_common as sc
tool, args = {tool!r}, sys.argv[1:]
sc.log_call(tool, args)
table, rest = "filter", list(args)
if len(rest) >= 2 and rest[0] == "-t":
    table, rest = rest[1], rest[2:]
db_name = f"ipt_{{tool}}.json"
db = sc.load_json(db_name, {{}})
rules = db.setdefault(table, [])
if not rest: sys.exit(0)
op = rest[0]
if op == "-S":
    for r in rules: print(r)
    sys.exit(0)
elif op == "-N" and len(rest) >= 2:
    e = "-N " + rest[1]
    if e not in rules: rules.append(e)
elif op == "-I" and len(rest) >= 2:
    rules.insert(0, "-A " + " ".join(rest[1:]))
elif op == "-A" and len(rest) >= 2:
    rules.append("-A " + " ".join(rest[1:]))
elif op == "-D" and len(rest) >= 2:
    r = "-A " + " ".join(rest[1:])
    if r in rules: rules.remove(r)
elif op == "-F" and len(rest) >= 2:
    rules[:] = [r for r in rules if not r.startswith(f"-A {{rest[1]}} ")]
elif op == "-X" and len(rest) >= 2:
    e = f"-N {{rest[1]}}"
    if e in rules: rules.remove(e)
sc.save_json(db_name, db)
""")

write_exec(f"{wrap_bin}/ip", f"""#!/usr/bin/python3
import sys
sys.path.insert(0, {wrap_bin!r})
import _stub_common as sc
args = sys.argv[1:]
sc.log_call("ip", args)
fam, rest = "-4", list(args)
if rest and rest[0] in ("-4", "-6"): fam, rest = rest[0], rest[1:]
db = sc.load_json("ip_rules.json", {{"-4": [], "-6": []}})
rules = db.setdefault(fam, [])
if rest[:2] == ["rule", "show"]:
    for r in rules: print(r)
elif rest[:3] == ["rule", "del", "pref"] and len(rest) >= 4:
    rules[:] = [r for r in rules if not r.startswith(f"{{rest[3]}}:")]
    sc.save_json("ip_rules.json", db)
""")

write_exec(f"{wrap_bin}/settings", f"""#!/usr/bin/python3
import sys
sys.path.insert(0, {wrap_bin!r})
import _stub_common as sc
args = sys.argv[1:]
sc.log_call("settings", args)
db = sc.load_json("settings.json", {{}})
if len(args) >= 3 and args[0] == "put":
    db.setdefault(args[1], {{}})[args[2]] = args[3] if len(args) >= 4 else ""
    sc.save_json("settings.json", db)
elif len(args) >= 3 and args[0] == "delete":
    db.get(args[1], {{}}).pop(args[2], None)
    sc.save_json("settings.json", db)
elif len(args) >= 3 and args[0] == "get":
    print(db.get(args[1], {{}}).get(args[2], "null"))
""")

write_exec(f"{wrap_bin}/getprop", f"""#!/usr/bin/python3
import sys
sys.path.insert(0, {wrap_bin!r})
import _stub_common as sc
if sys.argv[1:]: print(sc.load_json("props.json", {{}}).get(sys.argv[1], ""))
""")

write_exec(f"{wrap_bin}/setprop", f"""#!/usr/bin/python3
import sys
sys.path.insert(0, {wrap_bin!r})
import _stub_common as sc
args = sys.argv[1:]
sc.log_call("setprop", args)
db = sc.load_json("props.json", {{}})
if len(args) >= 2:
    db[args[0]] = args[1]
    sc.save_json("props.json", db)
""")

for stub in ("cmd", "am", "pm", "svc", "appops"):
    write_exec(f"{wrap_bin}/{stub}", f'#!/usr/bin/python3\nimport sys\nsys.path.insert(0, {wrap_bin!r})\nimport _stub_common as sc\nsc.log_call({stub!r}, sys.argv[1:])\n')

write_exec(f"{wrap_bin}/dumpsys", f"""#!/usr/bin/python3
import sys
sys.path.insert(0, {wrap_bin!r})
import _stub_common as sc
args = sys.argv[1:]
sc.log_call("dumpsys", args)
if args[:2] == ["package", "com.openlinklan.bootstub"]: print("    versionCode=7 minSdk=29 targetSdk=30")
elif args[:2] == ["duraspeed", "config"]: print("com.openlinklan.bootstub")
""")

mock_tpl = """#!/usr/bin/python3
import http.server, os, signal, socketserver, sys
MODE = {mode!r}
args = sys.argv[1:]
def arg_val(name, default=""):
    return args[args.index(name) + 1] if name in args and args.index(name) + 1 < len(args) else default
data_dir = arg_val("--data-dir", os.environ.get("LINKLAN_DATA_DIR", ""))
if "--rf-restore-defaults" in args:
    st = os.environ.get("LINKLAN_MOCK_STATE", "")
    if st:
        open(os.path.join(st, "rf_restored.marker"), "w", encoding="utf-8").write(" ".join(args) + "\\n")
    sys.exit(0)
if "--healthcheck" in args:
    sys.exit(0 if MODE == "healthy" else 1)
if MODE == "crash":
    print("mock-agent: simulated crash before listen", file=sys.stderr, flush=True)
    sys.exit(1)
host, port_s = arg_val("--listen", "127.0.0.1:0").rsplit(":", 1)
tok_path = os.path.join(data_dir, "lcd.token")
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/api/health":
            self.send_response(404); self.end_headers(); return
        tok = open(tok_path, "r", encoding="utf-8").read().strip() if os.path.isfile(tok_path) else ""
        if self.headers.get("Authorization") != f"Bearer {{tok}}":
            self.send_response(401); self.end_headers(); return
        self.send_response(200 if MODE == "healthy" else 503)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{{"status":"ok"}}' if MODE == "healthy" else b'{{"status":"unhealthy"}}')
    def log_message(self, *a): pass
class ReusableServer(socketserver.TCPServer):
    allow_reuse_address = True
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
signal.signal(signal.SIGINT, lambda *_: sys.exit(0))
with ReusableServer((host, int(port_s)), Handler) as httpd:
    httpd.serve_forever(poll_interval=0.05)
"""
for mode in ("healthy", "crash", "unhealthy"):
    write_exec(os.path.join(work, f"mock-agent-{mode}"), mock_tpl.format(mode=mode))
PY

run_mksh() {
    TMPDIR="/tmp" PATH="${WRAP_BIN}" LD_LIBRARY_PATH="${LDP}" "${QEMU_BIN}" -L "${ROOTFS}" "${ROOTFS}/system/bin/sh" "$@"
}

run_toybox() {
    local applet="$1"; shift
    PATH="${WRAP_BIN}" LD_LIBRARY_PATH="${LDP}" "${QEMU_BIN}" -L "${ROOTFS}" -0 "${applet}" "${ROOTFS}/system/bin/toybox" "$@"
}

spawn_mksh_pg() {
    local mock_dir="$1" log_file="$2"; shift 2
    setsid env TMPDIR="/tmp" LINKLAN_FAST_SYNC=1 LINKLAN_MOCK_STATE="${mock_dir}" PATH="${WRAP_BIN}" LD_LIBRARY_PATH="${LDP}" \
        "${QEMU_BIN}" -L "${ROOTFS}" "${ROOTFS}/system/bin/sh" "$@" >"${log_file}" 2>&1 &
    local p=$!
    echo "${p}" >>"${PGID_FILE}"
    printf '%s' "${p}"
}

install_mock_agent() {
    mkdir -p "$1"
    ln -f "${WORK}/mock-agent-${2}" "$1/linklan-agent"
}

wait_for_file_content() {
    local path="$1" expected="$2" timeout_s="${3:-25}"
    local deadline=$((SECONDS + timeout_s))
    while (( SECONDS <= deadline )); do
        if [[ -f "${path}" && "$(tr -d ' \r\n' <"${path}" 2>/dev/null || true)" == "${expected}" ]]; then
            return 0
        fi
        sleep 0.05
    done
    echo "Timed out waiting for ${path} == '${expected}' (got: '$(cat "${path}" 2>/dev/null || echo MISSING)')" >&2
    return 1
}

wait_for_file_absent() {
    local path="$1" timeout_s="${2:-25}"
    local deadline=$((SECONDS + timeout_s))
    while (( SECONDS <= deadline )); do
        [[ ! -e "${path}" ]] && return 0
        sleep 0.05
    done
    echo "Timed out waiting for ${path} to be removed" >&2
    return 1
}

wait_for_file_nonempty() {
    local path="$1" timeout_s="${2:-10}"
    local deadline=$((SECONDS + timeout_s))
    while (( SECONDS <= deadline )); do
        [[ -s "${path}" ]] && return 0
        sleep 0.05
    done
    return 1
}

# Verify real mksh, toybox, and linker64 identities
MKSH_VER="$(run_mksh -c 'printf "%s" "$KSH_VERSION"')"
TOYBOX_VER="$(run_toybox toybox --version)"
LINKER_FILE="$(file -L "${ROOTFS}/system/bin/linker64")"
echo "[bionic-shell] mksh:   ${MKSH_VER}"
echo "[bionic-shell] toybox: ${TOYBOX_VER}"
echo "[bionic-shell] linker: ${LINKER_FILE}"
[[ "${MKSH_VER}" == *"MIRBSD KSH"* ]] || { echo "Expected mksh, got: ${MKSH_VER}" >&2; exit 1; }
[[ "${TOYBOX_VER}" == toybox* ]] || { echo "Expected toybox, got: ${TOYBOX_VER}" >&2; exit 1; }
[[ "${LINKER_FILE}" == *"ARM aarch64"* ]] || { echo "Expected aarch64 linker64, got: ${LINKER_FILE}" >&2; exit 1; }

START_SH="${REPO_ROOT}/apps/api/scripts/start.sh"
UNINSTALL_SH="${REPO_ROOT}/apps/api/scripts/uninstall.sh"
cp -f "${START_SH}" "${WORK}/scripts/start.sh"
cp -f "${UNINSTALL_SH}" "${WORK}/scripts/uninstall.sh"

# Allocate all 5 ports in a single Python invocation
# shellcheck source=lib-sim.sh
source "${SCRIPT_DIR}/lib-sim.sh"
read -r PORT_A PORT_B PORT_C PORT_D PORT_N < <(pick_ports 5)

# Run Scenarios A, B, C, D, E, Neg-C, and bashism/toybox negative controls IN PARALLEL (isolated MOCK_STATE per scenario)
scenario_a() {
    local d="${WORK}/case-promote" ms="${WORK}/mock-a" sup=""
    mkdir -p "${d}/state" "${d}/slots/a" "${d}/slots/b" "${ms}"
    install_mock_agent "${d}/slots/a" "crash"
    install_mock_agent "${d}/slots/b" "healthy"
    printf 'a\n' >"${d}/state/active_slot"; printf 'b\n' >"${d}/state/trial_slot"
    printf '0\n' >"${d}/state/trial_attempts"; printf '1.0.0\n' >"${d}/state/current_version"
    printf '1.0.0\n' >"${d}/state/previous_version"; printf '2.0.0-bionic\n' >"${d}/state/pending_version"
    printf '42\n' >"${d}/state/pending_build_seq"; printf 'good=false\n' >"${d}/config.toml"
    printf 'good=old\n' >"${d}/config.toml.bak"; : >"${d}/state/dev_adb_tailscale"
    sup="$(spawn_mksh_pg "${ms}" "${WORK}/case-promote.log" "${START_SH}" --foreground --data-dir "${d}" --bin-dir "${WRAP_BIN}" --listen "127.0.0.1:${PORT_A}" --trial-timeout-s 8 --mock)"
    wait_for_file_content "${d}/state/active_slot" "b" 30 || { cat "${WORK}/case-promote.log" >&2 || true; kill_pgid "${sup}"; return 1; }
    wait_for_file_absent "${d}/state/trial_slot" 10
    wait_for_file_content "${d}/state/trial_attempts" "0" 10
    [[ "$(tr -d ' \r\n' <"${d}/state/current_version")" == "2.0.0-bionic" ]]
    [[ "$(tr -d ' \r\n' <"${d}/state/slot_b_version")" == "2.0.0-bionic" ]]
    [[ "$(tr -d ' \r\n' <"${d}/state/current_build_seq")" == "42" ]]
    [[ ! -e "${d}/config.toml.bak" && ! -e "${d}/state/last_rollback_reason" ]]
    local tok_len; tok_len="$(tr -d ' \r\n' <"${d}/lcd.token" | wc -c)"
    [[ "${tok_len}" -eq 64 ]] || { echo "Expected 64-hex lcd.token, got len=${tok_len}" >&2; kill_pgid "${sup}"; return 1; }
    LINKLAN_FAST_SYNC=1 LINKLAN_MOCK_STATE="${ms}" run_mksh "${START_SH}" --foreground --data-dir "${d}" --bin-dir "${WRAP_BIN}" --listen "127.0.0.1:${PORT_A}" --mock >/dev/null 2>&1
    [[ "$(tr -d ' \r\n' <"${d}/state/supervisor.pid")" != "" ]]
    kill_pgid "${sup}"
    grep -q '5555' "${ms}/ipt_iptables.json"
    grep -q '5555' "${ms}/ipt_ip6tables.json"
    grep -q 'service.adb.tcp.port' "${ms}/props.json"
    echo "[bionic-shell] PASS Scenario A (promote + token + flock + dev_adb_tailscale)"
}

scenario_b() {
    local d="${WORK}/case-crash" ms="${WORK}/mock-b" sup=""
    mkdir -p "${d}/state" "${d}/slots/a" "${d}/slots/b" "${ms}"
    install_mock_agent "${d}/slots/a" "healthy"
    install_mock_agent "${d}/slots/b" "crash"
    printf 'a\n' >"${d}/state/active_slot"; printf 'b\n' >"${d}/state/trial_slot"
    printf '0\n' >"${d}/state/trial_attempts"; printf '1.0.0\n' >"${d}/state/previous_version"
    printf '1.9.9-bad\n' >"${d}/state/current_version"; printf '1.9.9-bad\n' >"${d}/state/pending_version"
    printf '10\n' >"${d}/state/previous_build_seq"; printf '11\n' >"${d}/state/current_build_seq"
    printf 'corrupt=1\n' >"${d}/config.toml"; printf 'baseline=ok\n' >"${d}/config.toml.bak"
    sup="$(spawn_mksh_pg "${ms}" "${WORK}/case-crash.log" "${START_SH}" --foreground --data-dir "${d}" --bin-dir "${WRAP_BIN}" --listen "127.0.0.1:${PORT_B}" --trial-timeout-s 5 --mock)"
    wait_for_file_absent "${d}/state/trial_slot" 30 || { cat "${WORK}/case-crash.log" >&2 || true; kill_pgid "${sup}"; return 1; }
    wait_for_file_content "${d}/state/trial_attempts" "0" 10
    wait_for_file_content "${d}/state/current_version" "1.0.0" 10
    [[ "$(tr -d ' \r\n' <"${d}/state/active_slot")" == "a" ]]
    [[ "$(tr -d ' \r\n' <"${d}/state/current_build_seq")" == "10" ]]
    [[ "$(tr -d '\r\n' <"${d}/config.toml")" == "baseline=ok" && ! -e "${d}/config.toml.bak" ]]
    wait_for_file_nonempty "${d}/state/last_rollback_reason" 10
    grep -q "exited before healthy" "${d}/state/last_rollback_reason"
    kill_pgid "${sup}"
    echo "[bionic-shell] PASS Scenario B (crash rollback + config.toml restore)"
}

scenario_c() {
    local d="${WORK}/case-timeout" ms="${WORK}/mock-c" sup=""
    mkdir -p "${d}/state" "${d}/slots/a" "${d}/slots/b" "${ms}"
    install_mock_agent "${d}/slots/a" "healthy"
    install_mock_agent "${d}/slots/b" "unhealthy"
    printf 'a\n' >"${d}/state/active_slot"; printf 'b\n' >"${d}/state/trial_slot"
    printf '0\n' >"${d}/state/trial_attempts"; printf '1.0.0\n' >"${d}/state/previous_version"
    printf '2.0.0-bad\n' >"${d}/state/current_version"
    sup="$(spawn_mksh_pg "${ms}" "${WORK}/case-timeout.log" "${START_SH}" --foreground --data-dir "${d}" --bin-dir "${WRAP_BIN}" --listen "127.0.0.1:${PORT_C}" --trial-timeout-s 3 --mock)"
    wait_for_file_absent "${d}/state/trial_slot" 30 || { cat "${WORK}/case-timeout.log" >&2 || true; kill_pgid "${sup}"; return 1; }
    wait_for_file_content "${d}/state/current_version" "1.0.0" 10
    [[ "$(tr -d ' \r\n' <"${d}/state/active_slot")" == "a" ]]
    wait_for_file_nonempty "${d}/state/last_rollback_reason" 10
    grep -q "health timeout" "${d}/state/last_rollback_reason"
    kill_pgid "${sup}"
    echo "[bionic-shell] PASS Scenario C (timeout rollback on HTTP 503)"
}

scenario_d() {
    local d="${WORK}/case-exhaust" ms="${WORK}/mock-d" sup=""
    mkdir -p "${d}/state" "${d}/slots/a" "${d}/slots/b" "${ms}"
    install_mock_agent "${d}/slots/a" "healthy"
    install_mock_agent "${d}/slots/b" "healthy"
    printf 'a\n' >"${d}/state/active_slot"; printf 'b\n' >"${d}/state/trial_slot"
    printf '3\n' >"${d}/state/trial_attempts"
    sup="$(spawn_mksh_pg "${ms}" "${WORK}/case-exhaust.log" "${START_SH}" --foreground --data-dir "${d}" --bin-dir "${WRAP_BIN}" --listen "127.0.0.1:${PORT_D}" --trial-timeout-s 5 --mock)"
    wait_for_file_absent "${d}/state/trial_slot" 25 || { cat "${WORK}/case-exhaust.log" >&2 || true; kill_pgid "${sup}"; return 1; }
    [[ "$(tr -d ' \r\n' <"${d}/state/active_slot")" == "a" ]]
    wait_for_file_nonempty "${d}/state/last_rollback_reason" 10
    grep -q "exhausted" "${d}/state/last_rollback_reason"
    kill_pgid "${sup}"
    echo "[bionic-shell] PASS Scenario D (attempts exhausted rollback)"
}

scenario_e() {
    local d="${WORK}/case-uninstall" sysfs="${WORK}/sysfs-uninstall" ms="${WORK}/mock-e"
    mkdir -p "${d}/state" "${d}/slots/a" "${d}/tailscale" "${d}/plugins/sample/state" "${d}/vpn/wg0" "${sysfs}/devices/platform/charger" "${ms}"
    install_mock_agent "${d}/slots/a" "healthy"
    printf '1\n' >"${sysfs}/devices/platform/charger/enable_sc"
    printf '0\n' >"${d}/state/tether_offload_base"; printf '0\n' >"${d}/state/wifi_on_base"
    printf 'screen_brightness=120\nscreen_brightness_mode=0\nscreen_off_timeout=60000\n' >"${d}/state/lcd_settings_base"
    printf 'com.example.debloat1\ncom.example.debloat2\n' >"${d}/state/disabled_packages.list"
    printf 'vendor.example.svc\n' >"${d}/state/stopped_services.list"
    printf '5355\n' >"${d}/state/doh_port"; : >"${d}/state/dev_adb_tailscale"
    printf '999999\n' >"${d}/plugins/sample/state/sample.pid"
    printf '999998\n' >"${d}/vpn/wg0/wg0.pid"; printf '999997\n' >"${d}/tailscale/tailscaled.pid"
    : >"${d}/tailscale/tailscaled.sock"; : >"${d}/lcd.token"; : >"${d}/stub.token"

    python3 - "${ms}" <<'PY'
import json, os, sys
st = sys.argv[1]
files = {
    "ipt_iptables.json": {
        "filter": ["-N LINKLAN_IN", "-N LINKLAN_FWD", "-A INPUT -j LINKLAN_IN", "-A LINKLAN_IN -j ACCEPT",
                   "-A INPUT -p tcp --dport 8882 -j DROP", "-A INPUT -i lo -p tcp --dport 5555 -j ACCEPT",
                   "-A INPUT -i tailscale0 -p tcp --dport 5555 -j ACCEPT", "-A INPUT -p tcp --dport 5555 -j DROP",
                   "-A tetherctrl_FORWARD -i ap0 -o tailscale0 -j ACCEPT", "-A tetherctrl_FORWARD -i tailscale0 -o ap0 -j ACCEPT",
                   "-A INPUT -i ap0 -p udp --dport 5355 -j ACCEPT", "-A INPUT -j BASELINE_KEEP"],
        "nat": ["-N LINKLAN_NAT", "-A POSTROUTING -o tailscale0 -j MASQUERADE",
                "-A PREROUTING -i ap0 -p udp --dport 53 -j REDIRECT --to-ports 5354",
                "-A PREROUTING -i ap0 -p tcp --dport 53 -j REDIRECT --to-ports 5355"],
        "mangle": [], "raw": [],
    },
    "ipt_ip6tables.json": {
        "filter": ["-N LINKLAN_IN6", "-A INPUT -j LINKLAN_IN6", "-A INPUT -p tcp --dport 5555 -j DROP",
                   "-A FORWARD -i ap0 -o ccmni0 -j DROP", "-A FORWARD -i ap0 -p udp --dport 53 -j DROP"],
        "mangle": [], "raw": [],
    },
    "ip_rules.json": {
        "-4": ["5240: from all lookup tailscale", "17500: from all fwmark 0x80000/0xff0000 lookup main", "32766: from all lookup main"],
        "-6": ["5240: from all lookup tailscale", "17500: from all fwmark 0x80000/0xff0000 lookup main", "32766: from all lookup main"],
    },
    "settings.json": {
        "global": {"tether_offload_disabled": "1", "wifi_on": "1"},
        "system": {"screen_brightness": "255", "screen_brightness_mode": "1", "screen_off_timeout": "0"},
    },
    "props.json": {"service.adb.tcp.port": "5555", "persist.vendor.service.atci.sim": "1", "sys.kte.exec.su": "1"},
}
for name, payload in files.items():
    json.dump(payload, open(os.path.join(st, name), "w"))
PY
    local rc=0
    set +e
    LINKLAN_MOCK_STATE="${ms}" run_mksh "${UNINSTALL_SH}" --data-dir "${d}" --sysfs-root "${sysfs}" --bin-dir "${WRAP_BIN}" >"${WORK}/case-uninstall.log" 2>&1
    rc=$?
    set -e
    if [[ -s "${WORK}/case-uninstall.log" || "${rc}" -ne 0 ]]; then
        echo "ERROR: uninstall.sh failed (rc=${rc}) or emitted unexpected stderr/stdout:" >&2
        cat "${WORK}/case-uninstall.log" >&2 || true
        return 1
    fi
    [[ ! -e "${d}" && "$(tr -d ' \r\n' <"${sysfs}/devices/platform/charger/enable_sc")" == "0" && -f "${ms}/rf_restored.marker" ]]

    python3 - "${ms}" <<'PY'
import json, os, sys
st = sys.argv[1]
ipt4, ipt6 = json.load(open(f"{st}/ipt_iptables.json")), json.load(open(f"{st}/ipt_ip6tables.json"))
for name, db in (("iptables", ipt4), ("ip6tables", ipt6)):
    for tbl, rules in db.items():
        for r in rules:
            for bad in ("LINKLAN_", "5555", "tailscale0", "8882"):
                assert bad not in r, f"{name}/{tbl} leaked {bad}: {r}"
assert "-A INPUT -j BASELINE_KEEP" in ipt4["filter"], "Baseline rule was destroyed!"
ipr = json.load(open(f"{st}/ip_rules.json"))
for fam in ("-4", "-6"):
    assert ipr[fam] == ["32766: from all lookup main"], f"ip {fam} mismatch: {ipr[fam]}"
assert json.load(open(f"{st}/settings.json")) == {
    "global": {"tether_offload_disabled": "0", "wifi_on": "0"},
    "system": {"screen_brightness": "120", "screen_brightness_mode": "0", "screen_off_timeout": "60000"},
}
props = json.load(open(f"{st}/props.json"))
assert props.get("service.adb.tcp.port") == "" and props.get("persist.vendor.service.atci.sim") == "0" and props.get("sys.kte.exec.su") == "", props
calls = [json.loads(line) for line in open(f"{st}/calls.log")]
for tool, args in [
    ("pm", ["enable", "com.example.debloat1"]), ("pm", ["enable", "com.example.debloat2"]),
    ("pm", ["uninstall", "com.openlinklan.lcd"]), ("pm", ["uninstall", "com.openlinklan.bootstub"]),
    ("setprop", ["ctl.start", "vendor.example.svc"]),
]:
    assert any(c["tool"] == tool and c["args"] == args for c in calls), f"missing {tool} {args}"
PY
    echo "[bionic-shell] PASS Scenario E (uninstall zero-diff baseline restoration)"
}

scenario_neg() {
    local d="${WORK}/case-neg-corrupt" ms="${WORK}/mock-n" sup="" bash_rc=0 tb_rc=0
    mkdir -p "${d}/state" "${d}/slots/a" "${d}/slots/b" "${ms}"
    install_mock_agent "${d}/slots/a" "healthy"
    printf 'a\n' >"${d}/state/active_slot"; printf 'b\n' >"${d}/state/trial_slot"; printf '0\n' >"${d}/state/trial_attempts"
    sup="$(spawn_mksh_pg "${ms}" "${WORK}/case-neg-corrupt.log" "${START_SH}" --foreground --data-dir "${d}" --bin-dir "${WRAP_BIN}" --listen "127.0.0.1:${PORT_N}" --trial-timeout-s 5 --mock)"
    set +e
    run_mksh -c 'declare -A map=([k]=v); echo "${map[k]}"' >"${WORK}/neg-bashism.log" 2>&1; bash_rc=$?
    run_toybox nc -N -w 1 127.0.0.1 1 >"${WORK}/neg-toybox.log" 2>&1; tb_rc=$?
    set -e
    [[ "${bash_rc}" -ne 0 ]] || { echo "Negative control failed: mksh accepted declare -A!" >&2; kill_pgid "${sup}"; return 1; }
    [[ "${tb_rc}" -ne 0 ]] || { echo "Negative control failed: toybox nc accepted -N!" >&2; kill_pgid "${sup}"; return 1; }
    wait_for_file_absent "${d}/state/trial_slot" 25 || { cat "${WORK}/case-neg-corrupt.log" >&2 || true; kill_pgid "${sup}"; return 1; }
    wait_for_file_nonempty "${d}/state/last_rollback_reason" 10
    grep -q "binary missing" "${d}/state/last_rollback_reason"
    kill_pgid "${sup}"
    printf '%s %s\n' "${bash_rc}" "${tb_rc}" >"${WORK}/neg-rcs.txt"
    echo "[bionic-shell] PASS Negative controls (bashism_rc=${bash_rc}, toybox_nc_N_rc=${tb_rc}, corrupt_trial_rollback=ok)"
}

echo "[bionic-shell] Running Scenarios A-E + negative controls in parallel..."
PIDS=()
for fn in scenario_a scenario_b scenario_c scenario_d scenario_e scenario_neg; do
    "${fn}" &
    PIDS+=($!)
done

FAIL=0
for pid in "${PIDS[@]}"; do
    wait "${pid}" || FAIL=1
done
[[ "${FAIL}" -eq 0 ]] || exit 1

read -r NEG_BASHISM_RC NEG_TOYBOX_RC <"${WORK}/neg-rcs.txt"
python3 - "${REPORT_JSON}" "${MKSH_VER}" "${TOYBOX_VER}" "${NEG_BASHISM_RC}" "${NEG_TOYBOX_RC}" <<'PY'
import json, sys, time
out_path, mksh_ver, toybox_ver, neg_bash_rc, neg_tb_rc = sys.argv[1:]
rep = {
    "tier": "bionic-shell", "ok": True, "skipped": False,
    "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "mksh_version": mksh_ver, "toybox_version": toybox_ver,
    "scenarios": {
        "promote_healthy_trial": True, "rollback_crash_trial": True,
        "rollback_timeout_trial": True, "rollback_max_attempts": True,
        "flock_exclusion": True, "uninstall_zero_diff_baseline": True,
    },
    "negative_controls": {
        "bashism_declare_A_rc": int(neg_bash_rc), "toybox_nc_N_rc": int(neg_tb_rc),
        "corrupt_missing_trial_rollback": True,
    },
}
open(out_path, "w", encoding="utf-8").write(json.dumps(rep, indent=2))
print(json.dumps(rep, indent=2))
PY
