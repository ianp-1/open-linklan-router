#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
OUT_DIR="${REPO_ROOT}/.audit/verify/ceiling"
SSE_CYCLES=50
API_POLLS=200

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) OUT_DIR="$2"; shift 2 ;;
        --sse-cycles) SSE_CYCLES="$2"; shift 2 ;;
        --api-polls) API_POLLS="$2"; shift 2 ;;
        *) echo "Usage: $0 [--out <dir>] [--sse-cycles N] [--api-polls N]" >&2; exit 2 ;;
    esac
done

mkdir -p "${OUT_DIR}"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$HOME/.bun/bin:$PATH"
CACHE_DIR="${HOME}/.cache/open-linklan"
TARGET_HOST="${CACHE_DIR}/target-host"
TARGET_MUSL="${CACHE_DIR}/target-aarch64-musl"
TARGET_X86_MUSL="${CACHE_DIR}/target-x86_64-musl"
mkdir -p "${TARGET_HOST}" "${TARGET_MUSL}" "${TARGET_X86_MUSL}"

# 1. Ensure apps/web dist exists (embedded into release-ci linklan-agent)
if [[ ! -f "${REPO_ROOT}/apps/web/dist/index.html" ]]; then
    echo "[aarch64] Building apps/web..."
    (cd "${REPO_ROOT}/apps/web" && bun install --frozen-lockfile --prefer-offline && bun run build)
fi

# 2. Cross-compile static aarch64-unknown-linux-musl linklan-agent (release-ci)
echo "[aarch64] Building linklan-agent (aarch64-unknown-linux-musl, release-ci)..."
CARGO_TARGET_DIR="${TARGET_MUSL}" \
    cargo zigbuild --manifest-path "${REPO_ROOT}/Cargo.toml" \
    --target aarch64-unknown-linux-musl --profile release-ci --bin linklan-agent

AARCH64_BIN="${TARGET_MUSL}/aarch64-unknown-linux-musl/release-ci/linklan-agent"
FILE_OUT="$(file "${AARCH64_BIN}")"
echo "[aarch64] file: ${FILE_OUT}"
[[ "${FILE_OUT}" == *"ARM aarch64"* && "${FILE_OUT}" == *"statically linked"* ]] || {
    echo "Expected static ARM aarch64 ELF, got: ${FILE_OUT}" >&2
    exit 1
}
BIN_SIZE="$(stat -c%s "${AARCH64_BIN}")"
MAX_SIZE=$((10 * 1024 * 1024))
echo "[aarch64] binary size: ${BIN_SIZE} bytes (<= ${MAX_SIZE})"
(( BIN_SIZE <= MAX_SIZE )) || { echo "Binary exceeds 10 MiB cap" >&2; exit 1; }
READELF_D="$(readelf -d "${AARCH64_BIN}" 2>&1 || true)"
if echo "${READELF_D}" | grep -q "(NEEDED)"; then
    echo "Expected zero NEEDED dynamic libs, got: ${READELF_D}" >&2
    exit 1
fi

# 3. Register qemu-aarch64-static binfmt_misc if not yet registered
QEMU_BIN="$(command -v qemu-aarch64-static || command -v qemu-aarch64)"
if [[ ! -e /proc/sys/fs/binfmt_misc/qemu-aarch64 ]]; then
    echo "[aarch64] Registering qemu-aarch64 binfmt_misc handler..."
    REG_LINE=":qemu-aarch64:M::\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\xb7\x00:\xff\xff\xff\xff\xff\xff\xff\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff:${QEMU_BIN}:OCF"
    sudo -n sh -c "printf '%s\n' '${REG_LINE}' > /proc/sys/fs/binfmt_misc/register"
fi

# Verify unmodified execution of aarch64 ELF via binfmt_misc
"${AARCH64_BIN}" --help >/dev/null

# 4. Build host sim-la7 + native x86_64-musl linklan-agent (for uninflated VmRSS <= 24 MiB measurement)
echo "[aarch64] Building host sim-la7 and native x86_64-musl linklan-agent..."
LINKLAN_SKIP_WEB_DIST=1 CARGO_TARGET_DIR="${TARGET_HOST}" \
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7
CARGO_TARGET_DIR="${TARGET_X86_MUSL}" \
    cargo zigbuild --manifest-path "${REPO_ROOT}/Cargo.toml" \
    --target x86_64-unknown-linux-musl --profile release-ci --bin linklan-agent
X86_MUSL_BIN="${TARGET_X86_MUSL}/x86_64-unknown-linux-musl/release-ci/linklan-agent"

# 5. Stage aarch64 binary into fake target dir and run the ENTIRE run-e2e.sh under real binfmt_misc QEMU
E2E_TARGET="$(mktemp -d /tmp/linklan-a64-e2e.XXXXXX)"
trap 'rm -rf "${E2E_TARGET}"' EXIT
mkdir -p "${E2E_TARGET}/debug"
ln -sf "${TARGET_HOST}/debug/sim-la7" "${E2E_TARGET}/debug/sim-la7"
ln -sf "${AARCH64_BIN}" "${E2E_TARGET}/debug/linklan-agent"

echo "[aarch64] Running full tools/sim-la7/run-e2e.sh with REAL aarch64-musl linklan-agent..."
SIM_LA7_SKIP_BUILD=1 CARGO_TARGET_DIR="${E2E_TARGET}" bash "${SCRIPT_DIR}/run-e2e.sh"

# 6. Run live Soak & Leak Gate on BOTH native x86_64-musl (true RSS <= 24 MiB) and aarch64-musl (FD flatness)
API_DIR="${REPO_ROOT}/apps/api"
SIM_DIR="${SCRIPT_DIR}"
# shellcheck source=lib-sim.sh
source "${SCRIPT_DIR}/lib-sim.sh"

run_soak() {
    local label="$1" agent_path="$2" max_rss_kb="$3" soak_out="$4"
    (
        init_sim_paths
        trap cleanup_sim EXIT INT TERM
        SIM_BIN="${TARGET_HOST}/debug/sim-la7"
        AGENT_BIN="${agent_path}"
        AGENT_PORT="$(pick_port)"
        CTRL_PORT="$(pick_port)"
        DOH_PORT="$(pick_port)"
        SMDP_PORT="$(pick_port)"
        OTA_PORT="$(pick_port)"
        BASE_URL="http://127.0.0.1:${AGENT_PORT}"
        CTRL_URL="http://127.0.0.1:${CTRL_PORT}"
        stage_agent_slot_a
        start_sim_serve "${TMP_DIR}/sim.log" valid
        wait_sim_health
        export_agent_env
        start_agent "${TMP_DIR}/agent.log"
        wait_api_health
        local apid
        apid="$(cat "${DATA_DIR}/state/agent.pid")"
        # Resolve actual child PID if start.sh forked
        if [[ -f "${DATA_DIR}/state/agent.pid" ]]; then
            apid="$(cat "${DATA_DIR}/state/agent.pid")"
        fi
        python3 "${SCRIPT_DIR}/soak-probe.py" \
            --label "${label}" \
            --agent-url "${BASE_URL}" \
            --ctrl-url "${CTRL_URL}" \
            --agent-pid "${apid}" \
            --sse-cycles "${SSE_CYCLES}" \
            --api-polls "${API_POLLS}" \
            --concurrency 8 \
            --max-rss-kb "${max_rss_kb}" \
            --max-fd-drift 2 \
            --out "${soak_out}"
    )
}

echo "[aarch64] Running soak & leak gate on native x86_64-musl (VmRSS <= 24 MiB)..."
run_soak "x86_64-musl" "${X86_MUSL_BIN}" 24576 "${OUT_DIR}/soak-x86_64-musl.json"

echo "[aarch64] Running soak & leak gate on aarch64-musl under QEMU (FD flatness)..."
run_soak "aarch64-musl-qemu" "${AARCH64_BIN}" 0 "${OUT_DIR}/soak-aarch64-musl.json"

python3 - "${OUT_DIR}" "${FILE_OUT}" "${BIN_SIZE}" <<'PY'
import json, os, sys, time
out_dir, file_out, bin_size = sys.argv[1], sys.argv[2], int(sys.argv[3])
s_native = json.load(open(os.path.join(out_dir, "soak-x86_64-musl.json")))
s_a64 = json.load(open(os.path.join(out_dir, "soak-aarch64-musl.json")))
report = {
    "tier": "aarch64",
    "ok": bool(s_native["ok"] and s_a64["ok"]),
    "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "binary_file": file_out,
    "binary_size_bytes": bin_size,
    "full_run_e2e_aarch64": True,
    "soak_native_x86_64_musl": s_native,
    "soak_aarch64_musl_qemu": s_a64,
}
with open(os.path.join(out_dir, "aarch64-report.json"), "w", encoding="utf-8") as f:
    json.dump(report, f, indent=2)
print(json.dumps(report, indent=2))
if not report["ok"]:
    raise SystemExit(1)
PY
