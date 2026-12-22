#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
API_DIR="${REPO_ROOT}/apps/api"
SIM_DIR="${REPO_ROOT}/tools/sim-la7"
WEB_DIR="${REPO_ROOT}/apps/web"
NO_WEB=0 SKIP_BUILD=0

# shellcheck source=../tools/sim-la7/lib-sim.sh
source "${SIM_DIR}/lib-sim.sh"

usage() {
    cat <<'EOF'
Usage: scripts/dev-stack.sh [--no-web] [--skip-build] [--help]

Starts a local simulated open-linklan dev stack:
  1. tools/sim-la7 serve (virtual rild-atci, sysfs, SM-DP+, OTA, shims)
  2. linklan-agent --web-dir <apps/web/dist>
  3. Vite HMR dev server in apps/web (unless --no-web is passed)

Options:
  --no-web       Do not start Vite HMR dev server (agent + sim-la7 only)
  --skip-build   Reuse existing target/debug binaries without running cargo build
  --help         Show this help text
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-web) NO_WEB=1; shift ;;
        --skip-build) SKIP_BUILD=1; shift ;;
        --help|-h) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

wait_for_url() {
    local url="$1" label="$2" pid="$3" log_path="$4" timeout_s="${5:-30}"
    local deadline=$((SECONDS + timeout_s))
    while (( SECONDS < deadline )); do
        if ! kill -0 "${pid}" 2>/dev/null; then
            echo "[dev-stack] ${label} exited early (see ${log_path})" >&2
            cat "${log_path}" >&2 || true
            return 1
        fi
        curl -sf "${url}" >/dev/null 2>&1 && return 0
        sleep 0.05
    done
    echo "[dev-stack] Timed out waiting for ${label} at ${url} (see ${log_path})" >&2
    cat "${log_path}" >&2 || true
    return 1
}

init_sim_paths
STATIC_WEB_DIR="${TMP_DIR}/empty-web"
trap cleanup_sim EXIT INT TERM
mkdir -p "${DATA_DIR}/state" "${BIN_DIR}" "${SYSFS_ROOT}" "${HOSTAPD_CTRL_DIR}" "${STATIC_WEB_DIR}"

if [[ "${SKIP_BUILD}" -eq 0 ]]; then
    echo "[dev-stack] Building sim-la7 and linklan-agent..."
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7 --bin linklan-agent
fi
resolve_sim_bins

read -r AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT WEB_PORT < <(pick_ports 6)
BASE_URL="http://127.0.0.1:${AGENT_PORT}"
CTRL_URL="http://127.0.0.1:${CTRL_PORT}"
SMDP_URL="https://127.0.0.1:${SMDP_PORT}"
OTA_URL="http://127.0.0.1:${OTA_PORT}"
VITE_URL="http://127.0.0.1:${WEB_PORT}"

SERVE_WEB_DIR="${STATIC_WEB_DIR}"
[[ -f "${WEB_DIR}/dist/index.html" ]] && SERVE_WEB_DIR="${WEB_DIR}/dist"

echo "[dev-stack] Starting sim-la7 serve..."
start_sim_serve "${TMP_DIR}/sim-la7.log" valid 250
wait_sim_health

echo "[dev-stack] Starting linklan-agent --web-dir ${SERVE_WEB_DIR}..."
export_agent_env
"${AGENT_BIN}" \
    --listen "127.0.0.1:${AGENT_PORT}" \
    --data-dir "${DATA_DIR}" \
    --bin-dir "${BIN_DIR}" \
    --sysfs-root "${SYSFS_ROOT}" \
    --rild-socket "${RILD_SOCK}" \
    --dnsmasq-leases "${DNSMASQ_LEASES}" \
    --softap-xml "${SOFTAP_XML}" \
    --hostapd-ctrl-dir "${HOSTAPD_CTRL_DIR}" \
    --smdp-url "${SMDP_URL}" \
    --ca-der "${CA_DER}" \
    --ota-url "${OTA_URL}" \
    --ota-pubkey "$(cat "${OTA_PUBKEY}")" \
    --doh-listen "127.0.0.1:${DOH_PORT}" \
    --web-dir "${SERVE_WEB_DIR}" \
    --allow-lan-hosts >"${TMP_DIR}/linklan-agent.log" 2>&1 &
PIDS+=($!)
wait_api_health

if [[ "${NO_WEB}" -eq 0 ]]; then
    if command -v bun >/dev/null 2>&1; then
        echo "[dev-stack] Starting Vite HMR dev server with /api proxy -> ${BASE_URL}..."
        VITE_CONFIG="${TMP_DIR}/vite.dev.config.mjs"
        cat >"${VITE_CONFIG}" <<'EOF'
import { createRequire } from "node:module";
import path from "node:path";
const webDir = process.env.DEV_STACK_WEB_DIR;
const agentUrl = process.env.DEV_STACK_AGENT_URL;
const { loadConfigFromFile, mergeConfig } = createRequire(path.join(webDir, "package.json"))("vite");
export default async (env) => {
  const loaded = await loadConfigFromFile(env, path.join(webDir, "vite.config.ts"), webDir);
  if (!loaded) throw new Error(`Failed to load base Vite config in ${webDir}`);
  return mergeConfig(loaded.config, { root: webDir, server: { proxy: { "/api": { target: agentUrl, changeOrigin: false, ws: false } } } });
};
EOF
        DEV_STACK_WEB_DIR="${WEB_DIR}" DEV_STACK_AGENT_URL="${BASE_URL}" \
            bun run --cwd "${WEB_DIR}" dev -- --config "${VITE_CONFIG}" --host 127.0.0.1 --port "${WEB_PORT}" >"${TMP_DIR}/vite.log" 2>&1 &
        VITE_PID=$!
        PIDS+=("${VITE_PID}")
        wait_for_url "${VITE_URL}/" "vite" "${VITE_PID}" "${TMP_DIR}/vite.log" 30
    else
        echo "[dev-stack] WARNING: 'bun' not found; skipping Vite HMR server (pass --no-web to silence)." >&2
        NO_WEB=1
    fi
fi

cat <<EOF

[dev-stack] open-linklan local simulator stack is running
  Agent API / Web UI : ${BASE_URL} (serving --web-dir ${SERVE_WEB_DIR})
  sim-la7 Control    : ${CTRL_URL}/_sim/health
  Mock SM-DP+ (TLS)  : ${SMDP_URL}
  Mock OTA server    : ${OTA_URL}
  Temp state & logs  : ${TMP_DIR}
  Loopback token file: ${DATA_DIR}/lcd.token
EOF
[[ "${NO_WEB}" -eq 0 ]] && echo "  Vite HMR (apps/web): ${VITE_URL}"
cat <<'EOF'

[dev-stack] Credentials note:
  No real or pre-seeded credentials exist. On first boot, complete onboarding
  in the UI or run POST /api/auth/setup with a temporary local dev password
  (8+ chars). Ephemeral loopback tokens are generated fresh under data/lcd.token.
  Press Ctrl+C to stop all processes and clean up temporary state.
EOF

wait -n "${PIDS[@]}"
