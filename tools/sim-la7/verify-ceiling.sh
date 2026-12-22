#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
OUT_DIR="${REPO_ROOT}/.audit/verify/ceiling"
TIER="all"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --tier) TIER="$2"; shift 2 ;;
        --out) OUT_DIR="$2"; shift 2 ;;
        *) echo "Usage: $0 [--tier all|sim|netns|aarch64|kernel414|avd|coverage|audit] [--out <dir>]" >&2; exit 2 ;;
    esac
done

mkdir -p "${OUT_DIR}/logs"
STAGES_FILE="$(mktemp /tmp/ceiling-stages.XXXXXX)"
trap 'rm -f "${STAGES_FILE}"' EXIT
OVERALL_RC=0

run_tier() {
    local name="$1"
    shift
    local log="${OUT_DIR}/logs/${name}.log"
    local t0 t1 dur rc
    t0="$(date +%s)"
    echo "[ceiling] Running tier: ${name}..."
    set +e
    "$@" >"${log}" 2>&1
    rc=$?
    set -e
    t1="$(date +%s)"
    dur="$((t1 - t0))"
    if [[ "${rc}" -eq 0 ]]; then
        echo "[ceiling] PASS: ${name} (${dur}s)"
        printf '%s\tpassed\t%s\t%s\n' "${name}" "${dur}" "${log}" >>"${STAGES_FILE}"
    else
        echo "[ceiling] FAIL: ${name} (${dur}s) — see ${log}" >&2
        tail -n 25 "${log}" >&2 || true
        printf '%s\tfailed\t%s\t%s\n' "${name}" "${dur}" "${log}" >>"${STAGES_FILE}"
        OVERALL_RC=1
    fi
}

should_run() {
    local t="$1"
    [[ "${TIER}" == "all" || "${TIER}" == "${t}" ]]
}

if should_run "sim"; then
    run_tier "sim" bash "${SCRIPT_DIR}/verify-all.sh" --out "${OUT_DIR}/full-sim"
fi
if should_run "netns"; then
    run_tier "netns" bash "${SCRIPT_DIR}/verify-netns.sh" --out "${OUT_DIR}"
fi
if should_run "aarch64"; then
    run_tier "aarch64" bash "${SCRIPT_DIR}/verify-aarch64.sh" --out "${OUT_DIR}"
fi
if should_run "kernel414"; then
    run_tier "kernel414" bash "${SCRIPT_DIR}/verify-kernel-414.sh" --out "${OUT_DIR}"
fi
if should_run "avd"; then
    run_tier "avd" bash "${SCRIPT_DIR}/verify-avd.sh" --out "${OUT_DIR}"
fi
if should_run "coverage"; then
    run_tier "coverage" bash "${SCRIPT_DIR}/verify-coverage.sh" --out "${OUT_DIR}"
fi
if should_run "audit"; then
    run_tier "audit" bash -c "cd '${REPO_ROOT}' && python3 .ci/repo-guard.py && node contracts/scripts/validate-contracts.mjs && node scripts/audit-dead-code.mjs --ci --json-out '${OUT_DIR}/audit-report.json'"
fi

python3 "${SCRIPT_DIR}/build-feature-matrix.py" --repo-root "${REPO_ROOT}" --out-dir "${OUT_DIR}" || true

python3 - "${STAGES_FILE}" "${OUT_DIR}" "${OVERALL_RC}" <<'PY'
import json, os, sys, time
stages_file, out_dir, overall_rc = sys.argv[1], sys.argv[2], int(sys.argv[3])
stages = []
with open(stages_file, "r", encoding="utf-8") as f:
    for line in f:
        line = line.strip()
        if not line:
            continue
        name, status, dur, log = line.split("\t", 3)
        entry = {"tier": name, "status": status, "duration_s": int(dur), "log": log}
        rp = os.path.join(out_dir, f"{name}-report.json")
        if os.path.isfile(rp):
            try:
                entry["report"] = json.load(open(rp, "r", encoding="utf-8"))
            except Exception as e:
                entry["report_error"] = str(e)
        stages.append(entry)

summary = {
    "ok": overall_rc == 0,
    "status": "passed" if overall_rc == 0 else "failed",
    "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "tiers": stages,
}
out_path = os.path.join(out_dir, "summary.json")
with open(out_path, "w", encoding="utf-8") as f:
    json.dump(summary, f, indent=2)

print("\n=== Open-Linklan Maximum-Fidelity Ceiling Summary ===")
for s in stages:
    print(f"  {s['tier']:<10} {s['status'].upper():<8} {s['duration_s']:>4}s")
print(f"Summary JSON: {out_path}")
PY
exit "${OVERALL_RC}"
