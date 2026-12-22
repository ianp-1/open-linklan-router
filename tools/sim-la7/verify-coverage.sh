#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
API_DIR="${REPO_ROOT}/apps/api"
SIM_DIR="${SCRIPT_DIR}"
OUT_DIR="${REPO_ROOT}/.audit/verify/ceiling"
SKIP_RUST_BUILD=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) OUT_DIR="$2"; shift 2 ;;
        --skip-rust-build) SKIP_RUST_BUILD=1; shift ;;
        *) echo "Usage: $0 [--out <dir>] [--skip-rust-build]" >&2; exit 2 ;;
    esac
done

mkdir -p "${OUT_DIR}"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$HOME/.bun/bin:$PATH"
TARGET_HOST="${CARGO_TARGET_DIR:-${HOME}/.cache/open-linklan/target-host}"

if [[ "${SKIP_RUST_BUILD}" -eq 0 ]]; then
    mkdir -p "${TARGET_HOST}"
    echo "[coverage] Building sim-la7 and linklan-agent..."
    LINKLAN_SKIP_WEB_DIST=1 CARGO_TARGET_DIR="${TARGET_HOST}" \
        cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7 --bin linklan-agent
fi

# shellcheck source=lib-sim.sh
source "${SCRIPT_DIR}/lib-sim.sh"
init_sim_paths
trap cleanup_sim EXIT INT TERM
COV_LOG="${OUT_DIR}/runtime-coverage.jsonl"
rm -f "${COV_LOG}"

if [[ "${SKIP_RUST_BUILD}" -eq 1 ]]; then
    resolve_sim_bins
else
    SIM_BIN="${TARGET_HOST}/debug/sim-la7"
    AGENT_BIN="${TARGET_HOST}/debug/linklan-agent"
fi
read -r AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT < <(pick_ports 5)
BASE_URL="http://127.0.0.1:${AGENT_PORT}"
CTRL_URL="http://127.0.0.1:${CTRL_PORT}"

stage_agent_slot_a
start_sim_serve "${TMP_DIR}/sim-serve.log" valid
wait_sim_health
export_agent_env
export LINKLAN_COVERAGE_LOG="${COV_LOG}"
start_agent "${TMP_DIR}/agent.log"
wait_api_health

echo "[coverage] Running full OpenAPI & 8-SSE-event happy-path probe + negative control..."
python3 "${SCRIPT_DIR}/coverage-probe.py" \
    --agent-url "${BASE_URL}" \
    --ctrl-url "${CTRL_URL}" \
    --data-dir "${DATA_DIR}" \
    --openapi "${REPO_ROOT}/contracts/openapi.json" \
    --allowlist "${REPO_ROOT}/contracts/coverage-allowlist.json" \
    --coverage-log "${COV_LOG}" \
    --out "${OUT_DIR}/coverage-report.json" \
    --verify-negative-control
