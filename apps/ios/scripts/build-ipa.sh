#!/usr/bin/env bash
set -euo pipefail

# Build and package an unsigned multi-target iOS device IPA for OpenLinklan
# (com.openlinklan.ios), including embedded PlugIns/*.appex (OpenLinklanWidgets).
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
IOS_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$IOS_DIR/../.." && pwd)"

OUTPUT_DIR="${1:-$REPO_ROOT/build/ipa-artifacts}"
RUN_NUMBER="${IPA_RUN_NUMBER:-1}"
COMMIT_SHA="${IPA_COMMIT_SHA:-$(git -C "$REPO_ROOT" rev-parse HEAD)}"
DERIVED_DATA="${OPENLINKLAN_IOS_DERIVED_DATA:-$HOME/Library/Caches/open-linklan/ios-ipa-derived-data}"
SOURCE_CACHE="${OPENLINKLAN_IOS_SOURCE_CACHE:-$HOME/Library/Caches/open-linklan/ios-ipa-source}"

mkdir -p "$DERIVED_DATA" "$SOURCE_CACHE" "$OUTPUT_DIR"
OUTPUT_DIR="$(cd "$OUTPUT_DIR" && pwd)"
python3 "$IOS_DIR/scripts/gen_xcodeproj.py" --check

if [ "$SOURCE_CACHE" != "$IOS_DIR" ]; then
  rsync -a --no-times --checksum --delete \
    --exclude 'build' --exclude '.swiftpm' \
    "$IOS_DIR/" "$SOURCE_CACHE/"
  if [ -d "$REPO_ROOT/contracts/fixtures" ]; then
    mkdir -p "$SOURCE_CACHE/../../contracts"
    rsync -a --no-times --checksum --delete \
      "$REPO_ROOT/contracts/fixtures/" "$SOURCE_CACHE/../../contracts/fixtures/"
  fi
fi

build_dir="$(mktemp -d "${TMPDIR:-/tmp}/openlinklan-ipa.XXXXXX")"
trap 'rm -rf "$build_dir"' EXIT

(cd "$SOURCE_CACHE" && xcodebuild build \
  -project OpenLinklan.xcodeproj \
  -scheme OpenLinklan \
  -sdk iphoneos \
  -destination 'generic/platform=iOS' \
  -configuration Release \
  -derivedDataPath "$DERIVED_DATA" \
  -showBuildTimingSummary \
  SWIFT_COMPILATION_MODE=incremental \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="")

mkdir -p "$build_dir/package/Payload"
ditto "$DERIVED_DATA/Build/Products/Release-iphoneos/OpenLinklan.app" \
  "$build_dir/package/Payload/OpenLinklan.app"

widget_plist="$build_dir/package/Payload/OpenLinklan.app/PlugIns/OpenLinklanWidgets.appex/Info.plist"
if [ ! -f "$widget_plist" ]; then
  echo "ERROR: Missing embedded OpenLinklanWidgets.appex at $widget_plist" >&2
  exit 1
fi

shopt -s nullglob
plist_paths=("$build_dir/package/Payload/OpenLinklan.app/Info.plist")
for ext_plist in "$build_dir/package/Payload/OpenLinklan.app/PlugIns/"*.appex/Info.plist; do
  plist_paths+=("$ext_plist")
done
shopt -u nullglob

# Embed the full-bleed 1024x1024 8-bit RGB vector raster for AltStore catalog extraction
# while iOS renders the compiled native vector AppIcon.icon from Assets.car.
cp "$IOS_DIR/scripts/icon.png" "$build_dir/package/Payload/OpenLinklan.app/AppIcon1024.png"

python3 "$IOS_DIR/scripts/version-ipa.py" \
  "${plist_paths[@]}" \
  --run-number "$RUN_NUMBER" \
  --commit "$COMMIT_SHA" \
  --icon-file AppIcon1024.png

find "$build_dir/package/Payload" -name "_CodeSignature" -type d -prune -exec rm -rf {} +

ipa="$OUTPUT_DIR/OpenLinklan-unsigned.ipa"
rm -f "$ipa" "$ipa.sha256"
(cd "$build_dir/package" && zip -qry "$ipa" Payload)
(cd "$OUTPUT_DIR" && shasum -a 256 OpenLinklan-unsigned.ipa > OpenLinklan-unsigned.ipa.sha256)

echo "Built unsigned IPA: $ipa"
