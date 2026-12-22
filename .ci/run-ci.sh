#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

if [[ -z "${OPEN_LINKLAN_CACHE_DIR:-}" && ( ! -d /cache || ! -w /cache ) ]]; then
  CACHE_ROOT="${TMPDIR:-/tmp}/open-linklan-cache"
else
  CACHE_ROOT="${OPEN_LINKLAN_CACHE_DIR:-/cache}"
fi
export CARGO_HOME="${CARGO_HOME:-${CACHE_ROOT}/cargo}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export SCCACHE_DIR="${SCCACHE_DIR:-${CACHE_ROOT}/sccache}"
export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-10G}"
export BUN_INSTALL_CACHE_DIR="${BUN_INSTALL_CACHE_DIR:-${CACHE_ROOT}/bun}"
export AOSP_KEYS_CACHE_DIR="${AOSP_KEYS_CACHE_DIR:-${CACHE_ROOT}/aosp-keys}"
export LCD_CACHE_DIR="${LCD_CACHE_DIR:-${CACHE_ROOT}/lcd}"
export ZIG_GLOBAL_CACHE_DIR="${ZIG_GLOBAL_CACHE_DIR:-${CACHE_ROOT}/zig}"
export OPEN_LINKLAN_CACHE_DIR="${CACHE_ROOT}"
export JAVA_HOME="${JAVA_HOME:-/opt/jdk-21}"
export ANDROID_HOME="${ANDROID_HOME:-/opt/android-sdk}"
TLA_JAR="${TLA_JAR:-/opt/tla/tla2tools-v1.7.4.jar}"
is_truthy() { case "${1:-}" in 1|true|TRUE|yes|YES|on|ON) return 0 ;; *) return 1 ;; esac; }

FORCE_ALL="${CI_FORCE_ALL:-false}"
NO_CACHE="${CI_NO_CACHE:-false}"
REQUIRE_CEILING="${CI_REQUIRE_CEILING:-false}"
REQUIRE_BIONIC="${CI_REQUIRE_BIONIC:-false}"
SOAK_DURATION_SECS="${SOAK_DURATION_SECS:-0}"
case "$SOAK_DURATION_SECS" in ''|*[!0-9]*) echo "ERROR: SOAK_DURATION_SECS must be a non-negative integer (got '${SOAK_DURATION_SECS}')" >&2; exit 2 ;; esac
EVENT_NAME="${GITHUB_EVENT_NAME:-pull_request}"
BASE_SHA="${CI_BASE_SHA:-}"
PR_TITLE="${CI_PR_TITLE:-}"

REQUESTED_SCOPES=()
while (( $# > 0 )); do
  case "$1" in
    --scope) [[ $# -ge 2 ]] || { echo "ERROR: --scope requires a value" >&2; exit 2; }; IFS=',' read -r -a _p <<< "$2"; REQUESTED_SCOPES+=("${_p[@]}"); shift 2 ;;
    --scope=*) IFS=',' read -r -a _p <<< "${1#--scope=}"; REQUESTED_SCOPES+=("${_p[@]}"); shift ;;
    --force-all) FORCE_ALL="true"; shift ;;
    --no-cache) NO_CACHE="true"; shift ;;
    -h|--help) echo "Usage: .ci/run-ci.sh [--scope <name>[,<name>...]] [--force-all] [--no-cache]"; echo "Scopes: guard, ios, web, rust, cli, musl, boot_stub, lcd, formal, sim_full, ceiling, all"; exit 0 ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 2 ;;
  esac
done

IS_MAIN="false"
[[ "$EVENT_NAME" == "push" && "${GITHUB_REF:-}" == "refs/heads/main" ]] && IS_MAIN="true"
MUSL_PROFILE="${CI_MUSL_PROFILE:-release-ci}"
[[ "$IS_MAIN" == "true" ]] && MUSL_PROFILE="${CI_MUSL_PROFILE:-release}"

mkdir -p "${CACHE_ROOT}"/{cargo,target-host,target-clippy,target-musl,target-x86_64-musl,sccache,zig,bun,aosp-keys,lcd,web-dist,web-node-modules,tree-stamps} 2>/dev/null || true
RUN_TMP="$(mktemp -d "${TMPDIR:-/tmp}/open-linklan-ci.XXXXXX")"
trap 'rm -rf "$RUN_TMP"' EXIT

now_ms() {
  if [[ -r /proc/uptime ]]; then
    local up; read -r up _ < /proc/uptime; up="${up/./}"; printf '%s\n' "$(( 10#$up * 10 ))"
  else
    local ms; ms="$(date +%s%3N 2>/dev/null || true)"
    [[ "$ms" =~ ^[0-9]+$ ]] && printf '%s\n' "$ms" || python3 -c 'import time; print(int(time.monotonic()*1000))'
  fi
}
RUN_START_MS="$(now_ms)"

tree_hash() { { git ls-tree -r HEAD -- "$@" 2>/dev/null || true; } | sha256sum | awk '{print substr($1,1,20)}'; }
tree_hash_no_bootstub() { { git ls-tree -r HEAD -- "$@" 2>/dev/null || true; } | { grep -v $'\tapps/api/boot-stub/' || true; } | sha256sum | awk '{print substr($1,1,20)}'; }
stamp_hit() { [[ "$NO_CACHE" != "true" && -n "$2" && -f "${CACHE_ROOT}/tree-stamps/$1-$2" ]]; }
save_stamp() {
  mkdir -p "${CACHE_ROOT}/tree-stamps"
  local tmp_f="${CACHE_ROOT}/tree-stamps/.tmp.$1.$2.$$"
  date -u +%Y-%m-%dT%H:%M:%SZ > "$tmp_f" && mv -f "$tmp_f" "${CACHE_ROOT}/tree-stamps/$1-$2"
}
record_result() { printf '%s|%s|%s\n' "$2" "$3" "${4:-}" > "${RUN_TMP}/result.$1"; }

pick_work_tmp() {
  local avail_kb cand
  if [[ -d /dev/shm && -w /dev/shm ]]; then
    avail_kb="$(df -Pk /dev/shm 2>/dev/null | awk 'NR==2{print $4+0}')"
    if (( avail_kb >= 524288 )); then
      cand="$(mktemp -d /dev/shm/open-linklan-work.XXXXXX)"
      printf '#!/bin/sh\nexit 0\n' > "${cand}/.exec-probe" && chmod +x "${cand}/.exec-probe"
      if "${cand}/.exec-probe" 2>/dev/null; then rm -f "${cand}/.exec-probe"; printf '%s\n' "$cand"; return 0; fi
      rm -rf "$cand"
    fi
  fi
  if [[ -d /tmp && -w /tmp ]] && (( $(df -Pk /tmp 2>/dev/null | awk 'NR==2{print $4+0}') >= 524288 )); then
    mktemp -d /tmp/open-linklan-work.XXXXXX; return 0
  fi
  mkdir -p "${CACHE_ROOT}/tmp"; mktemp -d "${CACHE_ROOT}/tmp/open-linklan-work.XXXXXX"
}

run_scope() {
  local scope="$1" fn="$2" sha="${3:-}" t0 t1 rc=0
  t0="$(now_ms)"
  set +e
  ( set -euo pipefail; "$fn" ) > "${RUN_TMP}/log.${scope}" 2>&1
  rc=$?
  set -e
  t1="$(now_ms)"
  if (( rc == 0 )); then
    [[ -n "$sha" ]] && save_stamp "$scope" "$sha" || true
    record_result "$scope" "pass" "$((t1 - t0))" "ran"
  else
    record_result "$scope" "fail" "$((t1 - t0))" "exit ${rc}"
  fi
  return "$rc"
}

wait_pids() { local rc=0 pid; for pid in "$@"; do wait "$pid" || rc=1; done; return "$rc"; }

wait_ready() {
  local key="$1" label="${2:-$1}"
  while [[ ! -f "${RUN_TMP}/${key}.ready" ]]; do
    [[ -f "${RUN_TMP}/${key}.failed" ]] && { echo "Aborting: ${label} failed" >&2; return 1; }
    sleep 0.02
  done
}

detect_browser() {
  [[ -n "${PLAYWRIGHT_EXECUTABLE_PATH:-}" ]] && return 0
  local cand
  for cand in /usr/bin/google-chrome /usr/bin/chromium /usr/bin/chromium-browser; do
    [[ -x "$cand" ]] && { export PLAYWRIGHT_EXECUTABLE_PATH="$cand"; return 0; }
  done
}

setup_rust_host_env() {
  export CARGO_TARGET_DIR="${CI_TARGET_HOST:-${CACHE_ROOT}/target-host}"
  export LINKLAN_FAST_SYNC=1
  command -v sccache >/dev/null 2>&1 && export RUSTC_WRAPPER=sccache
  command -v mold >/dev/null 2>&1 && export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-fuse-ld=mold"
}

ensure_web_node_modules() {
  local lock_sha nm_parent nm_cache tmp_nm
  lock_sha="$(sha256sum apps/web/bun.lock apps/web/package.json 2>/dev/null | sha256sum | awk '{print substr($1,1,20)}')"
  nm_parent="${CACHE_ROOT}/web-node-modules/${lock_sha}"
  nm_cache="${nm_parent}/node_modules"
  if [[ "$NO_CACHE" != "true" && -d "${nm_cache}/playwright-core" && -x "${nm_cache}/.bin/vite" ]]; then
    [[ -e apps/web/node_modules ]] || ln -s "${nm_cache}" apps/web/node_modules
    return 0
  fi
  [[ -L apps/web/node_modules ]] && rm -f apps/web/node_modules
  bun install --cwd apps/web --frozen-lockfile --prefer-offline
  if [[ "$NO_CACHE" != "true" && -d apps/web/node_modules && ! -L apps/web/node_modules && -w "${CACHE_ROOT}/web-node-modules" && ! -d "${nm_cache}" ]]; then
    mkdir -p "${nm_parent}"
    tmp_nm="$(mktemp -d "${nm_parent}/.tmp.XXXXXX")"
    if cp -a apps/web/node_modules/. "${tmp_nm}/" 2>/dev/null; then
      mv -T "${tmp_nm}" "${nm_cache}" 2>/dev/null || rm -rf "${tmp_nm}"
    else
      rm -rf "${tmp_nm}"
    fi
  fi
}

# --- 1. Scope detection (<0.1s) ---
NEED_guard=1 NEED_ios=1 NEED_web=0 NEED_rust=0 NEED_cli=0 NEED_musl=0 NEED_boot_stub=0 NEED_lcd=0 NEED_formal=0 NEED_sim_full=0 NEED_ceiling=0
if (( ${#REQUESTED_SCOPES[@]} > 0 )); then
  NEED_guard=0 NEED_ios=0 NO_CACHE="true"
  for req in "${REQUESTED_SCOPES[@]}"; do
    case "$req" in
      guard|ios|web|rust|cli|musl|boot_stub|lcd|formal|sim_full|ceiling) printf -v "NEED_${req}" 1 ;;
      all) NEED_guard=1 NEED_ios=1 NEED_web=1 NEED_rust=1 NEED_cli=1 NEED_musl=1 NEED_boot_stub=1 NEED_lcd=1 NEED_formal=1 NEED_sim_full=1 NEED_ceiling=1 ;;
      *) echo "ERROR: unknown scope '${req}' (expected: guard, ios, web, rust, cli, musl, boot_stub, lcd, formal, sim_full, ceiling, all)" >&2; exit 2 ;;
    esac
  done
elif is_truthy "$FORCE_ALL" || [[ "$IS_MAIN" == "true" || "$EVENT_NAME" != "pull_request" ]] || is_truthy "$REQUIRE_CEILING" || is_truthy "$REQUIRE_BIONIC"; then
  NEED_web=1 NEED_rust=1 NEED_cli=1 NEED_musl=1 NEED_boot_stub=1 NEED_lcd=1 NEED_formal=1 NEED_sim_full=1 NEED_ceiling=1
else
  [[ -z "$BASE_SHA" ]] && git rev-parse -q --verify HEAD^1 >/dev/null 2>&1 && BASE_SHA="$(git rev-parse HEAD^1)"
  [[ -n "$BASE_SHA" ]] && ! git cat-file -e "${BASE_SHA}^{commit}" 2>/dev/null && git fetch --no-tags --depth=1 origin "$BASE_SHA" >/dev/null 2>&1 || true
  CHANGED_FILES=""
  [[ -n "$BASE_SHA" ]] && CHANGED_FILES="$(git diff --name-only "${BASE_SHA}...HEAD" 2>/dev/null || git diff --name-only "${BASE_SHA}..HEAD" 2>/dev/null || true)"
  [[ -z "$CHANGED_FILES" ]] && git rev-parse -q --verify HEAD^1 >/dev/null 2>&1 && CHANGED_FILES="$(git diff --name-only HEAD^1 HEAD 2>/dev/null || true)"
  if [[ -z "$CHANGED_FILES" ]]; then
    NEED_web=1 NEED_rust=1 NEED_cli=1 NEED_musl=1 NEED_boot_stub=1 NEED_lcd=1 NEED_formal=1 NEED_sim_full=1 NEED_ceiling=1
  else
    while IFS= read -r f; do
      [[ -z "$f" ]] && continue
      case "$f" in apps/web/*|contracts/*|DESIGN.md|.agents/skills/verify/*|.github/workflows/ci.yml|.ci/run-ci.sh) NEED_web=1 ;; esac
      case "$f" in
        apps/api/boot-stub/*|scripts/build-android-apk.sh) NEED_boot_stub=1 ;;
        Cargo.toml|Cargo.lock|crates/*|apps/api/*|tools/sim-la7/*|contracts/*|.github/workflows/ci.yml|.ci/run-ci.sh) NEED_rust=1 ;;
      esac
      case "$f" in apps/cli/*|Cargo.toml|Cargo.lock|crates/linklan-types/*|contracts/*|apps/api/deny.toml|deny.toml|.github/workflows/ci.yml|.ci/run-ci.sh) NEED_cli=1 ;; esac
      case "$f" in apps/lcd/*|scripts/build-android-apk.sh|contracts/fixtures/sse/*) NEED_lcd=1 ;; esac
      case "$f" in formal/*|crates/linklan-modem/*|crates/linklan-net/*|apps/api/src/net/wan/*|apps/api/src/net_plane/*|apps/api/src/net/tailscale*.rs|apps/api/src/updater/*|apps/api/scripts/start.sh|apps/api/src/modem/*|apps/api/src/esim/*|apps/api/src/events.rs) NEED_formal=1 ;; esac
      case "$f" in apps/api/*|crates/*|tools/sim-la7/*|apps/lcd/*|apps/api/boot-stub/*|.ci/run-ci.sh) NEED_ceiling=1 ;; esac
    done <<< "$CHANGED_FILES"
    (( NEED_rust == 1 || NEED_web == 1 )) && NEED_musl=1
    (( NEED_web == 1 || NEED_rust == 1 || NEED_lcd == 1 )) && NEED_sim_full=1
  fi
fi

# Compute tree hashes lazily ONLY for scopes that are actually needed (skips 10x git ls-tree on --scope runs).
SHA_WEB_DIST="" SHA_web="" SHA_rust="" SHA_cli="" SHA_musl="" SHA_boot_stub="" SHA_lcd="" SHA_formal="" SHA_sim_full="" SHA_ceiling=""
if (( NEED_web == 1 || NEED_musl == 1 || NEED_sim_full == 1 || NEED_ceiling == 1 )); then
  SHA_WEB_DIST="$(tree_hash apps/web)"
fi
if (( ${#REQUESTED_SCOPES[@]} == 0 )); then
  (( NEED_web == 1 )) && SHA_web="$(tree_hash apps/web contracts DESIGN.md .agents/skills/verify .github/workflows/ci.yml .ci/run-ci.sh)"
  (( NEED_rust == 1 )) && SHA_rust="$(tree_hash_no_bootstub Cargo.toml Cargo.lock crates apps/api apps/cli tools/sim-la7 contracts .github/workflows/ci.yml .ci/run-ci.sh)"
  (( NEED_cli == 1 )) && SHA_cli="$(tree_hash apps/cli apps/api/tests/cli_live_e2e.rs Cargo.toml Cargo.lock crates/linklan-types contracts apps/api/deny.toml deny.toml .github/workflows/ci.yml .ci/run-ci.sh)"
  (( NEED_musl == 1 )) && SHA_musl="$({ printf '%s\n' "$MUSL_PROFILE"; git ls-tree -r HEAD -- Cargo.toml Cargo.lock crates apps/api apps/web .github/workflows/ci.yml .ci/run-ci.sh 2>/dev/null || true; } | { grep -v $'\tapps/api/boot-stub/' || true; } | sha256sum | awk '{print substr($1,1,20)}')"
  (( NEED_boot_stub == 1 )) && SHA_boot_stub="$(tree_hash apps/api/boot-stub scripts/build-android-apk.sh .ci/run-ci.sh)"
  (( NEED_lcd == 1 )) && SHA_lcd="$(tree_hash apps/lcd scripts/build-android-apk.sh contracts/fixtures/sse .ci/run-ci.sh)"
  (( NEED_formal == 1 )) && SHA_formal="$(tree_hash formal crates/linklan-modem crates/linklan-net apps/api/src/net/wan apps/api/src/net_plane apps/api/src/net/tailscale.rs apps/api/src/net/tailscale_rules.rs apps/api/src/net/tailscale_daemon.rs apps/api/src/net/tailscale_netlink.rs apps/api/src/updater apps/api/scripts/start.sh apps/api/src/modem apps/api/src/esim apps/api/src/events.rs .ci/run-ci.sh)"
  (( NEED_sim_full == 1 )) && SHA_sim_full="$(tree_hash_no_bootstub Cargo.toml Cargo.lock crates apps/api apps/web apps/lcd tools/sim-la7 contracts .agents/skills/verify .github/workflows/ci.yml .ci/run-ci.sh)"
  (( NEED_ceiling == 1 )) && SHA_ceiling="$(tree_hash apps/api crates tools/sim-la7 apps/lcd .ci/run-ci.sh)"
fi

WEB_DIST_CACHE="${CACHE_ROOT}/web-dist/${SHA_WEB_DIST}"
materialize_web_dist() {
  rm -rf apps/web/dist && mkdir -p apps/web/dist
  cp -a "${WEB_DIST_CACHE}/." apps/web/dist/
  touch "${RUN_TMP}/web-dist.ready"
}
save_web_dist() {
  [[ -n "$SHA_WEB_DIST" ]] || return 0
  mkdir -p "${CACHE_ROOT}/web-dist"
  local tmp_d; tmp_d="$(mktemp -d "${CACHE_ROOT}/web-dist/.tmp.XXXXXX")"
  cp -a apps/web/dist/. "$tmp_d/"
  mv -T "$tmp_d" "$WEB_DIST_CACHE" 2>/dev/null || rm -rf "$tmp_d"
}

# --- 2. Scope implementations ---
do_guard() {
  GITHUB_EVENT_NAME="$EVENT_NAME" CI_PR_TITLE="$PR_TITLE" python3 .ci/repo-guard.py --ci & local p_rg=$!
  python3 .ci/repo-guard.py --self-test & local p_rg_st=$!
  node scripts/audit-dead-code.mjs --ci & local p_dc=$!
  python3 scripts/verify-rc-debloat.py --check-and-self-test & local p_rc=$!
  node scripts/hil-tailscale.mjs --dry-run --out "${RUN_TMP}/hil-dry-run" & local p_hil_ts=$!
  node scripts/hil-tailscale.mjs --mode usb-full --dry-run --out "${RUN_TMP}/hil-usb-dry" & local p_hil_usb=$!
  node scripts/hil-tailscale.mjs --mode usb-full --dry-run --serial 127.0.0.1:5555 --out "${RUN_TMP}/hil-usb-remote-dry" & local p_hil_rm=$!
  wait_pids "$p_rg" "$p_rg_st" "$p_dc" "$p_rc" "$p_hil_ts" "$p_hil_usb" "$p_hil_rm"
}

do_ios() {
  python3 apps/ios/scripts/gen_xcodeproj.py --check & local p_gen=$!
  node apps/ios/scripts/test-gen-api-models.mjs & local p_models=$!
  python3 - <<'PY'
import pathlib, plistlib, re
ios_dir = pathlib.Path("apps/ios")
pbxproj = (ios_dir / "OpenLinklan.xcodeproj/project.pbxproj").read_text(encoding="utf-8")
assert 'SWIFT_VERSION = "6.0";' in pbxproj or "SWIFT_VERSION = 6.0;" in pbxproj
assert "SWIFT_STRICT_CONCURRENCY = complete;" in pbxproj
assert 'IPHONEOS_DEPLOYMENT_TARGET = "26.0";' in pbxproj or "IPHONEOS_DEPLOYMENT_TARGET = 26.0;" in pbxproj or 'IPHONEOS_DEPLOYMENT_TARGET = "27.0";' in pbxproj or "IPHONEOS_DEPLOYMENT_TARGET = 27.0;" in pbxproj
assert "XCRemoteSwiftPackageReference" not in pbxproj
with (ios_dir / "App/App-Info.plist").open("rb") as fh:
    ats = plistlib.load(fh).get("NSAppTransportSecurity", {})
assert ats.get("NSAllowsArbitraryLoads") is not True and ats.get("NSAllowsLocalNetworking") is True
assert set(ats.get("NSExceptionDomains", {}).keys()) == {"192.168.42.1", "192.168.43.1"}
sec_re = re.compile(rb"NSAllowsArbitraryLoads\s*</key>\s*<true/>|-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----")
for p in ios_dir.rglob("*"):
    if not p.is_file():
        continue
    assert p.suffix.lower() not in {".p8", ".pk8", ".pem", ".key", ".mobileprovision"}, f"Forbidden: {p}"
    if p.suffix in {".swift", ".plist"}:
        raw = p.read_bytes()
        if b"NSAllowsArbitraryLoads" in raw or b"PRIVATE KEY-----" in raw:
            assert not sec_re.search(raw), f"Security fail: {p}"
print("iOS static ATS, PII, and Swift 6 hygiene checks passed.")
PY
  wait_pids "$p_gen" "$p_models"
}

do_web() {
  trap '[[ -f "${RUN_TMP}/web-dist.ready" ]] || touch "${RUN_TMP}/web-dist.failed"' EXIT
  ensure_web_node_modules
  bun run --cwd apps/web lint & local p_lint=$!
  bun run --cwd apps/web test & local p_test=$!
  bun run --cwd apps/web typecheck & local p_tsc=$!
  (cd apps/web && ./node_modules/.bin/vite build)

  python3 - <<'PY'
import gzip, pathlib, re
dist = pathlib.Path("apps/web/dist")
assert dist.is_dir(), "apps/web/dist missing"
cdn_re = re.compile(r"(<script[^>]+src=|<link[^>]+href=)[^>]*https?://|@import\s+url\([^)]*https?://|fonts\.googleapis\.com|fonts\.gstatic\.com", re.I)
total_gz = 0
for p in sorted(dist.rglob("*")):
    if not p.is_file():
        continue
    rel = p.relative_to(dist).as_posix()
    assert not rel.endswith(".map") and p.suffix.lower() not in {".woff", ".woff2", ".ttf", ".eot", ".otf"}, f"Bad asset: {rel}"
    data = p.read_bytes()
    total_gz += len(gzip.compress(data, compresslevel=9))
    if p.suffix in {".html", ".js", ".css", ".webmanifest"}:
        assert not cdn_re.search(data.decode("utf-8", errors="ignore")), f"CDN ref in {rel}"
print(f"apps/web/dist gzipped total: {total_gz} B (budget <= 524288 B)")
assert total_gz <= 524288, f"dist exceeds 524288 B ({total_gz})"
assert pathlib.Path("DESIGN.md").is_file() and pathlib.Path("DESIGN.md").read_text(encoding="utf-8").strip(), "DESIGN.md missing or empty"
assert pathlib.Path("apps/web/src/App.tsx").is_file(), "apps/web/src/App.tsx missing"
PY
  save_web_dist
  touch "${RUN_TMP}/web-dist.ready"

  detect_browser
  local web_e2e_args=(--demo --no-build --out .audit/verify/web-e2e-demo)
  (( NEED_sim_full == 1 )) && web_e2e_args+=(--smoke)
  node .agents/skills/verify/scripts/verify-web-e2e.mjs "${web_e2e_args[@]}"
  wait_pids "$p_lint" "$p_test" "$p_tsc"
}

do_rust() {
  local work_tmp=""
  trap '[[ -n "${work_tmp:-}" ]] && rm -rf "$work_tmp"; [[ -f "${RUN_TMP}/bins.ready" ]] || touch "${RUN_TMP}/bins.failed"; [[ -f "${RUN_TMP}/rust.ready" ]] || touch "${RUN_TMP}/rust.failed"' EXIT
  setup_rust_host_env
  export LINKLAN_SKIP_WEB_DIST=1
  work_tmp="$(pick_work_tmp)"
  export TMPDIR="$work_tmp"
  cargo fmt --all -- --check & local p_fmt=$!
  cargo deny --manifest-path apps/api/Cargo.toml check & local p_deny=$!
  node contracts/scripts/validate-contracts.mjs & local p_val=$!
  CARGO_TARGET_DIR="${CI_TARGET_CLIPPY:-${CACHE_ROOT}/target-clippy}" cargo clippy --workspace --all-targets -- -D warnings & local p_clippy=$!

  cargo build --manifest-path Cargo.toml --bin sim-la7 --bin linklan-agent
  touch "${RUN_TMP}/bins.ready"

  SIM_LA7_SKIP_BUILD=1 bash tools/sim-la7/run-e2e.sh & local p_e2e=$!
  (
    if command -v cargo-nextest >/dev/null 2>&1; then cargo nextest run --workspace; else cargo test --workspace; fi

    local curr_tag="" last_tag=""
    [[ "${GITHUB_REF:-}" == refs/tags/* ]] && curr_tag="${GITHUB_REF_NAME:-${GITHUB_REF#refs/tags/}}"
    pick_prev_tag() {
      if [[ -n "$curr_tag" ]]; then git tag --sort=-v:refname | grep -Fxv "$curr_tag" | head -n1 || true
      else git tag --sort=-v:refname | head -n1 || true; fi
    }
    last_tag="$(pick_prev_tag)"
    [[ -z "$last_tag" ]] && { git fetch --tags --depth=1 origin >/dev/null 2>&1 || true; last_tag="$(pick_prev_tag)"; }
    if [[ -n "$last_tag" ]] && command -v oasdiff >/dev/null 2>&1; then
      git show "${last_tag}:contracts/openapi.json" > "${RUN_TMP}/prev-openapi.json"
      printf 'response-optional-property-added info\nresponse-body-one-of-added info\nresponse-property-enum-value-added info\n' > "${RUN_TMP}/oasdiff-severity.txt"
      local -a ignore_args=()
      [[ -f contracts/oasdiff-err-ignore.txt ]] && ignore_args=(--err-ignore contracts/oasdiff-err-ignore.txt)
      oasdiff breaking --fail-on ERR --severity-levels "${RUN_TMP}/oasdiff-severity.txt" "${ignore_args[@]}" \
        "${RUN_TMP}/prev-openapi.json" contracts/openapi.json
    fi
  ) & local p_test=$!

  wait_pids "$p_fmt" "$p_deny" "$p_val" "$p_e2e" "$p_clippy" "$p_test"
  touch "${RUN_TMP}/rust.ready"
}

do_cli() {
  local work_tmp=""
  trap '[[ -n "${work_tmp:-}" ]] && rm -rf "$work_tmp"' EXIT
  local deny_cfg="apps/api/deny.toml"
  [[ -f deny.toml ]] && deny_cfg="deny.toml"
  if (( RUN_rust == 1 )); then
    cargo deny --manifest-path apps/cli/Cargo.toml --config "$deny_cfg" check
    wait_ready rust "rust scope"
    echo "[cli] Covered by workspace rust clippy/nextest + CLI cargo-deny."
    return 0
  fi
  setup_rust_host_env
  export LINKLAN_SKIP_WEB_DIST=1
  work_tmp="$(pick_work_tmp)"
  export TMPDIR="$work_tmp"
  cargo fmt --all -- --check & local p_fmt=$!
  cargo deny --manifest-path apps/cli/Cargo.toml --config "$deny_cfg" check & local p_deny=$!
  CARGO_TARGET_DIR="${CI_TARGET_CLIPPY:-${CACHE_ROOT}/target-clippy}" cargo clippy -p linklan-cli --all-targets -- -D warnings & local p_cl1=$!
  if command -v cargo-nextest >/dev/null 2>&1; then
    cargo nextest run -p linklan-cli && cargo nextest run -p linklan-agent --test cli_live_e2e
  else
    cargo test -p linklan-cli && cargo test -p linklan-agent --test cli_live_e2e
  fi
  wait_pids "$p_fmt" "$p_deny" "$p_cl1"
}

do_sim_full() {
  local work_tmp=""
  trap '[[ -n "${work_tmp:-}" ]] && rm -rf "$work_tmp"' EXIT
  work_tmp="$(pick_work_tmp)"
  export TMPDIR="$work_tmp"
  wait_ready web-dist "web build"
  wait_ready bins "host binary build"
  [[ -d apps/web/node_modules/playwright-core ]] || ensure_web_node_modules
  detect_browser
  setup_rust_host_env
  export CI_TARGET_MUSL="${CI_TARGET_MUSL:-${CACHE_ROOT}/target-musl}"
  unset LINKLAN_SKIP_WEB_DIST
  if (( RUN_rust == 0 )); then
    LINKLAN_SKIP_WEB_DIST=1 cargo build --manifest-path Cargo.toml --bin sim-la7 --bin linklan-agent
  fi
  bash tools/sim-la7/verify-all.sh --skip-web-build --skip-rust-build --skip-run-e2e --skip-lcd-jvm --web-dir "${REPO_ROOT}/apps/web/dist" --out .audit/verify/full-sim
}

do_musl() {
  trap '[[ -f "${RUN_TMP}/musl.ready" ]] || touch "${RUN_TMP}/musl.failed"' EXIT
  export CARGO_TARGET_DIR="${CI_TARGET_MUSL:-${CACHE_ROOT}/target-musl}"
  unset LINKLAN_SKIP_WEB_DIST
  export RUSTC_WRAPPER="" RUSTFLAGS=""
  wait_ready web-dist "web build"
  if (( RUN_ceiling == 1 )); then
    cargo zigbuild --manifest-path Cargo.toml --profile "$MUSL_PROFILE" --target aarch64-unknown-linux-musl --bin linklan-agent --bin sim-la7
  else
    cargo zigbuild --manifest-path apps/api/Cargo.toml --profile "$MUSL_PROFILE" --target aarch64-unknown-linux-musl
  fi
  local bin="${CARGO_TARGET_DIR}/aarch64-unknown-linux-musl/${MUSL_PROFILE}/linklan-agent"
  local sim_bin="${CARGO_TARGET_DIR}/aarch64-unknown-linux-musl/${MUSL_PROFILE}/sim-la7"
  test -f "$bin"
  local bin_size bin_budget=8388608
  bin_size="$(stat -c%s "$bin")"
  [[ "$MUSL_PROFILE" == "release-ci" ]] && bin_budget=10485760
  echo "linklan-agent (${MUSL_PROFILE}) size: ${bin_size} B (budget <= ${bin_budget} B)"
  (( bin_size <= bin_budget ))
  ! readelf -d "$bin" 2>/dev/null | grep -q 'NEEDED'
  printf 'MUSL_AGENT_BIN=%q\nMUSL_SIM_BIN=%q\n' "$bin" "$sim_bin" > "${RUN_TMP}/musl.env"
  touch "${RUN_TMP}/musl.ready"

  local qbin host_sim
  qbin="$(command -v qemu-aarch64-static || command -v qemu-aarch64)"
  host_sim="${CI_TARGET_HOST:-${CACHE_ROOT}/target-host}/debug/sim-la7"
  [[ -f "${RUN_TMP}/bins.ready" || "$RUN_rust" -eq 1 ]] && { wait_ready bins "host binary build" || true; }
  if [[ -x "$host_sim" ]]; then
    (
      mkdir -p .audit/verify/ceiling
      local API_DIR="${REPO_ROOT}/apps/api" SIM_DIR="${REPO_ROOT}/tools/sim-la7"
      # shellcheck source=../tools/sim-la7/lib-sim.sh
      source "${SIM_DIR}/lib-sim.sh"
      init_sim_paths
      trap cleanup_sim EXIT INT TERM
      SIM_BIN="$host_sim"
      AGENT_BIN="${RUN_TMP}/qemu-agent-wrapper"
      printf '#!/usr/bin/env bash\nexec "%s" "%s" "$@"\n' "${qbin}" "${bin}" > "$AGENT_BIN"
      chmod 0755 "$AGENT_BIN"
      local AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT BASE_URL CTRL_URL apid
      read -r AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT < <(pick_ports 5)
      BASE_URL="http://127.0.0.1:${AGENT_PORT}"
      CTRL_URL="http://127.0.0.1:${CTRL_PORT}"
      stage_agent_slot_a
      start_sim_serve "${TMP_DIR}/sim.log" valid
      wait_sim_health
      export_agent_env
      start_agent "${TMP_DIR}/agent.log"
      wait_api_health
      apid="$(cat "${DATA_DIR}/state/agent.pid")"
      if (( SOAK_DURATION_SECS > 0 )); then
        echo "[musl] Running soak-probe.py loop for SOAK_DURATION_SECS=${SOAK_DURATION_SECS}s..."
        local soak_t0 soak_iter=0 soak_iter_dir="${RUN_TMP}/soak-iters" soak_out
        mkdir -p "$soak_iter_dir"
        soak_t0="$(date +%s)"
        while true; do
          soak_iter=$((soak_iter + 1))
          soak_out="${soak_iter_dir}/iter-${soak_iter}.json"
          python3 "${SIM_DIR}/soak-probe.py" --label "aarch64-musl-qemu-ci-iter${soak_iter}" --agent-url "${BASE_URL}" --ctrl-url "${CTRL_URL}" --agent-pid "${apid}" --sse-cycles 30 --api-polls 100 --concurrency 5 --max-rss-kb 0 --max-fd-drift 2 --out "${soak_out}"
          cp -f "${soak_out}" ".audit/verify/ceiling/soak-aarch64-musl-ci.json"
          (( $(date +%s) - soak_t0 >= SOAK_DURATION_SECS )) && break
          sleep 1
        done
        python3 - "${soak_iter_dir}" "${SOAK_DURATION_SECS}" "$(( $(date +%s) - soak_t0 ))" ".audit/verify/ceiling/soak-aarch64-musl-duration.json" <<'PY'
import glob, json, os, sys
iter_dir, target_s, elapsed_s, out_path = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
files = sorted(glob.glob(os.path.join(iter_dir, "iter-*.json")))
assert files, "No soak iterations recorded"
reports = [json.load(open(f, encoding="utf-8")) for f in files]
rss_vals = [r["after"]["rss_kb"] for r in reports if r.get("after", {}).get("rss_kb") is not None]
fd_drifts = [r["fd_drift"] for r in reports if r.get("fd_drift") is not None]
summary = {
    "label": "aarch64-musl-qemu-duration", "ok": all(r["ok"] for r in reports),
    "target_duration_secs": target_s, "elapsed_s": elapsed_s, "iterations": len(reports),
    "total_sse_cycles": sum(r["sse_cycles"] for r in reports), "total_sse_events": sum(r["sse_events"] for r in reports),
    "total_api_polls": sum(r["api_polls"] for r in reports), "total_errors_5xx": sum(r["errors_5xx"] for r in reports),
    "max_rss_kb": max(rss_vals) if rss_vals else None, "max_fd_drift": max(fd_drifts) if fd_drifts else None,
}
with open(out_path, "w", encoding="utf-8") as f:
    json.dump(summary, f, indent=2)
print(json.dumps(summary, indent=2))
if not summary["ok"]:
    raise SystemExit(1)
PY
      else
        python3 "${SIM_DIR}/soak-probe.py" --label "aarch64-musl-qemu-ci" --agent-url "${BASE_URL}" --ctrl-url "${CTRL_URL}" --agent-pid "${apid}" --sse-cycles 20 --api-polls 60 --concurrency 5 --max-rss-kb 0 --max-fd-drift 2 --out ".audit/verify/ceiling/soak-aarch64-musl-ci.json"
      fi
    )
    return $?
  fi

  local tmp_q port doh_port qpid="" tok rc=1
  tmp_q="$(mktemp -d "${RUN_TMP}/qemu.XXXXXX")"
  read -r port doh_port < <(python3 -c 'import socket; ss=[socket.socket() for _ in range(2)]; [s.bind(("127.0.0.1",0)) for s in ss]; print(*(s.getsockname()[1] for s in ss)); [s.close() for s in ss]')
  "$qbin" "$bin" --mock --listen "127.0.0.1:${port}" --doh-listen "127.0.0.1:${doh_port}" --data-dir "$tmp_q" >"${tmp_q}/agent.log" 2>&1 &
  qpid=$!
  trap '[[ -n "${qpid:-}" ]] && { kill "$qpid" 2>/dev/null || true; wait "$qpid" 2>/dev/null || true; }' EXIT
  for _ in $(seq 1 200); do
    if [[ -s "${tmp_q}/lcd.token" ]]; then
      tok="$(tr -d '\r\n' < "${tmp_q}/lcd.token")"
      if curl -sf -H "Authorization: Bearer ${tok}" "http://127.0.0.1:${port}/api/health" | grep -q '"status":"ok"'; then
        echo "qemu-aarch64-static --mock health check passed."; rc=0; break
      fi
    fi
    sleep 0.05
  done
  kill "$qpid" 2>/dev/null || true; wait "$qpid" 2>/dev/null || true; qpid=""
  (( rc != 0 )) && cat "${tmp_q}/agent.log" >&2 || true
  return "$rc"
}

do_ceiling() {
  mkdir -p .audit/verify/ceiling
  local missing=() failed=0 tier_pids=() tier_names=() ceiling_logs="${RUN_TMP}/ceiling-tiers"
  mkdir -p "${ceiling_logs}"

  run_ceiling_tier() {
    local tname="$1"; shift
    local t0 t1 rc=0
    t0="$(now_ms)"
    set +e; ( set -euo pipefail; "$@" ) > "${ceiling_logs}/${tname}.log" 2>&1; rc=$?; set -e
    t1="$(now_ms)"
    printf '%d|%d\n' "$rc" "$((t1 - t0))" > "${ceiling_logs}/${tname}.res"
    return "$rc"
  }

  if command -v ip >/dev/null 2>&1 && command -v iptables-legacy >/dev/null 2>&1 \
    && { { [[ "${EUID}" -eq 0 ]] && unshare -mn ip link >/dev/null 2>&1; } || sudo -n unshare -mn ip link >/dev/null 2>&1; }; then
    tier_names+=("netns")
    run_ceiling_tier netns bash -c '
      set -euo pipefail
      while [[ ! -f "'"${RUN_TMP}"'/bins.ready" ]]; do [[ -f "'"${RUN_TMP}"'/bins.failed" ]] && exit 1; sleep 0.02; done
      netns_target="'"${CI_TARGET_HOST:-${CACHE_ROOT}/target-host}"'"
      netns_flags=(--out .audit/verify/ceiling)
      [[ -x "${netns_target}/debug/sim-la7" && -x "${netns_target}/debug/linklan-agent" ]] && netns_flags+=(--skip-build)
      CARGO_TARGET_DIR="${netns_target}" LINKLAN_FAST_SYNC=1 bash tools/sim-la7/verify-netns.sh "${netns_flags[@]}"
    ' & tier_pids+=($!)
  else
    echo "[ceiling] SKIP Tier 1 (netns): runner lacks CAP_SYS_ADMIN/CAP_NET_ADMIN or iptables-legacy"
    missing+=("netns")
  fi

  local k414_dir="${CACHE_ROOT}/kernel-414"
  [[ ! -f "${k414_dir}/Image" && -f "${HOME}/.cache/open-linklan/kernel-414/Image" ]] && k414_dir="${HOME}/.cache/open-linklan/kernel-414"
  if command -v qemu-system-aarch64 >/dev/null 2>&1 && [[ -f "${k414_dir}/Image" && -x "${k414_dir}/alpine-rootfs/sbin/iptables-legacy" ]]; then
    tier_names+=("kernel414")
    run_ceiling_tier kernel414 bash -c '
      set -euo pipefail
      while [[ ! -f "'"${RUN_TMP}"'/web-dist.ready" ]]; do [[ -f "'"${RUN_TMP}"'/web-dist.failed" ]] && exit 1; sleep 0.02; done
      k414_args=(--cache-dir "'"$(dirname "${k414_dir}")"'" --out .audit/verify/ceiling)
      if (( '"${RUN_musl}"' == 1 )); then
        while [[ ! -f "'"${RUN_TMP}"'/musl.ready" ]]; do [[ -f "'"${RUN_TMP}"'/musl.failed" ]] && exit 1; sleep 0.02; done
      fi
      if [[ -f "'"${RUN_TMP}"'/musl.env" ]]; then
        source "'"${RUN_TMP}"'/musl.env"
        [[ -x "${MUSL_AGENT_BIN:-}" && -x "${MUSL_SIM_BIN:-}" ]] && k414_args+=(--skip-rust-build --agent-bin "${MUSL_AGENT_BIN}" --sim-bin "${MUSL_SIM_BIN}")
      fi
      bash tools/sim-la7/verify-kernel-414.sh "${k414_args[@]}"
    ' & tier_pids+=($!)
  else
    echo "[ceiling] SKIP Tier 3 (kernel414): runner lacks qemu-system-aarch64, ${k414_dir}/Image, or alpine-rootfs/sbin/iptables-legacy"
    missing+=("kernel414")
  fi

  local avd_dir="${CACHE_ROOT}/avd"
  [[ ! -d "$avd_dir" && -d "${HOME}/.cache/open-linklan/avd" ]] && avd_dir="${HOME}/.cache/open-linklan/avd"
  if [[ -r /dev/kvm && -w /dev/kvm && -x "${ANDROID_HOME}/emulator/emulator" && -x "${ANDROID_HOME}/platform-tools/adb" && -d "${ANDROID_HOME}/system-images/android-30/aosp_atd/x86_64" && -d "$avd_dir" ]]; then
    tier_names+=("avd")
    run_ceiling_tier avd bash -c '
      set -euo pipefail
      while [[ ! -f "'"${RUN_TMP}"'/web-dist.ready" ]]; do [[ -f "'"${RUN_TMP}"'/web-dist.failed" ]] && exit 1; sleep 0.02; done
      avd_args=(--out .audit/verify/ceiling)
      if (( '"${RUN_boot_stub}"' == 1 )); then while [[ ! -f "'"${RUN_TMP}"'/boot_stub.ready" ]]; do [[ -f "'"${RUN_TMP}"'/boot_stub.failed" ]] && exit 1; sleep 0.02; done; fi
      if (( '"${RUN_lcd}"' == 1 )); then while [[ ! -f "'"${RUN_TMP}"'/lcd.ready" ]]; do [[ -f "'"${RUN_TMP}"'/lcd.failed" ]] && exit 1; sleep 0.02; done; fi
      [[ -f apps/api/boot-stub/build/boot-stub.apk && -f apps/lcd/build/open-linklan-lcd.apk ]] && avd_args+=(--skip-apk-build)
      OPEN_LINKLAN_CACHE_DIR="'"${CACHE_ROOT}"'" bash tools/sim-la7/verify-avd.sh "${avd_args[@]}"
    ' & tier_pids+=($!)
  else
    echo "[ceiling] SKIP Tier 4 (avd): runner lacks /dev/kvm, Android emulator/adb, android-30 aosp_atd image, or cached AVD (${avd_dir})"
    missing+=("avd")
  fi

  local bionic_dir="${OEM_BIONIC_DIR:-${CACHE_ROOT}/oem-private/bionic}" bionic_req=0
  [[ ! -d "$bionic_dir" && -d "${HOME}/.cache/open-linklan/oem-private/bionic" ]] && bionic_dir="${HOME}/.cache/open-linklan/oem-private/bionic"
  is_truthy "$REQUIRE_BIONIC" && bionic_req=1
  if [[ -f tools/sim-la7/verify-bionic-shell.sh ]]; then
    tier_names+=("bionic-shell")
    run_ceiling_tier bionic-shell env OEM_BIONIC_DIR="$bionic_dir" CI_REQUIRE_BIONIC="$bionic_req" \
      bash tools/sim-la7/verify-bionic-shell.sh --out .audit/verify/ceiling & tier_pids+=($!)
  elif (( bionic_req == 1 )); then
    echo "[ceiling] ERROR: CI_REQUIRE_BIONIC=${REQUIRE_BIONIC} but tools/sim-la7/verify-bionic-shell.sh is missing" >&2; failed=1
  else
    echo "[ceiling] SKIP bionic-shell: tools/sim-la7/verify-bionic-shell.sh not present"
  fi

  (( ${#tier_pids[@]} > 0 )) && { wait_pids "${tier_pids[@]}" || failed=1; }
  local tn trc tms
  for tn in "${tier_names[@]:-}"; do
    [[ -z "$tn" ]] && continue
    IFS='|' read -r trc tms < "${ceiling_logs}/${tn}.res" 2>/dev/null || { trc=1; tms=0; }
    echo "[ceiling] === ${tn} (rc=${trc}, ${tms} ms) ==="
    cat "${ceiling_logs}/${tn}.log" 2>/dev/null || true
  done
  if is_truthy "$REQUIRE_CEILING" && (( ${#missing[@]} > 0 )); then
    echo "[ceiling] ERROR: CI_REQUIRE_CEILING=${REQUIRE_CEILING} but runner lacks: ${missing[*]}" >&2; return 1
  fi
  return "$failed"
}

run_apk_scope() {
  local scope="$1" app_dir="$2" apk_name="$3" max_bytes="$4"
  trap '[[ -f "'"${RUN_TMP}/${scope}"'.ready" ]] || touch "'"${RUN_TMP}/${scope}"'.failed"' EXIT
  (
    bash "${app_dir}/build.sh"
    local apk="${app_dir}/build/${apk_name}" sz
    sz="$(stat -c%s "$apk")"; echo "${apk_name} size: ${sz} B (<= ${max_bytes})"
    (( sz <= max_bytes ))
    "${ANDROID_HOME}/build-tools/30.0.3/apksigner" verify --print-certs "$apk" | grep -qi "c8a2e9bc"
    touch "${RUN_TMP}/${scope}.ready"
  ) & local p_apk=$!
  bash "${app_dir}/scripts/test-jvm.sh" & local p_jvm=$!
  wait_pids "$p_apk" "$p_jvm"
}

do_boot_stub() { run_apk_scope boot_stub apps/api/boot-stub boot-stub.apk 131072; }
do_lcd() { run_apk_scope lcd apps/lcd open-linklan-lcd.apk 524288; }

do_formal() {
  local jar="$TLA_JAR" expected="936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88" actual
  if [[ ! -f "$jar" ]]; then
    jar="${CACHE_ROOT}/tla/tla2tools-v1.7.4.jar"; mkdir -p "${CACHE_ROOT}/tla"
    [[ -f "$jar" ]] || curl -fsSL "https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar" -o "$jar"
  fi
  actual="$(sha256sum "$jar" | awk '{print tolower($1)}')"
  [[ "$actual" == "$expected" ]] || { echo "tla2tools.jar sha256 mismatch: $actual" >&2; return 1; }
  local pids=() cfg m tla_mod spec_sha workers jvm_flags=()
  for cfg in formal/*.cfg; do
    [[ -f "$cfg" ]] || continue
    m="$(basename "$cfg" .cfg)"
    [[ "$m" == *_Buggy ]] && continue
    tla_mod="$m" workers=2 jvm_flags=(-XX:+UseParallelGC -XX:TieredStopAtLevel=1)
    case "$m" in
      AgentLifecycle) spec_sha="$(tree_hash formal/AgentLifecycle.tla formal/AgentLifecycle.cfg formal/AgentLifecycle_Buggy.cfg apps/api/scripts/start.sh apps/api/src/events.rs .ci/run-ci.sh)" ;;
      AgentUpdater) spec_sha="$(tree_hash formal/AgentUpdater.tla formal/AgentUpdater.cfg formal/AgentUpdater_Buggy.cfg apps/api/src/updater apps/api/scripts/start.sh .ci/run-ci.sh)" ;;
      EsimDownload) spec_sha="$(tree_hash formal/EsimDownload.tla formal/EsimDownload.cfg formal/EsimDownload_Buggy.cfg crates/linklan-modem apps/api/src/modem apps/api/src/esim .ci/run-ci.sh)" ;;
      WanFailover|WanFailover_Tailscale|WanFailover_KillSwitch)
        tla_mod="WanFailover" workers=4 jvm_flags=(-XX:+UseParallelGC)
        spec_sha="$(tree_hash formal/WanFailover.tla "formal/${m}.cfg" "formal/${m}_Buggy.cfg" crates/linklan-net apps/api/src/net/wan apps/api/src/net_plane apps/api/src/net/tailscale.rs apps/api/src/net/tailscale_rules.rs apps/api/src/net/tailscale_daemon.rs apps/api/src/net/tailscale_netlink.rs .ci/run-ci.sh)" ;;
      RfAndSimAutonomy)
        workers=4 jvm_flags=(-XX:+UseParallelGC)
        spec_sha="$(tree_hash formal/RfAndSimAutonomy.tla formal/RfAndSimAutonomy.cfg formal/RfAndSimAutonomy_Buggy.cfg crates/linklan-modem apps/api/src/modem/rf_auto apps/api/src/modem/at_cmds.rs apps/api/src/modem/rild.rs apps/api/src/modem/mod.rs .ci/run-ci.sh)" ;;
      ControlsRemap) spec_sha="$(tree_hash formal/ControlsRemap.tla formal/ControlsRemap.cfg formal/ControlsRemap_Buggy.cfg crates/linklan-types/src/controls.rs apps/api/src/services/controls .ci/run-ci.sh)" ;;
      *)
        [[ -f "formal/${tla_mod}.tla" ]] || tla_mod="${m%%_*}"
        spec_sha="$(tree_hash "formal/${tla_mod}.tla" "formal/${m}.cfg" "formal/${m}_Buggy.cfg" .ci/run-ci.sh)" ;;
    esac
    if stamp_hit "formal_${m}" "$spec_sha"; then echo "[formal] CACHED ${m} (${spec_sha})"; continue; fi
    (
      mkdir -p "${RUN_TMP}/tla-${m}" "${RUN_TMP}/tla-${m}_Buggy"
      echo "[formal] Running ${m} (workers=${workers}, flags=${jvm_flags[*]})..."
      java "${jvm_flags[@]}" -Djava.io.tmpdir="${RUN_TMP}/tla-${m}" -cp "$jar" tlc2.TLC \
        -cleanup -nowarning -checkpoint 0 -workers "$workers" -metadir "${RUN_TMP}/tla-${m}" \
        -config "formal/${m}.cfg" "formal/${tla_mod}.tla" & local p_ok=$!
      (
        if java -XX:+UseParallelGC -XX:TieredStopAtLevel=1 -Djava.io.tmpdir="${RUN_TMP}/tla-${m}_Buggy" -cp "$jar" tlc2.TLC \
          -cleanup -nowarning -checkpoint 0 -workers 2 -metadir "${RUN_TMP}/tla-${m}_Buggy" \
          -config "formal/${m}_Buggy.cfg" "formal/${tla_mod}.tla"; then
          echo "ERROR: formal/${m}_Buggy.cfg passed unexpectedly!" >&2; exit 1
        fi
      ) & local p_bug=$!
      wait_pids "$p_ok" "$p_bug"
      [[ "$NO_CACHE" != "true" ]] && save_stamp "formal_${m}" "$spec_sha" || true
      echo "[formal] PASS ${m} (${spec_sha})"
    ) & pids+=($!)
  done
  (( ${#pids[@]} > 0 )) && wait_pids "${pids[@]}"
}

# --- 3. Cache / memoization & parallel fan-out at t=0.0s ---
PIDS=()
RUN_web=0 RUN_rust=0 RUN_cli=0 RUN_musl=0 RUN_boot_stub=0 RUN_lcd=0 RUN_formal=0 RUN_sim_full=0 RUN_ceiling=0

if (( NEED_web == 1 )); then
  if stamp_hit web "$SHA_web" && [[ -f "${WEB_DIST_CACHE}/index.html" ]]; then
    t_m0="$(now_ms)"; materialize_web_dist
    record_result web "pass" "$(($(now_ms) - t_m0))" "cached (${SHA_web})"
  else
    RUN_web=1
  fi
else
  record_result web "skip" "0" "unchanged"
  if (( NEED_musl == 1 || NEED_sim_full == 1 || NEED_ceiling == 1 )); then
    if [[ -n "$SHA_WEB_DIST" && -f "${WEB_DIST_CACHE}/index.html" ]]; then
      materialize_web_dist
    else
      (
        trap '[[ -f "${RUN_TMP}/web-dist.ready" ]] || touch "${RUN_TMP}/web-dist.failed"' EXIT
        ensure_web_node_modules && (cd apps/web && ./node_modules/.bin/vite build) && save_web_dist && touch "${RUN_TMP}/web-dist.ready"
      ) > "${RUN_TMP}/log.web-dist-warm" 2>&1 & PIDS+=($!)
    fi
  fi
fi

for s in rust cli musl boot_stub lcd formal sim_full ceiling; do
  need_var="NEED_${s}" sha_var="SHA_${s}"
  if (( ${!need_var} == 1 )); then
    if stamp_hit "$s" "${!sha_var}"; then record_result "$s" "pass" "0" "cached (${!sha_var})"
    else printf -v "RUN_${s}" 1; fi
  else
    record_result "$s" "skip" "0" "unchanged"
  fi
done
(( RUN_rust == 0 )) && touch "${RUN_TMP}/bins.ready" "${RUN_TMP}/rust.ready"
(( RUN_musl == 0 )) && touch "${RUN_TMP}/musl.ready"
(( RUN_boot_stub == 0 )) && touch "${RUN_TMP}/boot_stub.ready"
(( RUN_lcd == 0 )) && touch "${RUN_TMP}/lcd.ready"

for s in guard ios; do
  need_var="NEED_${s}"
  if (( ${!need_var} == 1 )); then run_scope "$s" "do_${s}" & PIDS+=($!)
  else record_result "$s" "skip" "0" "unselected"; fi
done
for s in web rust cli musl boot_stub lcd formal sim_full ceiling; do
  run_var="RUN_${s}" sha_var="SHA_${s}"
  (( ${!run_var} == 1 )) && { run_scope "$s" "do_${s}" "${!sha_var}" & PIDS+=($!); }
done

FAILED=0
(( ${#PIDS[@]} > 0 )) && { wait_pids "${PIDS[@]}" || FAILED=1; }
TOTAL_MS="$(( $(now_ms) - RUN_START_MS ))"

# --- 4. Logs + Markdown timing summary ---
[[ -f "${RUN_TMP}/log.web-dist-warm" ]] && { echo "::group::[web-dist-warm]"; cat "${RUN_TMP}/log.web-dist-warm"; echo "::endgroup::"; }
SUMMARY="### Open-Linklan CI Summary (${TOTAL_MS} ms total)\n\n| Scope | Status | Duration (ms) | Notes |\n|---|---|---:|---|\n"
for s in guard ios web rust cli musl boot_stub lcd formal sim_full ceiling; do
  IFS='|' read -r st ms note < "${RUN_TMP}/result.${s}"
  [[ -f "${RUN_TMP}/log.${s}" ]] && { echo "::group::[${s}] ${st} (${ms} ms)"; cat "${RUN_TMP}/log.${s}"; echo "::endgroup::"; }
  [[ "$st" == "fail" ]] && FAILED=1
  SUMMARY+="| \`${s}\` | ${st} | ${ms} | ${note} |\n"
done

printf '%b' "$SUMMARY"
[[ -n "${GITHUB_STEP_SUMMARY:-}" ]] && printf '%b' "$SUMMARY" >> "$GITHUB_STEP_SUMMARY"
exit "$FAILED"
