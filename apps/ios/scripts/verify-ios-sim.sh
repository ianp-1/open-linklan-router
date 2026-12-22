#!/usr/bin/env bash
set -euo pipefail

# Verify OpenLinklan iOS Simulator build, unit/contract tests,
# and -demo / -sim-url UI launches (macOS host).
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
IOS_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$IOS_DIR/../.." && pwd)"

UDID="${IOS_SIM_UDID:-auto}"
SIM_URL="${LINKLAN_SIM_URL:-}"
OUT_DIR=""
DERIVED_DATA="${OPENLINKLAN_IOS_DERIVED_DATA:-$HOME/Library/Caches/open-linklan/ios-sim-derived-data}"
BUNDLE_ID="com.openlinklan.ios"
SKIP_TESTS=0
SKIP_DEMO=0
SETTLE_SECONDS="${IOS_SIM_SETTLE_SECONDS:-6}"

usage() {
  cat <<'EOF'
Usage: verify-ios-sim.sh [options]
  --udid <UDID|auto>      Target Simulator UDID (default: auto)
  --sim-url <url>         Optional live sim-la7/apps/api URL for -sim-url Debug launch
  --out <dir>             Output directory for xcresult & PNGs (default: .audit/verify/ios-<ts>)
  --derived-data <dir>    DerivedData cache path
  --skip-tests            Skip xcodebuild test (build & launch only)
  --skip-demo             Skip -demo launch & screenshots
  -h, --help              Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --udid) UDID="${2:-}"; shift 2 ;;
    --sim-url) SIM_URL="${2:-}"; shift 2 ;;
    --out) OUT_DIR="${2:-}"; shift 2 ;;
    --derived-data) DERIVED_DATA="${2:-}"; shift 2 ;;
    --skip-tests) SKIP_TESTS=1; shift ;;
    --skip-demo) SKIP_DEMO=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: verify-ios-sim.sh requires macOS with Xcode & CoreSimulator." >&2
  exit 1
fi

command -v xcodebuild >/dev/null 2>&1 || { echo "ERROR: xcodebuild not found." >&2; exit 1; }
command -v xcrun >/dev/null 2>&1 || { echo "ERROR: xcrun not found." >&2; exit 1; }

if [[ -z "$OUT_DIR" ]]; then
  OUT_DIR="$REPO_ROOT/.audit/verify/ios-$(date +%Y%m%d-%H%M%S)"
fi
mkdir -p "$OUT_DIR" "$DERIVED_DATA"

echo "[1/5] Checking Xcode project generation..."
python3 "$IOS_DIR/scripts/gen_xcodeproj.py" --check

if [[ "$UDID" == "auto" ]]; then
  UDID="$(xcrun simctl list devices booted | sed -n 's/.*(\([0-9A-F-]\{36\}\)).*/\1/p' | head -n 1 || true)"
  if [[ -z "$UDID" ]]; then
    UDID="$(xcrun simctl list devices available | grep 'iPhone 18 Pro' | sed -n 's/.*(\([0-9A-F-]\{36\}\)).*/\1/p' | head -n 1 || true)"
  fi
  [[ -n "$UDID" ]] || { echo "ERROR: No available Simulator UDID found." >&2; exit 1; }
fi

echo "[2/5] Ensuring Simulator $UDID is booted..."
xcrun simctl boot "$UDID" 2>/dev/null || true
xcrun simctl bootstatus "$UDID" -b

if [[ "$SKIP_TESTS" -eq 0 ]]; then
  echo "[3/5] Running xcodebuild test on $UDID..."
  rm -rf "$OUT_DIR/OpenLinklanTests.xcresult"
  xcodebuild test \
    -project "$IOS_DIR/OpenLinklan.xcodeproj" \
    -scheme OpenLinklan \
    -destination "platform=iOS Simulator,id=$UDID" \
    -derivedDataPath "$DERIVED_DATA" \
    -resultBundlePath "$OUT_DIR/OpenLinklanTests.xcresult" \
    -parallel-testing-enabled NO \
    CODE_SIGNING_ALLOWED=NO
else
  echo "[3/5] Building OpenLinklan.app for Simulator (--skip-tests)..."
  xcodebuild build \
    -project "$IOS_DIR/OpenLinklan.xcodeproj" \
    -scheme OpenLinklan \
    -sdk iphonesimulator \
    -configuration Debug \
    -destination "platform=iOS Simulator,id=$UDID" \
    -derivedDataPath "$DERIVED_DATA" \
    -parallel-testing-enabled NO \
    CODE_SIGNING_ALLOWED=NO
fi

APP_PATH="$DERIVED_DATA/Build/Products/Debug-iphonesimulator/OpenLinklan.app"
[[ -d "$APP_PATH" ]] || { echo "ERROR: Built app not found at $APP_PATH" >&2; exit 1; }

echo "[4/5] Installing $APP_PATH onto $UDID..."
xcrun simctl install "$UDID" "$APP_PATH"

capture_mode() {
  local mode="$1"
  shift
  xcrun simctl terminate "$UDID" "$BUNDLE_ID" 2>/dev/null || true
  xcrun simctl ui "$UDID" appearance light >/dev/null 2>&1 || true
  xcrun simctl launch "$UDID" "$BUNDLE_ID" "$@"
  sleep "$SETTLE_SECONDS"
  xcrun simctl io "$UDID" screenshot "$OUT_DIR/${mode}-light.png"
  xcrun simctl ui "$UDID" appearance dark >/dev/null 2>&1 || true
  sleep 1
  xcrun simctl io "$UDID" screenshot "$OUT_DIR/${mode}-dark.png"
  xcrun simctl terminate "$UDID" "$BUNDLE_ID" 2>/dev/null || true
}

echo "[5/5] Launching Simulator verification modes..."
if [[ "$SKIP_DEMO" -eq 0 ]]; then
  capture_mode "demo" -demo
fi

if [[ -n "$SIM_URL" ]]; then
  SIMCTL_CHILD_LINKLAN_SIM_URL="$SIM_URL" capture_mode "sim-url" -sim-url "$SIM_URL"
fi

python3 - "$OUT_DIR" "$UDID" "$BUNDLE_ID" "$SIM_URL" "$SKIP_TESTS" "$SKIP_DEMO" <<'PY'
import json, pathlib, sys
out_dir = pathlib.Path(sys.argv[1])
summary = {
    "udid": sys.argv[2],
    "bundle_id": sys.argv[3],
    "sim_url": sys.argv[4] or None,
    "tests_ran": sys.argv[5] == "0",
    "demo_ran": sys.argv[6] == "0",
    "screenshots": sorted(p.name for p in out_dir.glob("*.png")),
}
(out_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
print(f"Wrote {out_dir / 'summary.json'}")
PY
