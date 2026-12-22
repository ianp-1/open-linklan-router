#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
if [ -n "${OPEN_LINKLAN_CACHE_DIR:-}" ] && mkdir -p "${OPEN_LINKLAN_CACHE_DIR}/boot-stub-test-obj" 2>/dev/null && [ -w "${OPEN_LINKLAN_CACHE_DIR}/boot-stub-test-obj" ]; then
  OBJ_DIR="${OPEN_LINKLAN_CACHE_DIR}/boot-stub-test-obj"
else
  OBJ_DIR="$APP_DIR/build/test-obj"
fi
STAMP_FILE="$OBJ_DIR/.build.stamp"

JAVA_HOME="${JAVA_HOME:-$HOME/.local/tools/jdk-21}"
export PATH="$JAVA_HOME/bin:$PATH"

for tool in javac java sha256sum python3; do
  command -v "$tool" >/dev/null 2>&1 || { echo "missing tool: $tool" >&2; exit 1; }
done

python3 "$SCRIPT_DIR/verify-reflection.py" \
  --manifest "$APP_DIR/tests/oem-framework-signatures.json" \
  --src-root "$APP_DIR/src"

mkdir -p "$OBJ_DIR"

ALL_SRCS=(
  "$APP_DIR/src/com/openlinklan/bootstub/SoftApIntentMapper.java"
  "$APP_DIR/src/com/openlinklan/bootstub/ModemApnIntentHelper.java"
  "$APP_DIR/tests/com/openlinklan/bootstub/SoftApIntentMapperTest.java"
  "$APP_DIR/tests/com/openlinklan/bootstub/ModemApnIntentHelperTest.java"
)

CUR_STAMP="$({ javac -version 2>&1; sha256sum "${ALL_SRCS[@]}"; } | sha256sum | awk '{print $1}')"
SAVED_STAMP="$(cat "$STAMP_FILE" 2>/dev/null || true)"

if [ "$CUR_STAMP" != "$SAVED_STAMP" ] \
  || [ ! -f "$OBJ_DIR/com/openlinklan/bootstub/SoftApIntentMapperTest.class" ] \
  || [ ! -f "$OBJ_DIR/com/openlinklan/bootstub/ModemApnIntentHelperTest.class" ]; then
  rm -rf "$OBJ_DIR"/* "$STAMP_FILE"
  javac --release 8 -Xlint:deprecation -Xlint:-options -d "$OBJ_DIR" "${ALL_SRCS[@]}"
  printf '%s\n' "$CUR_STAMP" > "$STAMP_FILE.tmp.$$"
  mv -f "$STAMP_FILE.tmp.$$" "$STAMP_FILE"
fi

java -cp "$OBJ_DIR" com.openlinklan.bootstub.SoftApIntentMapperTest
exec java -cp "$OBJ_DIR" com.openlinklan.bootstub.ModemApnIntentHelperTest
