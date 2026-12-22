#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
API_DIR="${REPO_ROOT}/apps/api"
SIM_DIR="${REPO_ROOT}/tools/sim-la7"
WEB_DIR="${REPO_ROOT}/apps/web"
LCD_DIR="${REPO_ROOT}/apps/lcd"
OUT_DIR="${REPO_ROOT}/.audit/verify/full-sim"
SKIP_WEB_BUILD=0
SKIP_RUST_BUILD=0
SKIP_RUN_E2E=0
SKIP_LCD_JVM=0
SKIP_COVERAGE=0
WEB_DIR_OVERRIDE=""
# shellcheck source=lib-sim.sh
source "${SCRIPT_DIR}/lib-sim.sh"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) OUT_DIR="$2"; shift 2 ;;
        --skip-web-build) SKIP_WEB_BUILD=1; shift ;;
        --skip-rust-build) SKIP_RUST_BUILD=1; shift ;;
        --skip-run-e2e) SKIP_RUN_E2E=1; shift ;;
        --skip-lcd-jvm) SKIP_LCD_JVM=1; shift ;;
        --skip-coverage) SKIP_COVERAGE=1; shift ;;
        --web-dir) WEB_DIR_OVERRIDE="$2"; shift 2 ;;
        *) echo "Usage: $0 [--out <dir>] [--skip-web-build] [--skip-rust-build] [--skip-run-e2e] [--skip-lcd-jvm] [--skip-coverage] [--web-dir <dir>]" >&2; exit 2 ;;
    esac
done

mkdir -p "${OUT_DIR}/web-e2e" "${OUT_DIR}/lcd-live" "${OUT_DIR}/logs"
init_sim_paths
STAGES_FILE="${TMP_DIR}/stages.tsv"
: > "${STAGES_FILE}"
trap cleanup_sim EXIT INT TERM

record_stage() {
    printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" "${5:-}" >> "${STAGES_FILE}"
}

run_stage() {
    local name="$1"; shift
    local log_path="${OUT_DIR}/logs/${name}.log"
    local t0="${SECONDS}" rc=0 dur
    echo "[verify-all] Running stage: ${name}..."
    set +e
    "$@" >"${log_path}" 2>&1
    rc=$?
    set -e
    dur=$((SECONDS - t0))
    if [[ ${rc} -eq 0 ]]; then
        record_stage "${name}" "passed" "${dur}" "${log_path}"
        echo "[verify-all] PASS: ${name} (${dur}s)"
        return 0
    fi
    record_stage "${name}" "failed" "${dur}" "${log_path}" "exit code ${rc}"
    echo "[verify-all] FAIL: ${name} (${dur}s) — see ${log_path}" >&2
    tail -n 30 "${log_path}" >&2 || true
    return 1
}

collect_stage() {
    local name="$1" pid="$2" t0="$3" log_path="$4"
    [[ -n "${pid}" ]] || return 0
    local rc=0 dur
    set +e; wait "${pid}"; rc=$?; set -e
    dur=$((SECONDS - t0))
    if [[ "${rc}" -eq 0 ]]; then
        record_stage "${name}" "passed" "${dur}" "${log_path}"
        echo "[verify-all] PASS: ${name} (${dur}s, overlapped)"
    else
        record_stage "${name}" "failed" "${dur}" "${log_path}" "exit code ${rc}"
        echo "[verify-all] FAIL: ${name} (${dur}s) — see ${log_path}" >&2
        tail -n 30 "${log_path}" >&2 || true
        OVERALL_RC=1
    fi
}

build_web() {
    local dist_dir="${WEB_DIR_OVERRIDE:-${WEB_DIR}/dist}"
    if [[ "${SKIP_WEB_BUILD}" -eq 1 ]]; then
        [[ -f "${dist_dir}/index.html" ]] && { echo "Using prebuilt ${dist_dir}/index.html (--skip-web-build)"; return 0; }
        echo "Missing ${dist_dir}/index.html with --skip-web-build" >&2; return 1
    fi
    if command -v bun >/dev/null 2>&1; then bun run --cwd "${WEB_DIR}" build
    elif command -v bun.exe >/dev/null 2>&1; then (cd "${WEB_DIR}" && bun.exe run build)
    else echo "bun / bun.exe not found" >&2; return 1; fi
}

build_rust() {
    if [[ "${SKIP_RUST_BUILD}" -eq 1 ]]; then
        resolve_sim_bins
        echo "Using prebuilt sim-la7=${SIM_BIN}, linklan-agent=${AGENT_BIN} (--skip-rust-build)"
        return 0
    fi
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7 --bin linklan-agent
}

run_web_e2e() {
    local script="${REPO_ROOT}/.agents/skills/verify/scripts/verify-web-e2e.mjs"
    [[ -f "${script}" ]] || { echo "Missing ${script}" >&2; return 1; }
    local linux_chrome=""
    if [[ -n "${PLAYWRIGHT_EXECUTABLE_PATH:-}" && -x "${PLAYWRIGHT_EXECUTABLE_PATH}" ]]; then
        linux_chrome="${PLAYWRIGHT_EXECUTABLE_PATH}"
    elif command -v chromium >/dev/null 2>&1; then
        linux_chrome="$(command -v chromium)"
    elif command -v google-chrome >/dev/null 2>&1; then
        linux_chrome="$(command -v google-chrome)"
    else
        linux_chrome="$(find "${HOME}/.cache/ms-playwright" -maxdepth 4 -type f \( -name chrome -o -name chrome-headless-shell \) 2>/dev/null | head -n1 || true)"
    fi
    if [[ -n "${linux_chrome}" ]] && command -v node >/dev/null 2>&1; then
        PLAYWRIGHT_EXECUTABLE_PATH="${linux_chrome}" node "${script}" \
            --url "${BASE_URL}" --control-url "${CTRL_URL}" \
            --data-dir "${DATA_DIR}" --out "${OUT_DIR}/web-e2e" --no-build
    else
        local node_win=""
        if command -v node.exe >/dev/null 2>&1; then node_win="node.exe"
        elif [[ -x "/mnt/c/Program Files/nodejs/node.exe" ]]; then node_win="/mnt/c/Program Files/nodejs/node.exe"
        else echo "Neither Linux Chromium+node nor Windows node.exe found" >&2; return 1; fi
        "${node_win}" "$(wslpath -w "${script}")" \
            --url "${BASE_URL}" --control-url "${CTRL_URL}" \
            --data-dir "$(wslpath -w "${DATA_DIR}")" --out "$(wslpath -w "${OUT_DIR}/web-e2e")" --no-build
    fi
}

OVERALL_RC=0
run_stage "web_build" build_web || OVERALL_RC=1
run_stage "rust_build" build_rust || OVERALL_RC=1
resolve_sim_bins

RUN_E2E_PID=""; RUN_E2E_T0=0; RUN_E2E_LOG="${OUT_DIR}/logs/run_e2e.log"
if [[ "${SKIP_RUN_E2E}" -eq 0 ]]; then
    RUN_E2E_T0="${SECONDS}"
    echo "[verify-all] Running stage: run_e2e (parallel)..."
    SIM_LA7_SKIP_BUILD=1 bash "${SIM_DIR}/run-e2e.sh" >"${RUN_E2E_LOG}" 2>&1 &
    RUN_E2E_PID=$!
fi

COV_PID=""; COV_T0=0; COV_LOG="${OUT_DIR}/logs/coverage.log"
if [[ "${SKIP_COVERAGE}" -eq 0 ]]; then
    mkdir -p "${OUT_DIR}/coverage"
    COV_T0="${SECONDS}"
    echo "[verify-all] Running stage: coverage (parallel with web_e2e + lcd_live)..."
    bash "${SCRIPT_DIR}/verify-coverage.sh" --skip-rust-build --out "${OUT_DIR}/coverage" >"${COV_LOG}" 2>&1 &
    COV_PID=$!
fi

LCD_LIVE_T0="${SECONDS}"; LCD_LIVE_LOG="${OUT_DIR}/logs/lcd_live.log"
echo "[verify-all] Running stage: lcd_live (parallel with web_e2e + coverage)..."
(
    set -euo pipefail
    source "${SCRIPT_DIR}/lib-sim.sh"
    init_sim_paths
    trap cleanup_sim EXIT INT TERM
    resolve_sim_bins
    read -r AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT < <(pick_ports 5)
    BASE_URL="http://127.0.0.1:${AGENT_PORT}"
    CTRL_URL="http://127.0.0.1:${CTRL_PORT}"
    stage_agent_slot_a
    start_sim_serve "${OUT_DIR}/logs/lcd-sim-serve.log" valid
    wait_sim_health
    export_agent_env
    start_agent "${OUT_DIR}/logs/lcd-agent.log"
    wait_api_health
    bash "${LCD_DIR}/scripts/test-live-sim.sh" \
        --url "${BASE_URL}" --control-url "${CTRL_URL}" \
        --data-dir "${DATA_DIR}" --out "${OUT_DIR}/lcd-live"
) >"${LCD_LIVE_LOG}" 2>&1 &
LCD_LIVE_PID=$!

LCD_JVM_PID=""; LCD_JVM_T0=0; LCD_JVM_LOG="${OUT_DIR}/logs/lcd_jvm.log"
if [[ "${SKIP_LCD_JVM}" -eq 0 ]]; then
    LCD_JVM_T0="${SECONDS}"
    echo "[verify-all] Running stage: lcd_jvm (parallel)..."
    bash "${LCD_DIR}/scripts/test-jvm.sh" >"${LCD_JVM_LOG}" 2>&1 &
    LCD_JVM_PID=$!
fi

read -r AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT < <(pick_ports 5)
BASE_URL="http://127.0.0.1:${AGENT_PORT}"
CTRL_URL="http://127.0.0.1:${CTRL_PORT}"

stage_agent_slot_a
echo "[verify-all] Booting sim-la7 serve on ${CTRL_URL}..."
start_sim_serve "${OUT_DIR}/logs/sim-serve.log" valid
run_stage "sim_health" wait_sim_health || OVERALL_RC=1

export_agent_env
echo "[verify-all] Booting linklan-agent on ${BASE_URL}..."
start_agent "${OUT_DIR}/logs/agent.log"
run_stage "api_health" wait_api_health || OVERALL_RC=1

run_stage "web_e2e" run_web_e2e || OVERALL_RC=1

collect_stage "run_e2e" "${RUN_E2E_PID}" "${RUN_E2E_T0}" "${RUN_E2E_LOG}"
collect_stage "lcd_jvm" "${LCD_JVM_PID}" "${LCD_JVM_T0}" "${LCD_JVM_LOG}"
collect_stage "lcd_live" "${LCD_LIVE_PID}" "${LCD_LIVE_T0}" "${LCD_LIVE_LOG}"
collect_stage "coverage" "${COV_PID}" "${COV_T0}" "${COV_LOG}"

QEMU_LOG="${OUT_DIR}/logs/qemu_aarch64.log"
AARCH64_BIN="$(find "${CARGO_TARGET_DIR:-${REPO_ROOT}/target}" "${CI_TARGET_MUSL:-${REPO_ROOT}/target}" "${REPO_ROOT}/target" "${API_DIR}/target" -path '*/aarch64-unknown-linux-musl/*/linklan-agent' -type f 2>/dev/null | head -n1 || true)"
QEMU_BIN="$(command -v qemu-aarch64-static || command -v qemu-aarch64 || true)"
if [[ -n "${QEMU_BIN}" && -n "${AARCH64_BIN}" ]]; then
    run_stage "qemu_aarch64" "${QEMU_BIN}" "${AARCH64_BIN}" --help || OVERALL_RC=1
else
    echo "skipped: qemu-aarch64-static or aarch64-unknown-linux-musl binary not present" >"${QEMU_LOG}"
    record_stage "qemu_aarch64" "skipped" "0" "${QEMU_LOG}" "no aarch64-unknown-linux-musl binary built"
fi

SUMMARY_JSON="${OUT_DIR}/summary.json"
python3 - "${STAGES_FILE}" "${SUMMARY_JSON}" "${OVERALL_RC}" <<'PY'
import json, sys, time
stages_file, summary_path, overall_rc = sys.argv[1], sys.argv[2], int(sys.argv[3])
stages = []
for line in open(stages_file, encoding="utf-8"):
    line = line.rstrip("\n")
    if not line:
        continue
    name, status, dur, log_p, detail = (line.split("\t", 4) + [""])[:5]
    entry = {"name": name, "status": status, "duration_s": round(float(dur), 2), "log": log_p}
    if detail:
        entry["detail"] = detail
    stages.append(entry)
summary = {
    "ok": overall_rc == 0,
    "status": "passed" if overall_rc == 0 else "failed",
    "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "stages": stages,
}
with open(summary_path, "w", encoding="utf-8") as f:
    json.dump(summary, f, indent=2)
print(json.dumps(summary, indent=2))
PY
rm -f "${STAGES_FILE}"
exit "${OVERALL_RC}"
