#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 <app_dir> <apk_name> <max_apk_bytes>" >&2
  exit 1
fi

APP_DIR="$(cd "$1" && pwd)"
APK_NAME="$2"
MAX_APK_BYTES="$3"

BUILD_DIR="$APP_DIR/build"
KEYS_DIR="$BUILD_DIR/keys"
OBJ_DIR="$BUILD_DIR/obj"
RES_DIR="$BUILD_DIR/res_compiled"
DEX_DIR="$BUILD_DIR/dex"

# Standard AOSP platform test key (Apache-2.0, android platform/build target/product/security).
# Verified by SHA-256 fingerprint before signing boot-stub/LCD APKs.
EXPECTED_SHA256="c8a2e9bccf597c2fb6dc66bee293fc13f2fc47ec77bc6b2b0d52c11f51192ab8"

JAVA_HOME="${JAVA_HOME:-$HOME/.local/tools/jdk-21}"
ANDROID_HOME="${ANDROID_HOME:-$HOME/.local/android-sdk}"
BUILD_TOOLS="${BUILD_TOOLS:-$ANDROID_HOME/build-tools/30.0.3}"
ANDROID_JAR="${ANDROID_JAR:-$ANDROID_HOME/platforms/android-30/android.jar}"

export PATH="$JAVA_HOME/bin:$BUILD_TOOLS:$PATH"

for tool in javac aapt2 d8 zipalign apksigner curl openssl zip; do
  command -v "$tool" >/dev/null 2>&1 || { echo "missing tool: $tool" >&2; exit 1; }
done
[ -f "$ANDROID_JAR" ] || { echo "missing android.jar at $ANDROID_JAR" >&2; exit 1; }

mkdir -p "$KEYS_DIR" "$OBJ_DIR" "$RES_DIR" "$DEX_DIR"

CERT="$KEYS_DIR/platform.x509.pem"
KEY="$KEYS_DIR/platform.pk8"

KEYS_CACHE_DIR="${AOSP_KEYS_CACHE_DIR:-}"
if [ -z "$KEYS_CACHE_DIR" ] && [ -n "${OPEN_LINKLAN_CACHE_DIR:-}" ]; then
  KEYS_CACHE_DIR="$OPEN_LINKLAN_CACHE_DIR/aosp-keys"
fi

if [ ! -f "$CERT" ] || [ ! -f "$KEY" ]; then
  if [ -n "$KEYS_CACHE_DIR" ] && [ -s "$KEYS_CACHE_DIR/platform.x509.pem" ] && [ -s "$KEYS_CACHE_DIR/platform.pk8" ]; then
    cp -f "$KEYS_CACHE_DIR/platform.x509.pem" "$CERT"
    cp -f "$KEYS_CACHE_DIR/platform.pk8" "$KEY"
  else
    BASE_RAW="https://raw.githubusercontent.com/aosp-mirror/platform_build/master/target/product/security"
    curl -fsSL "$BASE_RAW/platform.x509.pem" -o "$CERT.tmp.$$"
    curl -fsSL "$BASE_RAW/platform.pk8" -o "$KEY.tmp.$$"
    mv -f "$CERT.tmp.$$" "$CERT"
    mv -f "$KEY.tmp.$$" "$KEY"
  fi
fi

CERT_SHA256="$(openssl x509 -in "$CERT" -outform DER | sha256sum | awk '{print tolower($1)}')"
if [ "$CERT_SHA256" != "$EXPECTED_SHA256" ]; then
  echo "platform.x509.pem SHA-256 mismatch: got $CERT_SHA256, expected $EXPECTED_SHA256" >&2
  rm -f "$CERT" "$KEY"
  exit 1
fi

if [ -n "$KEYS_CACHE_DIR" ] && { [ ! -s "$KEYS_CACHE_DIR/platform.x509.pem" ] || [ ! -s "$KEYS_CACHE_DIR/platform.pk8" ]; }; then
  if mkdir -p "$KEYS_CACHE_DIR" 2>/dev/null && [ -w "$KEYS_CACHE_DIR" ]; then
    cp -f "$CERT" "$KEYS_CACHE_DIR/platform.x509.pem.tmp.$$" && mv -f "$KEYS_CACHE_DIR/platform.x509.pem.tmp.$$" "$KEYS_CACHE_DIR/platform.x509.pem"
    cp -f "$KEY" "$KEYS_CACHE_DIR/platform.pk8.tmp.$$" && mv -f "$KEYS_CACHE_DIR/platform.pk8.tmp.$$" "$KEYS_CACHE_DIR/platform.pk8"
  fi
fi

rm -rf "$OBJ_DIR"/* "$RES_DIR"/* "$DEX_DIR"/*

aapt2 compile --dir "$APP_DIR/res" -o "$RES_DIR/resources.zip"
aapt2 link \
  -I "$ANDROID_JAR" \
  --manifest "$APP_DIR/AndroidManifest.xml" \
  --min-sdk-version 30 \
  --target-sdk-version 30 \
  -o "$BUILD_DIR/${APK_NAME}.unsigned.apk" \
  "$RES_DIR/resources.zip"

find "$APP_DIR/src" -name '*.java' | sort > "$BUILD_DIR/sources.list"
javac --release 8 -Xlint:deprecation -Xlint:-options -cp "$ANDROID_JAR" -d "$OBJ_DIR" @"$BUILD_DIR/sources.list"

mapfile -t CLASS_FILES < <(find "$OBJ_DIR" -name '*.class' | sort)
d8 --release --min-api 30 --lib "$ANDROID_JAR" --output "$DEX_DIR" "${CLASS_FILES[@]}"

(
  cd "$DEX_DIR"
  cp "$BUILD_DIR/${APK_NAME}.unsigned.apk" "$BUILD_DIR/${APK_NAME}.dex.apk"
  zip -q -u "$BUILD_DIR/${APK_NAME}.dex.apk" classes.dex
)

zipalign -f -p 4 "$BUILD_DIR/${APK_NAME}.dex.apk" "$BUILD_DIR/${APK_NAME}.aligned.apk"
apksigner sign \
  --key "$KEY" \
  --cert "$CERT" \
  --v2-signing-enabled true \
  --v3-signing-enabled true \
  --out "$BUILD_DIR/${APK_NAME}.apk" \
  "$BUILD_DIR/${APK_NAME}.aligned.apk"

VERIFY_OUT="$(apksigner verify --print-certs "$BUILD_DIR/${APK_NAME}.apk")"
echo "$VERIFY_OUT"
echo "$VERIFY_OUT" | grep -qi "$EXPECTED_SHA256" || {
  echo "apksigner cert fingerprint verification failed" >&2
  exit 1
}

APK_SIZE="$(stat -c%s "$BUILD_DIR/${APK_NAME}.apk")"
echo "${APK_NAME}.apk size: ${APK_SIZE} bytes"
if [ "$APK_SIZE" -gt "$MAX_APK_BYTES" ]; then
  echo "${APK_NAME}.apk exceeds ${MAX_APK_BYTES} bytes ($APK_SIZE)" >&2
  exit 1
fi
