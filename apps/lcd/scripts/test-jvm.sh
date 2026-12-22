#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LCD_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$LCD_DIR/../.." && pwd)"
BUILD_DIR="$LCD_DIR/build"
LIBS_DIR="$BUILD_DIR/test-libs"
LCD_CACHE_DIR="${LCD_CACHE_DIR:-}"
if [ -z "$LCD_CACHE_DIR" ] && [ -n "${OPEN_LINKLAN_CACHE_DIR:-}" ]; then
  LCD_CACHE_DIR="$OPEN_LINKLAN_CACHE_DIR/lcd"
fi
if [ -n "$LCD_CACHE_DIR" ] && mkdir -p "$LCD_CACHE_DIR/test-obj" 2>/dev/null && [ -w "$LCD_CACHE_DIR/test-obj" ]; then
  OBJ_DIR="$LCD_CACHE_DIR/test-obj"
else
  OBJ_DIR="$BUILD_DIR/test-obj"
fi
STAMP_FILE="$OBJ_DIR/.build.stamp"
GOLDEN_DIR="$LCD_DIR/tests/golden"
SSE_DIR="$REPO_ROOT/contracts/fixtures/sse"

MODE="jvm"
AGENT_URL=""
CONTROL_URL=""
DATA_DIR=""
OUT_DIR=""

if [ "${1:-}" = "--live-sim" ]; then
  MODE="live-sim"
  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --url) AGENT_URL="${2:-}"; shift 2 ;;
      --control-url) CONTROL_URL="${2:-}"; shift 2 ;;
      --data-dir) DATA_DIR="${2:-}"; shift 2 ;;
      --out) OUT_DIR="${2:-}"; shift 2 ;;
      -h|--help)
        echo "usage: $0 --live-sim --url <agent_url> --control-url <sim_ctrl_url> --data-dir <data_dir> --out <out_dir>"
        exit 0
        ;;
      *)
        echo "unknown argument: $1" >&2
        exit 1
        ;;
    esac
  done
  if [ -z "$AGENT_URL" ] || [ -z "$CONTROL_URL" ] || [ -z "$DATA_DIR" ] || [ -z "$OUT_DIR" ]; then
    echo "usage: $0 --live-sim --url <agent_url> --control-url <sim_ctrl_url> --data-dir <data_dir> --out <out_dir>" >&2
    exit 1
  fi
else
  OUT_DIR="$BUILD_DIR/test-out"
fi

JAVA_HOME="${JAVA_HOME:-$HOME/.local/tools/jdk-21}"
export PATH="$JAVA_HOME/bin:$PATH"

for tool in javac java curl sha256sum python3; do
  command -v "$tool" >/dev/null 2>&1 || { echo "missing tool: $tool" >&2; exit 1; }
done

python3 "$REPO_ROOT/apps/api/boot-stub/scripts/verify-reflection.py" \
  --manifest "$REPO_ROOT/apps/api/boot-stub/tests/oem-framework-signatures.json" \
  --src-root "$LCD_DIR/src"

ZXING_CORE="$LIBS_DIR/core-3.5.3.jar"
ZXING_JAVASE="$LIBS_DIR/javase-3.5.3.jar"
ORG_JSON="$LIBS_DIR/json-20250107.jar"
CORE_SHA256="8d8064c1636fdaef7189dd9055c7d59950a8940a12f2293956446ec3c109fd82"
JAVASE_SHA256="d65795b789efac8a2156cb2a4b648d20e58bfe03613165bb5dce6870ecef798e"
JSON_SHA256="85d4c1ab192d3117fd02c7fff1ec0fe63ade45cf56def7fe950ef060cf06e99f"

mkdir -p "$LIBS_DIR" "$OBJ_DIR" "$OUT_DIR"

fetch_and_verify_jar() {
  local url="$1" dest="$2" expected_sha="$3" label="$4"
  local cached="${LCD_CACHE_DIR:+$LCD_CACHE_DIR/$(basename "$dest")}"
  if [ ! -f "$dest" ]; then
    if [ -n "$cached" ] && [ -s "$cached" ]; then
      cp -f "$cached" "$dest.tmp.$$" && mv -f "$dest.tmp.$$" "$dest"
    else
      curl -fsSL "$url" -o "$dest.tmp.$$" && mv -f "$dest.tmp.$$" "$dest"
    fi
  fi
  if [ "${VERIFY_ZXING_SHA:-1}" = "1" ]; then
    local actual
    actual="$(sha256sum "$dest" | awk '{print tolower($1)}')"
    if [ "$actual" != "$expected_sha" ]; then
      echo "$label sha256 mismatch: $actual" >&2
      rm -f "$dest"
      exit 1
    fi
    if [ -n "$cached" ] && [ ! -s "$cached" ] && mkdir -p "$LCD_CACHE_DIR" 2>/dev/null && [ -w "$LCD_CACHE_DIR" ]; then
      cp -f "$dest" "$cached.tmp.$$" && mv -f "$cached.tmp.$$" "$cached"
    fi
  fi
}

fetch_and_verify_jar "https://repo1.maven.org/maven2/com/google/zxing/core/3.5.3/core-3.5.3.jar" "$ZXING_CORE" "$CORE_SHA256" "zxing core"
fetch_and_verify_jar "https://repo1.maven.org/maven2/com/google/zxing/javase/3.5.3/javase-3.5.3.jar" "$ZXING_JAVASE" "$JAVASE_SHA256" "zxing javase"
fetch_and_verify_jar "https://repo1.maven.org/maven2/org/json/json/20250107/json-20250107.jar" "$ORG_JSON" "$JSON_SHA256" "org.json"

ALL_SRCS=(
  "$LCD_DIR/tests/android/util/Log.java"
  "$LCD_DIR/src/com/openlinklan/lcd/PixelSurface.java"
  "$LCD_DIR/src/com/openlinklan/lcd/QrMatrix.java"
  "$LCD_DIR/src/com/openlinklan/lcd/SignalFinderState.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdState.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdControlsSupport.java"
  "$LCD_DIR/src/com/openlinklan/lcd/JsonScan.java"
  "$LCD_DIR/src/com/openlinklan/lcd/SseParser.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdTelemetry.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdCrashReporter.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdClient.java"
  "$LCD_DIR/src/com/openlinklan/lcd/SignalFinderRenderer.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdPrimaryPages.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdRenderer.java"
  "$LCD_DIR/src/com/openlinklan/lcd/LcdDetailPages.java"
  "$LCD_DIR/src/com/openlinklan/lcd/KeyStateMachine.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/JvmSurface.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdTestSupport.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/SimHttpHelper.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdRegressionTests.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdDiagnosticsTests.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdRfSignalFinderTests.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdPowerThermalTests.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdTier3Tests.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdControlsTests.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdJvmTestRunner.java"
  "$LCD_DIR/tests/com/openlinklan/lcd/LcdLiveSimRunner.java"
)

CLASSPATH_JARS="$ZXING_CORE:$ZXING_JAVASE:$ORG_JSON"
CUR_STAMP="$({ javac -version 2>&1; printf '%s\n' "$CORE_SHA256" "$JAVASE_SHA256" "$JSON_SHA256"; sha256sum "${ALL_SRCS[@]}"; } | sha256sum | awk '{print $1}')"
compile_if_needed() {
  local saved_stamp
  saved_stamp="$(cat "$STAMP_FILE" 2>/dev/null || true)"
  if [ "$CUR_STAMP" != "$saved_stamp" ] \
    || [ ! -f "$OBJ_DIR/com/openlinklan/lcd/LcdJvmTestRunner.class" ] \
    || [ ! -f "$OBJ_DIR/com/openlinklan/lcd/LcdLiveSimRunner.class" ]; then
    rm -rf "$OBJ_DIR"/* "$STAMP_FILE"
    javac --release 8 -Xlint:deprecation -Xlint:-options -cp "$CLASSPATH_JARS" -d "$OBJ_DIR" "${ALL_SRCS[@]}"
    printf '%s\n' "$CUR_STAMP" > "$STAMP_FILE.tmp.$$"
    mv -f "$STAMP_FILE.tmp.$$" "$STAMP_FILE"
  fi
}

if command -v flock >/dev/null 2>&1; then
  (
    flock 9
    compile_if_needed
  ) 9>"$OBJ_DIR/.compile.lock"
else
  compile_if_needed
fi

if [ "$MODE" = "live-sim" ]; then
  exec java -Djava.awt.headless=true -cp "$OBJ_DIR:$CLASSPATH_JARS" \
    com.openlinklan.lcd.LcdLiveSimRunner \
    --url "$AGENT_URL" \
    --control-url "$CONTROL_URL" \
    --data-dir "$DATA_DIR" \
    --out "$OUT_DIR"
fi

rm -rf "$OUT_DIR"/*
EXTRA_FLAG=""
if [ "${UPDATE_GOLDEN:-0}" = "1" ]; then
  EXTRA_FLAG="--update-golden"
fi

exec java -Djava.awt.headless=true -cp "$OBJ_DIR:$CLASSPATH_JARS" \
  com.openlinklan.lcd.LcdJvmTestRunner "$SSE_DIR" "$GOLDEN_DIR" "$OUT_DIR" $EXTRA_FLAG
