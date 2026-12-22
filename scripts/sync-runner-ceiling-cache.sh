#!/usr/bin/env bash
set -euo pipefail

# Sync local ceiling caches (Linux 4.14.186 kernel/rootfs, Android API 30 AVD,
# optional Android SDK emulator/system-image, and optional private OEM bundle)
# to a remote open-linklan runner cache directory.
#
# Defaults to --dry-run so nothing is modified on the remote host until --apply is passed.

SRC_DIR="${OPEN_LINKLAN_CACHE_DIR:-${XDG_CACHE_HOME:-${HOME}/.cache}/open-linklan}"
DEST="${RUNNER_CACHE_DEST:-}"
ANDROID_SDK_SRC="${ANDROID_HOME:-${HOME}/.local/android-sdk}"
APPLY=0
INCLUDE_KERNEL_BUILD=0
INCLUDE_ANDROID_SDK=0
INCLUDE_OEM_PRIVATE=0
INCLUDE_OEM_IMAGES=0

usage() {
  cat <<'USAGE'
Usage: scripts/sync-runner-ceiling-cache.sh [options]

Options:
  --src <dir>              Local open-linklan cache root (default: $OPEN_LINKLAN_CACHE_DIR or ~/.cache/open-linklan)
  --dest <user@host:path>  Remote runner cache dir (required, or set $RUNNER_CACHE_DEST)
  --android-sdk-src <dir>  Local Android SDK root (default: $ANDROID_HOME or ~/.local/android-sdk)
  --include-kernel-build   Also sync kernel-414 source/build trees and tarballs
  --include-android-sdk    Also sync emulator, platform-tools, and android-30 aosp_atd system image
  --include-oem-private    Also sync private OEM cache (bionic/kernel/init-rc/re/framework) with 0700 perms
  --include-oem-images     Include oem-private/images/*.img (~1.8 GB; requires --include-oem-private)
  --dry-run                Preview rsync operations without writing (default)
  --apply                  Execute rsync transfers to --dest
  -h, --help               Show this help

Safety:
  - Never passes --delete so existing remote runner caches (cargo, target-*, runner-config*) are preserved.
  - Private OEM cache is opt-in and restricted to owner-only permissions on the destination.
USAGE
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --src) SRC_DIR="${2:?missing value for --src}"; shift 2 ;;
    --dest) DEST="${2:?missing value for --dest}"; shift 2 ;;
    --android-sdk-src) ANDROID_SDK_SRC="${2:?missing value for --android-sdk-src}"; shift 2 ;;
    --include-kernel-build) INCLUDE_KERNEL_BUILD=1; shift ;;
    --include-android-sdk) INCLUDE_ANDROID_SDK=1; shift ;;
    --include-oem-private) INCLUDE_OEM_PRIVATE=1; shift ;;
    --include-oem-images) INCLUDE_OEM_IMAGES=1; shift ;;
    --dry-run) APPLY=0; shift ;;
    --apply) APPLY=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "ERROR: unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ -z "${DEST}" ]]; then
  echo "ERROR: destination is required (pass --dest <user@host:path> or set RUNNER_CACHE_DEST)" >&2
  usage >&2
  exit 2
fi

if [[ "${INCLUDE_OEM_IMAGES}" -eq 1 && "${INCLUDE_OEM_PRIVATE}" -eq 0 ]]; then
  echo "ERROR: --include-oem-images requires --include-oem-private" >&2
  exit 2
fi

if ! command -v rsync >/dev/null 2>&1; then
  echo "ERROR: rsync is required" >&2
  exit 1
fi

RSYNC_BASE=(rsync -aH --numeric-ids --info=stats2)
if [[ "${APPLY}" -eq 0 ]]; then
  RSYNC_BASE+=(--dry-run --itemize-changes)
  echo "[sync-ceiling] MODE: DRY-RUN (pass --apply to write to ${DEST})"
else
  echo "[sync-ceiling] MODE: APPLY (writing to ${DEST})"
fi
echo "[sync-ceiling] SRC:  ${SRC_DIR}"
echo "[sync-ceiling] DEST: ${DEST}"

DEST_CLEAN="${DEST%/}"
SYNCED=0
MISSING=0

sync_dir() {
  local label="$1" local_path="$2" remote_path="$3"
  shift 3
  if [[ ! -e "${local_path}" ]]; then
    echo "[sync-ceiling] SKIP ${label}: not found at ${local_path}"
    MISSING=$((MISSING + 1))
    return 0
  fi
  local size_str
  size_str="$(du -sh "${local_path}" 2>/dev/null | awk '{print $1}' || echo '?')"
  echo "[sync-ceiling] SYNC ${label} (${size_str}): ${local_path}/ -> ${remote_path}/"
  "${RSYNC_BASE[@]}" "$@" "${local_path}/" "${remote_path}/"
  SYNCED=$((SYNCED + 1))
}

# 1. Tier 3: Real Linux 4.14.186 ARM64 kernel + Alpine rootfs
K414_EXCLUDES=()
if [[ "${INCLUDE_KERNEL_BUILD}" -eq 0 ]]; then
  K414_EXCLUDES+=(
    --exclude='linux-4.14.186/'
    --exclude='build-4.14.186/'
    --exclude='linux-4.14.186.tar.xz'
    --exclude='alpine-minirootfs-aarch64.tar.gz'
  )
fi
sync_dir "kernel-414" "${SRC_DIR}/kernel-414" "${DEST_CLEAN}/kernel-414" "${K414_EXCLUDES[@]}"

# 2. Tier 4: Headless Android API 30 AVD
sync_dir "avd" "${SRC_DIR}/avd" "${DEST_CLEAN}/avd"

# 3. Optional Android SDK components missing from base Dockerfile (emulator, platform-tools, system-image)
if [[ "${INCLUDE_ANDROID_SDK}" -eq 1 ]]; then
  for sub in emulator platform-tools "system-images/android-30/aosp_atd/x86_64"; do
    sync_dir "android-sdk/${sub}" "${ANDROID_SDK_SRC}/${sub}" "${DEST_CLEAN}/android-sdk/${sub}"
  done
fi

# 4. Optional private OEM bundle (never committed to git; restricted permissions)
if [[ "${INCLUDE_OEM_PRIVATE}" -eq 1 ]]; then
  OEM_EXCLUDES=()
  if [[ "${INCLUDE_OEM_IMAGES}" -eq 0 ]]; then
    OEM_EXCLUDES+=(--exclude='images/')
  fi
  echo "[sync-ceiling] NOTE: oem-private contains proprietary OEM files; enforcing owner-only perms (0700/0600)."
  sync_dir "oem-private" "${SRC_DIR}/oem-private" "${DEST_CLEAN}/oem-private" \
    --chmod=Du=rwx,Dg=,Do=,Fu=rwX,Fg=,Fo= "${OEM_EXCLUDES[@]}"
fi

echo "[sync-ceiling] Done: synced=${SYNCED} skipped=${MISSING} mode=$([[ "${APPLY}" -eq 1 ]] && echo apply || echo dry-run)"
if [[ "${APPLY}" -eq 0 ]]; then
  echo "[sync-ceiling] Re-run with --apply once reviewed."
else
  cat <<POST
[sync-ceiling] Operator post-sync checklist on remote host:
  - Keep ${DEST_CLEAN}/kernel-414/alpine-rootfs root-owned (numeric IDs preserved).
  - Ensure ${DEST_CLEAN}/avd is writable by runner UID (e.g. chown -R 1001:1001 ...).
  - If --include-oem-private was used, verify chmod 700 ${DEST_CLEAN}/oem-private and readable only by runner UID.
  - If --include-android-sdk was used, set ANDROID_HOME_OVERRIDE=/cache/android-sdk (and ensure build-tools/platforms are symlinked or copied into /cache/android-sdk).
POST
fi
