#!/usr/bin/env bash
# Shared helpers for tools/sim-la7/{run-e2e,verify-all,verify-coverage}.sh & scripts/{dev-stack,soak-sim-la7}.sh

init_sim_paths() {
    TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/linklan-sim.XXXXXX")"
    DATA_DIR="${TMP_DIR}/data"
    BIN_DIR="${TMP_DIR}/bin"
    SYSFS_ROOT="${TMP_DIR}/sysfs"
    RILD_SOCK="${TMP_DIR}/rild-atci.sock"
    SHIM_STATE="${TMP_DIR}/shims-state.json"
    DNSMASQ_LEASES="${TMP_DIR}/dnsmasq.leases"
    SOFTAP_XML="${TMP_DIR}/WifiConfigStoreSoftAp.xml"
    HOSTAPD_CTRL_DIR="${TMP_DIR}/hostapd-ctrl"
    WLAN_DRIVER_PROC="${TMP_DIR}/wlan_driver"
    CA_DER="${TMP_DIR}/smdp-ca.der"
    OTA_PUBKEY="${TMP_DIR}/ota-pubkey.hex"
    PIDS=()
}

cleanup_sim() {
    local rc=$?
    local all_pids=() pid pid_file spid
    for pid_file in "${DATA_DIR:-}/state/supervisor.pid" "${DATA_DIR:-}/state/agent.pid"; do
        if [[ -n "${DATA_DIR:-}" && -f "${pid_file}" ]]; then
            spid="$(cat "${pid_file}" 2>/dev/null || true)"
            [[ -n "${spid}" ]] && all_pids+=("${spid}")
        fi
    done
    for pid in "${PIDS[@]:-}"; do
        [[ -n "${pid}" ]] && all_pids+=("${pid}")
    done
    # Send SIGTERM to all children in parallel, then wait briefly before SIGKILL.
    local alive=0
    for pid in "${all_pids[@]:-}"; do
        if kill -0 "${pid}" 2>/dev/null; then
            kill "${pid}" 2>/dev/null || true
            alive=1
        fi
    done
    if [[ "${alive}" -eq 1 ]]; then
        local i=0 any
        while (( i < 75 )); do
            any=0
            for pid in "${all_pids[@]:-}"; do
                if kill -0 "${pid}" 2>/dev/null; then
                    any=1
                    break
                fi
            done
            (( any == 0 )) && break
            sleep 0.02
            i=$((i + 1))
        done
        for pid in "${all_pids[@]:-}"; do
            kill -0 "${pid}" 2>/dev/null && kill -9 "${pid}" 2>/dev/null || true
        done
    fi
    for pid in "${PIDS[@]:-}"; do
        [[ -n "${pid}" ]] && wait "${pid}" 2>/dev/null || true
    done
    [[ -n "${TMP_DIR:-}" ]] && rm -rf "${TMP_DIR}"
    exit "${rc}"
}

pick_ports() {
    local n="${1:-1}"
    python3 -c '
import socket, sys
n = int(sys.argv[1])
socks = []
try:
    for _ in range(n):
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        socks.append(s)
    print(" ".join(str(s.getsockname()[1]) for s in socks))
finally:
    for s in socks:
        s.close()
' "${n}"
}

pick_port() {
    pick_ports 1
}

resolve_sim_bins() {
    local target_dir="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
    SIM_BIN="${target_dir}/debug/sim-la7"
    [[ -x "${SIM_BIN}" || ! -x "${SIM_DIR}/target/debug/sim-la7" ]] || SIM_BIN="${SIM_DIR}/target/debug/sim-la7"
    AGENT_BIN="${target_dir}/debug/linklan-agent"
    [[ -x "${AGENT_BIN}" || ! -x "${API_DIR}/target/debug/linklan-agent" ]] || AGENT_BIN="${API_DIR}/target/debug/linklan-agent"
    [[ -x "${SIM_BIN}" ]] || { echo "Missing sim-la7 binary: ${SIM_BIN}" >&2; return 1; }
    [[ -x "${AGENT_BIN}" ]] || { echo "Missing linklan-agent binary: ${AGENT_BIN}" >&2; return 1; }
}

stage_agent_slot_a() {
    mkdir -p "${DATA_DIR}/slots/a" "${DATA_DIR}/slots/b" "${DATA_DIR}/state"
    local abs_agent
    abs_agent="$(cd "$(dirname "${AGENT_BIN}")" && pwd)/$(basename "${AGENT_BIN}")"
    if ! ln -sf "${abs_agent}" "${DATA_DIR}/slots/a/linklan-agent" 2>/dev/null; then
        cp "${AGENT_BIN}" "${DATA_DIR}/slots/a/linklan-agent"
        chmod 0755 "${DATA_DIR}/slots/a/linklan-agent"
    fi
    printf 'a' > "${DATA_DIR}/state/active_slot"
}

start_sim_serve() {
    local log_path="$1"
    local ota_behavior="${2:-valid}"
    local tick_ms="${3:-100}"
    "${SIM_BIN}" serve \
        --rild-socket "${RILD_SOCK}" \
        --sysfs-root "${SYSFS_ROOT}" \
        --bin-dir "${BIN_DIR}" \
        --state-file "${SHIM_STATE}" \
        --dnsmasq-leases "${DNSMASQ_LEASES}" \
        --softap-xml "${SOFTAP_XML}" \
        --hostapd-ctrl-dir "${HOSTAPD_CTRL_DIR}" \
        --smdp-listen "127.0.0.1:${SMDP_PORT}" \
        --ca-der-out "${CA_DER}" \
        --ota-listen "127.0.0.1:${OTA_PORT}" \
        --ota-behavior "${ota_behavior}" \
        --pubkey-out "${OTA_PUBKEY}" \
        --control-listen "127.0.0.1:${CTRL_PORT}" \
        --agent-url "${BASE_URL}" \
        --data-dir "${DATA_DIR}" \
        --sim-slot 1 \
        --tick-ms "${tick_ms}" >"${log_path}" 2>&1 &
    PIDS+=($!)
}

wait_sim_health() {
    python3 - "${CTRL_URL}/_sim/health" "${RILD_SOCK}" "${CA_DER}" "${OTA_PUBKEY}" <<'PY'
import os, stat, sys, time, urllib.request
url, rild_sock, ca_der, ota_pub = sys.argv[1:5]
deadline = time.monotonic() + 30.0
while time.monotonic() < deadline:
    try:
        if stat.S_ISSOCK(os.stat(rild_sock).st_mode) and os.path.isfile(ca_der) and os.path.isfile(ota_pub):
            with urllib.request.urlopen(url, timeout=1.0) as r:
                if r.status == 200:
                    sys.exit(0)
    except Exception:
        pass
    time.sleep(0.015)
print("Timed out waiting for sim-la7 serve", file=sys.stderr)
sys.exit(1)
PY
}

export_agent_env() {
    export PATH="${BIN_DIR}:${PATH}"
    export SIM_LA7_STATE_FILE="${SHIM_STATE}"
    export SIM_LA7_SOFTAP_XML="${SOFTAP_XML}"
    export LINKLAN_LISTEN="127.0.0.1:${AGENT_PORT}"
    export LINKLAN_RILD_SOCKET="${RILD_SOCK}"
    export LINKLAN_SYSFS_ROOT="${SYSFS_ROOT}"
    export LINKLAN_BIN_DIR="${BIN_DIR}"
    export LINKLAN_DATA_DIR="${DATA_DIR}"
    export LINKLAN_DNSMASQ_LEASES="${DNSMASQ_LEASES}"
    export LINKLAN_SOFTAP_XML="${SOFTAP_XML}"
    export LINKLAN_HOSTAPD_CTRL_DIR="${HOSTAPD_CTRL_DIR}"
    : > "${WLAN_DRIVER_PROC}"
    export LINKLAN_WLAN_DRIVER_PROC="${WLAN_DRIVER_PROC}"
    export LINKLAN_SMDP_URL="https://127.0.0.1:${SMDP_PORT}"
    export LINKLAN_OTA_URL="http://127.0.0.1:${OTA_PORT}"
    export LINKLAN_OTA_PUBKEY="$(cat "${OTA_PUBKEY}")"
    export LINKLAN_CA_DER="${CA_DER}"
    export LINKLAN_DOH_LISTEN="127.0.0.1:${DOH_PORT}"
    export LINKLAN_TRIAL_TIMEOUT_S=5
    export LINKLAN_SKIP_SETUP_WAIT=true
    export LINKLAN_OTLP_ENDPOINT="off"
    export LINKLAN_SPEEDTEST_URL="${CTRL_URL}/_sim/speedtest"
    export LINKLAN_FAST_SYNC=1
    if [[ -n "${WEB_DIR_OVERRIDE:-}" ]]; then
        export LINKLAN_WEB_DIR="${WEB_DIR_OVERRIDE}"
    fi
}

start_agent() {
    local log_path="$1"
    bash "${API_DIR}/scripts/start.sh" \
        --foreground \
        --data-dir "${DATA_DIR}" \
        --bin-dir "${BIN_DIR}" \
        --sysfs-root "${SYSFS_ROOT}" \
        --rild-socket "${RILD_SOCK}" \
        --listen "127.0.0.1:${AGENT_PORT}" \
        --trial-timeout-s 5 \
        --allow-lan-hosts >"${log_path}" 2>&1 &
    PIDS+=($!)
}

wait_api_health() {
    python3 - "${BASE_URL}/api/health" "${DATA_DIR}/lcd.token" "${DATA_DIR}/stub.token" <<'PY'
import os, sys, time, urllib.request
url, lcd_tok, stub_tok = sys.argv[1:4]
deadline = time.monotonic() + 30.0
while time.monotonic() < deadline:
    try:
        if os.path.getsize(lcd_tok) > 0 and os.path.getsize(stub_tok) > 0:
            tok = open(lcd_tok, "r", encoding="utf-8").read().strip()
            req = urllib.request.Request(url, headers={"Authorization": f"Bearer {tok}"})
            with urllib.request.urlopen(req, timeout=1.0) as r:
                if r.status == 200:
                    sys.exit(0)
    except Exception:
        pass
    time.sleep(0.015)
print("Timed out waiting for linklan-agent /api/health", file=sys.stderr)
sys.exit(1)
PY
}
