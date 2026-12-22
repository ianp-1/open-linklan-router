#!/usr/bin/env bash
set -euo pipefail

DURATION=600
while [[ $# -gt 0 ]]; do
    case "$1" in
        --duration) DURATION="${2:?missing value for --duration}"; shift 2 ;;
        -h|--help) echo "Usage: $0 [--duration <seconds>]"; exit 0 ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done
[[ "${DURATION}" =~ ^[0-9]+$ ]] || { echo "Invalid --duration: ${DURATION}" >&2; exit 2; }

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
API_DIR="${REPO_ROOT}/apps/api"
SIM_DIR="${REPO_ROOT}/tools/sim-la7"
# shellcheck source=../tools/sim-la7/lib-sim.sh
source "${SIM_DIR}/lib-sim.sh"

init_sim_paths
SIM_PID=""
AGENT_PID=""

cleanup() {
    local rc=$?
    for pid in "${AGENT_PID:-}" "${SIM_PID:-}"; do
        [[ -n "${pid}" ]] && kill -0 "${pid}" 2>/dev/null && kill "${pid}" 2>/dev/null || true
    done
    for pid in "${AGENT_PID:-}" "${SIM_PID:-}"; do
        [[ -n "${pid}" ]] && wait "${pid}" 2>/dev/null || true
    done
    rm -rf "${TMP_DIR}"
    exit "${rc}"
}
trap cleanup EXIT INT TERM

wait_for_file() {
    local path="$1" max_s="${2:-15}"
    local deadline=$((SECONDS + max_s))
    while (( SECONDS < deadline )); do
        [[ -e "${path}" ]] && return 0
        sleep 0.05
    done
    echo "Timed out waiting for ${path}" >&2
    return 1
}

read_rss_kb() { awk '/^VmRSS:/ {print $2}' "/proc/${1}/status" 2>/dev/null || echo 0; }
read_fd_count() { ls -1 "/proc/${1}/fd" 2>/dev/null | wc -l | tr -d ' '; }
read_proc_ticks() { awk '{print $14 + $15}' "/proc/${1}/stat" 2>/dev/null || echo 0; }

TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
echo "[soak] Building sim-la7 and release linklan-agent..."
cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7 >/dev/null
SIM_BIN="${TARGET_DIR}/debug/sim-la7"
[[ -x "${SIM_BIN}" || ! -x "${SIM_DIR}/target/debug/sim-la7" ]] || SIM_BIN="${SIM_DIR}/target/debug/sim-la7"

if [[ -n "${LINKLAN_AGENT_BIN:-}" ]]; then
    AGENT_BIN="${LINKLAN_AGENT_BIN}"
else
    HOST_MUSL="$(uname -m)-unknown-linux-musl"
    if command -v cargo-zigbuild >/dev/null 2>&1 && command -v zig >/dev/null 2>&1 && rustup target list --installed 2>/dev/null | grep -Fxq "${HOST_MUSL}"; then
        cargo zigbuild --release --manifest-path "${REPO_ROOT}/Cargo.toml" --bin linklan-agent --target "${HOST_MUSL}" >/dev/null
        AGENT_BIN="${TARGET_DIR}/${HOST_MUSL}/release/linklan-agent"
        [[ -x "${AGENT_BIN}" || ! -x "${API_DIR}/target/${HOST_MUSL}/release/linklan-agent" ]] || AGENT_BIN="${API_DIR}/target/${HOST_MUSL}/release/linklan-agent"
    else
        export MALLOC_MMAP_THRESHOLD_=131072
        cargo build --release --manifest-path "${REPO_ROOT}/Cargo.toml" --bin linklan-agent >/dev/null
        AGENT_BIN="${TARGET_DIR}/release/linklan-agent"
        [[ -x "${AGENT_BIN}" || ! -x "${API_DIR}/target/release/linklan-agent" ]] || AGENT_BIN="${API_DIR}/target/release/linklan-agent"
    fi
fi
[[ -x "${AGENT_BIN}" ]] || { echo "Missing agent binary: ${AGENT_BIN}" >&2; exit 1; }

read -r AGENT_PORT DOH_PORT CLOSED_PORT CTRL_PORT SMDP_PORT OTA_PORT < <(pick_ports 6)
BASE_URL="http://127.0.0.1:${AGENT_PORT}"
CTRL_URL="http://127.0.0.1:${CTRL_PORT}"

mkdir -p "${DATA_DIR}/slots/a" "${DATA_DIR}/slots/b" "${DATA_DIR}/state"
export SIM_LA7_STATE_FILE="${SHIM_STATE}" PATH="${BIN_DIR}:${PATH}"

start_sim() {
    rm -f "${RILD_SOCK}"
    start_sim_serve "${TMP_DIR}/sim-serve.log" valid 100
    SIM_PID="${PIDS[${#PIDS[@]}-1]}"
    wait_for_file "${RILD_SOCK}" 15
    wait_for_file "${SYSFS_ROOT}/class/power_supply/battery/capacity" 15
}

start_sim
export LINKLAN_OTLP_ENDPOINT="off" LINKLAN_FAST_SYNC=1
"${AGENT_BIN}" \
    --listen "127.0.0.1:${AGENT_PORT}" --data-dir "${DATA_DIR}" --bin-dir "${BIN_DIR}" \
    --sysfs-root "${SYSFS_ROOT}" --rild-socket "${RILD_SOCK}" \
    --doh-listen "127.0.0.1:${DOH_PORT}" --allow-lan-hosts >"${TMP_DIR}/agent.log" 2>&1 &
AGENT_PID=$!

wait_api_health

COOKIE_JAR="${TMP_DIR}/cookies.txt"
curl -sf -c "${COOKIE_JAR}" -X POST "${BASE_URL}/api/auth/setup" -H 'Content-Type: application/json' -d '{"password":"SoakTestAdmin123!"}' >/dev/null
curl -sf -b "${COOKIE_JAR}" -c "${COOKIE_JAR}" -X POST "${BASE_URL}/api/auth/login" -H 'Content-Type: application/json' -d '{"password":"SoakTestAdmin123!"}' >/dev/null
BEARER_TOKEN="$(curl -sf -b "${COOKIE_JAR}" -X POST "${BASE_URL}/api/auth/tokens" -H "Origin: ${BASE_URL}" -H 'Content-Type: application/json' -d '{"label":"soak-runner"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')"
AUTH_HDR="Authorization: Bearer ${BEARER_TOKEN}"

echo "[soak] Enabling DoH and sending 520 DNS queries to 127.0.0.1:${DOH_PORT}..."
curl -sf -H "${AUTH_HDR}" -X PUT "${BASE_URL}/api/services/doh" -H 'Content-Type: application/json' \
    -d "{\"enabled\":true,\"provider\":\"custom\",\"custom_url\":\"https://127.0.0.1:${CLOSED_PORT}/dns-query\"}" >/dev/null

python3 - "${DOH_PORT}" <<'PY'
import socket, struct, sys
port = int(sys.argv[1])
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.settimeout(2.0)
def build_query(txid, label):
    qname = b"".join(bytes([len(p)]) + p.encode("ascii") for p in label.split(".")) + b"\x00"
    return struct.pack("!HHHHHH", txid, 0x0100, 1, 0, 0, 0) + qname + struct.pack("!HH", 1, 1)
replied = 0
for i in range(520):
    sock.sendto(build_query((i + 1) & 0xFFFF, f"soak-{i % 260}.openlinklan.test"), ("127.0.0.1", port))
    try:
        if len(sock.recvfrom(512)[0]) >= 12:
            replied += 1
    except socket.timeout:
        pass
sock.close()
assert replied >= 500, f"Expected >= 500 DoH responses, got {replied}"
print(f"[soak] DoH UDP burst complete: {replied}/520 DNS replies received")
PY

DOH_TOTAL="$(curl -sf -H "${AUTH_HDR}" "${BASE_URL}/api/services/doh" | python3 -c 'import json,sys; print(json.load(sys.stdin)["queries_total"])')"
(( DOH_TOTAL >= 500 )) || { echo "Expected queries_total >= 500, got ${DOH_TOTAL}" >&2; exit 1; }

sleep 1
BASE_FD="$(read_fd_count "${AGENT_PID}")"
BASE_RSS_KB="$(read_rss_kb "${AGENT_PID}")"
echo "[soak] Warm baseline: rss=${BASE_RSS_KB} KB, fds=${BASE_FD}, duration=${DURATION}s"

IDLE_WINDOW=6; (( DURATION < 30 )) && IDLE_WINDOW=3
CHURN_SECS=$((DURATION - IDLE_WINDOW)); (( CHURN_SECS < 6 )) && CHURN_SECS=6
RECONNECT_AT=$((CHURN_SECS / 2))
START_EPOCH=$SECONDS; SSE_CYCLES=0; DID_RECONNECT=0

while (( SECONDS - START_EPOCH < CHURN_SECS )); do
    ELAPSED=$((SECONDS - START_EPOCH))
    if (( DID_RECONNECT == 0 && ELAPSED >= RECONNECT_AT )); then
        echo "[soak] Injecting rild-atci disconnect & reconnect at +${ELAPSED}s..."
        kill "${SIM_PID}" 2>/dev/null || true
        wait "${SIM_PID}" 2>/dev/null || true
        sleep 1
        start_sim
        recovered=0
        for _ in $(seq 1 40); do
            if curl -sf -H "${AUTH_HDR}" "${BASE_URL}/api/health" | grep -q '"rild_connected":true'; then
                recovered=1; break
            fi
            curl -sf -H "${AUTH_HDR}" "${BASE_URL}/api/modem/bands" >/dev/null 2>&1 || true
            sleep 0.1
        done
        (( recovered == 1 )) || { echo "rild-atci failed to reconnect" >&2; exit 1; }
        DID_RECONNECT=1
        echo "[soak] rild-atci reconnected cleanly."
    fi
    curl -sfN --max-time 1.2 -H "${AUTH_HDR}" "${BASE_URL}/api/events" >"${TMP_DIR}/sse_cycle.txt" 2>/dev/null || true
    SSE_CYCLES=$((SSE_CYCLES + 1))
    if (( SSE_CYCLES % 5 == 0 )); then
        RSS_NOW="$(read_rss_kb "${AGENT_PID}")"
        FD_NOW="$(read_fd_count "${AGENT_PID}")"
        (( RSS_NOW <= 24576 )) || { echo "RSS budget exceeded mid-soak: ${RSS_NOW} KB > 24576 KB" >&2; exit 1; }
        echo "[soak] cycle=${SSE_CYCLES} rss=${RSS_NOW} KB fds=${FD_NOW}"
    fi
    sleep 0.2
done

echo "[soak] Measuring idle CPU and FD/RSS stability over ${IDLE_WINDOW}s with sse_subscribers == 0..."
sleep 2
TICKS_BEFORE="$(read_proc_ticks "${AGENT_PID}")"
sleep "${IDLE_WINDOW}"
TICKS_AFTER="$(read_proc_ticks "${AGENT_PID}")"
END_RSS_KB="$(read_rss_kb "${AGENT_PID}")"
END_FD="$(read_fd_count "${AGENT_PID}")"

python3 - "${TICKS_BEFORE}" "${TICKS_AFTER}" "${IDLE_WINDOW}" "${END_RSS_KB}" "${BASE_FD}" "${END_FD}" <<'PY'
import os, sys
t0, t1, win_s, rss_kb, fd0, fd1 = [int(x) for x in sys.argv[1:7]]
cpu_pct = ((t1 - t0) / os.sysconf("SC_CLK_TCK")) / max(win_s, 1) * 100.0
fd_delta = fd1 - fd0
print(f"[soak] Final metrics: rss={rss_kb} KB (<=24576 KB), fd_base={fd0}, fd_end={fd1} (delta={fd_delta}), idle_cpu={cpu_pct:.2f}%")
assert rss_kb <= 24576, f"RSS exceeded 24 MB: {rss_kb} KB"
assert fd_delta <= 4, f"FD leak detected: base={fd0}, end={fd1}, delta={fd_delta}"
assert cpu_pct < 5.0, f"Idle CPU too high at sse_subscribers==0: {cpu_pct:.2f}%"
PY

curl -sf -H "${AUTH_HDR}" "${BASE_URL}/api/health" | python3 -c 'import json,sys; h=json.load(sys.stdin); assert h["status"]=="ok" and h["rild_connected"] is True, h'
echo "[soak] PASS: ${SSE_CYCLES} SSE cycles, ${DOH_TOTAL} DoH queries, rild reconnect=${DID_RECONNECT}, RSS=${END_RSS_KB} KB, FDs=${END_FD}"
