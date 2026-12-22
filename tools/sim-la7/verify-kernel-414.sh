#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
OUT_DIR="${REPO_ROOT}/.audit/verify/ceiling"
CACHE_DIR="${HOME}/.cache/open-linklan"
K414_DIR="${CACHE_DIR}/kernel-414"
KERNEL_IMAGE="${K414_DIR}/Image"
ROOTFS_DIR="${K414_DIR}/alpine-rootfs"
TARGET_MUSL="${CACHE_DIR}/target-aarch64-musl"
OEM_CONFIG_ARG="${OEM_CONFIG:-}"
OEM_CONFIG_EXPLICIT=0
SKIP_RUST_BUILD=0
AGENT_BIN_OVERRIDE=""
SIM_BIN_OVERRIDE=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) OUT_DIR="$2"; shift 2 ;;
        --cache-dir)
            CACHE_DIR="$2"
            K414_DIR="${CACHE_DIR}/kernel-414"
            KERNEL_IMAGE="${K414_DIR}/Image"
            ROOTFS_DIR="${K414_DIR}/alpine-rootfs"
            TARGET_MUSL="${CACHE_DIR}/target-aarch64-musl"
            shift 2
            ;;
        --oem-config) OEM_CONFIG_ARG="$2"; OEM_CONFIG_EXPLICIT=1; shift 2 ;;
        --skip-rust-build) SKIP_RUST_BUILD=1; shift ;;
        --agent-bin) AGENT_BIN_OVERRIDE="$2"; shift 2 ;;
        --sim-bin) SIM_BIN_OVERRIDE="$2"; shift 2 ;;
        *) echo "Usage: $0 [--out <dir>] [--cache-dir <dir>] [--oem-config <path|none>] [--skip-rust-build] [--agent-bin <path>] [--sim-bin <path>]" >&2; exit 2 ;;
    esac
done

resolve_oem_config() {
    if [[ "${OEM_CONFIG_ARG}" == "none" ]]; then
        printf ''
        return 0
    fi
    if [[ "${OEM_CONFIG_EXPLICIT}" -eq 1 ]]; then
        printf '%s' "${OEM_CONFIG_ARG}"
        return 0
    fi
    if [[ -n "${OEM_CONFIG_ARG}" && -s "${OEM_CONFIG_ARG}" ]]; then
        printf '%s' "${OEM_CONFIG_ARG}"
        return 0
    fi
    local candidates=(
        "${CACHE_DIR}/oem-private/kernel/config.gz"
        "${HOME}/.cache/open-linklan/oem-private/kernel/config.gz"
    )
    if [[ -n "${SUDO_USER:-}" ]]; then
        local sudo_home
        sudo_home="$(getent passwd "${SUDO_USER}" 2>/dev/null | cut -d: -f6 || true)"
        if [[ -n "${sudo_home}" ]]; then
            candidates+=("${sudo_home}/.cache/open-linklan/oem-private/kernel/config.gz")
        fi
    fi
    local c
    for c in "${candidates[@]}"; do
        if [[ -s "${c}" ]]; then
            printf '%s' "${c}"
            return 0
        fi
    done
    printf ''
}
OEM_CONFIG_PATH="$(resolve_oem_config)"

mkdir -p "${OUT_DIR}"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$HOME/.bun/bin:$PATH"

# 1. Ensure cached Linux 4.14.x ARM64 Image + Alpine rootfs exist
if [[ ! -s "${KERNEL_IMAGE}" || ! -x "${ROOTFS_DIR}/sbin/iptables-legacy" || ! -d "${ROOTFS_DIR}/usr/lib/xtables" ]]; then
    BUILD_ARGS=(--cache-dir "${K414_DIR}")
    if [[ "${OEM_CONFIG_EXPLICIT}" -eq 1 ]]; then
        BUILD_ARGS+=(--oem-config "${OEM_CONFIG_ARG}")
    elif [[ -n "${OEM_CONFIG_PATH}" ]]; then
        BUILD_ARGS+=(--oem-config "${OEM_CONFIG_PATH}")
    fi
    bash "${SCRIPT_DIR}/build-kernel-414.sh" "${BUILD_ARGS[@]}"
fi

# 2. Ensure aarch64-musl linklan-agent + sim-la7 exist
AGENT_BIN="${AGENT_BIN_OVERRIDE:-${TARGET_MUSL}/aarch64-unknown-linux-musl/release-ci/linklan-agent}"
SIM_BIN="${SIM_BIN_OVERRIDE:-${TARGET_MUSL}/aarch64-unknown-linux-musl/release-ci/sim-la7}"
if [[ "${SKIP_RUST_BUILD}" -eq 0 ]]; then
    if [[ ! -f "${REPO_ROOT}/apps/web/dist/index.html" ]]; then
        (cd "${REPO_ROOT}/apps/web" && bun install --frozen-lockfile --prefer-offline && bun run build)
    fi
    echo "[kernel-414] Building static aarch64-musl linklan-agent and sim-la7..."
    CARGO_TARGET_DIR="${TARGET_MUSL}" \
        cargo zigbuild --manifest-path "${REPO_ROOT}/Cargo.toml" \
        --target aarch64-unknown-linux-musl --profile release-ci --bin linklan-agent --bin sim-la7
elif [[ ! -x "${AGENT_BIN}" || ! -x "${SIM_BIN}" ]]; then
    echo "[kernel-414] ERROR: --skip-rust-build set but binaries missing (agent=${AGENT_BIN}, sim=${SIM_BIN})" >&2
    exit 1
fi

AS_ROOT=()
if [[ "${EUID}" -ne 0 ]]; then
    if sudo -n true 2>/dev/null; then
        AS_ROOT=(sudo -n)
    fi
fi

# 3. Pack ephemeral initramfs overlay (concatenated with cached Alpine base cpio.gz)
mkdir -p "${CACHE_DIR}"
WORK_DIR="$(mktemp -d "${CACHE_DIR}/k414-work.XXXXXX")"
trap '"${AS_ROOT[@]}" rm -rf "${WORK_DIR}"' EXIT

BASE_CPIO="${K414_DIR}/alpine-rootfs.cpio.gz"
USE_CONCAT_INITRD=0
if [[ -s "${BASE_CPIO}" && "${BASE_CPIO}" -nt "${ROOTFS_DIR}" ]]; then
    USE_CONCAT_INITRD=1
elif [[ -w "${K414_DIR}" ]] || [[ "${#AS_ROOT[@]}" -gt 0 ]]; then
    echo "[kernel-414] Caching base Alpine initramfs (${BASE_CPIO})..."
    BASE_TMP="${K414_DIR}/.alpine-rootfs.cpio.gz.tmp.$$"
    if (cd "${ROOTFS_DIR}" && "${AS_ROOT[@]}" find . -print0 | "${AS_ROOT[@]}" cpio --null -o --format=newc 2>/dev/null | gzip -1 | "${AS_ROOT[@]}" tee "${BASE_TMP}" >/dev/null) && "${AS_ROOT[@]}" mv -f "${BASE_TMP}" "${BASE_CPIO}"; then
        USE_CONCAT_INITRD=1
    else
        "${AS_ROOT[@]}" rm -f "${BASE_TMP}" 2>/dev/null || true
    fi
fi

STAGE="${WORK_DIR}/initramfs"
if [[ "${USE_CONCAT_INITRD}" -eq 1 ]]; then
    mkdir -p "${STAGE}/opt/linklan/slots/a" "${STAGE}/opt/linklan/slots/b" "${STAGE}/opt/linklan/state" \
        "${STAGE}/opt/linklan/scripts" "${STAGE}/proc" "${STAGE}/sys" "${STAGE}/dev" "${STAGE}/tmp" "${STAGE}/run"
    cp -f "${AGENT_BIN}" "${STAGE}/opt/linklan/slots/a/linklan-agent"
    cp -f "${SIM_BIN}" "${STAGE}/opt/linklan/sim-la7"
    cp -f "${REPO_ROOT}/apps/api/scripts/start.sh" "${STAGE}/opt/linklan/scripts/start.sh"
    cp -f "${REPO_ROOT}/apps/api/scripts/uninstall.sh" "${STAGE}/opt/linklan/scripts/uninstall.sh"
    chmod 0755 "${STAGE}/opt/linklan/slots/a/linklan-agent" "${STAGE}/opt/linklan/sim-la7" "${STAGE}/opt/linklan/scripts/start.sh" "${STAGE}/opt/linklan/scripts/uninstall.sh"
else
    "${AS_ROOT[@]}" cp -a "${ROOTFS_DIR}" "${STAGE}"
    "${AS_ROOT[@]}" mkdir -p "${STAGE}/opt/linklan/slots/a" "${STAGE}/opt/linklan/slots/b" "${STAGE}/opt/linklan/state" \
        "${STAGE}/opt/linklan/scripts" "${STAGE}/proc" "${STAGE}/sys" "${STAGE}/dev" "${STAGE}/tmp" "${STAGE}/run"
    "${AS_ROOT[@]}" cp -f "${AGENT_BIN}" "${STAGE}/opt/linklan/slots/a/linklan-agent"
    "${AS_ROOT[@]}" cp -f "${SIM_BIN}" "${STAGE}/opt/linklan/sim-la7"
    "${AS_ROOT[@]}" cp -f "${REPO_ROOT}/apps/api/scripts/start.sh" "${STAGE}/opt/linklan/scripts/start.sh"
    "${AS_ROOT[@]}" cp -f "${REPO_ROOT}/apps/api/scripts/uninstall.sh" "${STAGE}/opt/linklan/scripts/uninstall.sh"
    "${AS_ROOT[@]}" chmod 0755 "${STAGE}/opt/linklan/slots/a/linklan-agent" "${STAGE}/opt/linklan/sim-la7" "${STAGE}/opt/linklan/scripts/start.sh" "${STAGE}/opt/linklan/scripts/uninstall.sh"
fi

# Cache tiny static ARM64 entropy seeder so Linux 4.14.186 CRNG initializes immediately under QEMU TCG
SEED_RNG_CACHE="${K414_DIR}/seed-rng"
if [[ -x "${SEED_RNG_CACHE}" ]]; then
    cp -f "${SEED_RNG_CACHE}" "${WORK_DIR}/seed-rng"
else
    cat >"${WORK_DIR}/seed-rng.c" <<'CEOF'
#include <fcntl.h>
#include <stdint.h>
#include <sys/ioctl.h>
#include <unistd.h>
#ifndef RNDADDENTROPY
#define RNDADDENTROPY 0x40085203
#endif
int main(void) {
    int src = open("/opt/linklan/seed.bin", O_RDONLY);
    int dst = open("/dev/urandom", O_WRONLY);
    if (src < 0 || dst < 0) return 1;
    struct { int entropy_count; int buf_size; uint8_t buf[512]; } ent;
    ssize_t n = read(src, ent.buf, sizeof(ent.buf));
    if (n <= 0) return 2;
    ent.entropy_count = (int)(n * 8);
    ent.buf_size = (int)n;
    if (ioctl(dst, RNDADDENTROPY, &ent) < 0) return 3;
    return 0;
}
CEOF
    if command -v zig >/dev/null 2>&1; then
        zig cc -target aarch64-linux-musl -static -O2 -o "${WORK_DIR}/seed-rng" "${WORK_DIR}/seed-rng.c"
    else
        aarch64-linux-gnu-gcc -static -O2 -o "${WORK_DIR}/seed-rng" "${WORK_DIR}/seed-rng.c"
    fi
    if [[ -w "${K414_DIR}" ]] || [[ "${#AS_ROOT[@]}" -gt 0 ]]; then
        "${AS_ROOT[@]}" install -m 0755 "${WORK_DIR}/seed-rng" "${SEED_RNG_CACHE}.tmp.$$" 2>/dev/null \
            && "${AS_ROOT[@]}" mv -f "${SEED_RNG_CACHE}.tmp.$$" "${SEED_RNG_CACHE}" 2>/dev/null || true
    fi
fi
head -c 512 /dev/urandom > "${WORK_DIR}/seed.bin"
if [[ "${USE_CONCAT_INITRD}" -eq 1 ]]; then
    install -m 0755 "${WORK_DIR}/seed-rng" "${STAGE}/opt/linklan/seed-rng"
    install -m 0644 "${WORK_DIR}/seed.bin" "${STAGE}/opt/linklan/seed.bin"
else
    "${AS_ROOT[@]}" install -m 0755 "${WORK_DIR}/seed-rng" "${STAGE}/opt/linklan/seed-rng"
    "${AS_ROOT[@]}" install -m 0644 "${WORK_DIR}/seed.bin" "${STAGE}/opt/linklan/seed.bin"
fi

"${AS_ROOT[@]}" tee "${STAGE}/init" >/dev/null <<'EOF'
#!/bin/sh
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
mount -t tmpfs tmpfs /tmp
mount -t tmpfs tmpfs /run
mkdir -p /dev/pts /dev/shm /etc/iproute2 /tmp/sim/data/slots/a /tmp/sim/data/slots/b /tmp/sim/data/state /tmp/sim/real-bin /tmp/sim/shims-bin /tmp/sim/hostapd-ctrl
mount -t devpts devpts /dev/pts

fail() {
    echo "--- diag ---"
    /opt/linklan/sim-la7 --help >/tmp/sim-help.log 2>&1; echo "SIM_HELP_RC=$?"
    cat /tmp/sim-help.log 2>/dev/null | head -n 5 || true
    ps 2>/dev/null || true
    cat /proc/sys/kernel/random/entropy_avail 2>/dev/null || true
    curl -sS -v http://127.0.0.1:19091/_sim/health 2>&1 | head -n 10 || true
    ls -la /tmp/sim/ 2>/dev/null || true
    echo "--- /tmp/sim.log ---"
    cat /tmp/sim.log 2>/dev/null || true
    echo "--- /tmp/agent.log ---"
    cat /tmp/agent.log 2>/dev/null || true
    echo "K414_JSON:{\"ok\":false,\"error\":\"$1\"}"
    sync
    poweroff -f
}

# Seed Linux 4.14.186 CRNG before any getrandom() callers (sim-la7 / linklan-agent TLS & Ed25519)
/opt/linklan/seed-rng || fail "seed-rng failed"

UNAME_RM="$(uname -rm)"
case "$UNAME_RM" in
    4.14.*aarch64*) ;;
    *) fail "unexpected kernel: $UNAME_RM" ;;
esac

# Negative kernel constraint check: CONFIG_IP6_NF_NAT MUST be absent on real 4.14 kernel
ip6tables-legacy -t nat -L >/tmp/ip6nat.err 2>&1
IP6_NAT_RC=$?
[ "$IP6_NAT_RC" -ne 0 ] || fail "ip6tables -t nat unexpectedly succeeded on 4.14 kernel"

# Check nftables absence
NFT_PRESENT=0
if [ -e /proc/net/nf_tables ] || [ -d /sys/module/nf_tables ]; then
    NFT_PRESENT=1
fi
[ "$NFT_PRESENT" -eq 0 ] || fail "nf_tables unexpectedly present on 4.14 kernel"

# Live /proc/config.gz verification (baseline positive + negative constraints)
CONFIG_GZ_PRESENT=0
CORE_FLAGS_OK=1
NEG_CONSTRAINTS_OK=1
WIREGUARD_CFG="absent"
if [ -r /proc/config.gz ]; then
    CONFIG_GZ_PRESENT=1
    gzip -dc /proc/config.gz >/tmp/guest-config.txt || fail "failed to decompress /proc/config.gz"
    for sym in \
        CONFIG_NETFILTER CONFIG_NF_CONNTRACK CONFIG_NF_NAT CONFIG_NF_NAT_IPV4 \
        CONFIG_IP_NF_IPTABLES CONFIG_IP6_NF_IPTABLES CONFIG_IP6_NF_MATCH_RPFILTER \
        CONFIG_NETFILTER_XT_TARGET_REDIRECT CONFIG_IP_NF_TARGET_MASQUERADE \
        CONFIG_NF_NAT_MASQUERADE_IPV4 \
        CONFIG_CGROUPS CONFIG_NAMESPACES CONFIG_NET_NS CONFIG_TUN CONFIG_VETH \
        CONFIG_BRIDGE CONFIG_IPV6 CONFIG_UNIX CONFIG_IP_ADVANCED_ROUTER \
        CONFIG_IP_MULTIPLE_TABLES CONFIG_IPV6_MULTIPLE_TABLES; do
        if ! grep -q "^${sym}=y$" /tmp/guest-config.txt; then
            echo "MISSING_CORE_FLAG=${sym}"
            CORE_FLAGS_OK=0
        fi
    done
    for neg in \
        CONFIG_IP6_NF_NAT CONFIG_NF_TABLES CONFIG_IP6_NF_TARGET_MASQUERADE \
        CONFIG_NF_NAT_IPV6 CONFIG_NF_NAT_MASQUERADE_IPV6; do
        if grep -qE "^${neg}=[ym]$" /tmp/guest-config.txt; then
            echo "LEAKED_NEG_FLAG=${neg}"
            NEG_CONSTRAINTS_OK=0
        fi
    done
    if grep -q '^CONFIG_WIREGUARD=' /tmp/guest-config.txt; then
        WIREGUARD_CFG="$(grep '^CONFIG_WIREGUARD=' /tmp/guest-config.txt | head -n1 | cut -d= -f2)"
    fi
    echo "K414_CONFIG_BEGIN"
    grep -E '^#? ?CONFIG_(NET|NETWORK_|NF_|IP_NF_|IP6_NF_|NETFILTER_|CGROUP|NAMESPACES|NET_NS|PID_NS|IPC_NS|UTS_NS|USER_NS|TUN|VETH|BRIDGE|VLAN_8021Q|IPV6|UNIX|WIREGUARD|BPF_SYSCALL|CRYPTO_CURVE25519)' /tmp/guest-config.txt || true
    echo "K414_CONFIG_END"
else
    fail "/proc/config.gz is missing"
fi
[ "$CORE_FLAGS_OK" -eq 1 ] || fail "one or more core router CONFIG_ flags missing"
[ "$NEG_CONSTRAINTS_OK" -eq 1 ] || fail "negative kernel constraint violated in /proc/config.gz"

# Bring up lo + Android-style veth topology (ap0, ccmni1, tailscale0)
ip link set lo up
ip link add ap0 type veth peer name ap0-peer
ip link add ccmni1 type veth peer name ccmni1-peer
ip link add tailscale0 type veth peer name ts-peer
ip link set ap0 up
ip link set ap0-peer up
ip link set ccmni1 up
ip link set ccmni1-peer up
ip link set tailscale0 up
ip link set ts-peer up
ip addr add 192.168.43.1/24 dev ap0
ip addr add 10.200.1.2/30 dev ccmni1
ip addr add 100.64.99.2/30 dev tailscale0
ip -6 addr add fd43::1/64 dev ap0 nodad
ip -6 addr add fd01::2/64 dev ccmni1 nodad

cat >/etc/iproute2/rt_tables <<'RT'
255 local
254 main
253 default
0 unspec
1001 ccmni1
1002 wlan0
RT
ip -4 route add default via 10.200.1.1 dev ccmni1 table ccmni1
ip -6 route add default via fd01::1 dev ccmni1 table ccmni1
ip -4 rule add pref 18000 iif ap0 lookup ccmni1
ip -4 rule add pref 22000 fwmark 0x0/0xffff iif lo lookup ccmni1
ip -6 rule add pref 22000 fwmark 0x0/0xffff iif lo lookup ccmni1
iptables-legacy -N tetherctrl_FORWARD
iptables-legacy -A FORWARD -j tetherctrl_FORWARD
iptables-legacy -t nat -N tetherctrl_nat_POSTROUTING
iptables-legacy -t nat -A POSTROUTING -j tetherctrl_nat_POSTROUTING

# Install sim-la7 shims in separate dir, real kernel tools in real-bin (zero symlinks)
DATA_DIR="/tmp/sim/data"
cp -f /opt/linklan/slots/a/linklan-agent "$DATA_DIR/slots/a/linklan-agent"
chmod 0755 "$DATA_DIR/slots/a/linklan-agent"
printf 'a' > "$DATA_DIR/state/active_slot"

SHIM_BIN="/tmp/sim/shims-bin"
REAL_BIN="/tmp/sim/real-bin"
SHIM_STATE="/tmp/sim/shims.json"
SYSFS_ROOT="/tmp/sim/sysfs"
RILD_SOCK="/tmp/sim/rild-atci.sock"
DNSMASQ_LEASES="/tmp/sim/dnsmasq.leases"
SOFTAP_XML="/tmp/sim/WifiConfigStoreSoftAp.xml"
CA_DER="/tmp/sim/smdp-ca.der"
OTA_PUBKEY="/tmp/sim/ota-pubkey.hex"

/opt/linklan/sim-la7 android-shims init --bin-dir "$SHIM_BIN" --state-file "$SHIM_STATE" --reset >/dev/null || fail "shims init failed"
IPT_BIN="$(command -v iptables-legacy)"
IPT6_BIN="$(command -v ip6tables-legacy)"
IP_BIN="$(command -v ip)"
TC_BIN="$(command -v tc)"
printf '#!/bin/sh\nexec %s "$@"\n' "$IP_BIN" > "$REAL_BIN/ip"
printf '#!/bin/sh\nexec %s "$@"\n' "$TC_BIN" > "$REAL_BIN/tc"
printf '#!/bin/sh\nexec %s "$@"\n' "$IPT_BIN" > "$REAL_BIN/iptables"
printf '#!/bin/sh\nexec %s "$@"\n' "$IPT6_BIN" > "$REAL_BIN/ip6tables"
for tool in settings pm dumpsys getprop setprop am cmd hostapd_cli tailscaled ndc input; do
    printf '#!/bin/sh\nexec %s/%s "$@"\n' "$SHIM_BIN" "$tool" > "$REAL_BIN/$tool"
done
chmod 0755 "$REAL_BIN"/*

RUST_LOG=info SIM_LA7_STATE_FILE="$SHIM_STATE" SIM_LA7_SYSFS_ROOT="$SYSFS_ROOT" SIM_LA7_SOFTAP_XML="$SOFTAP_XML" \
/opt/linklan/sim-la7 serve \
    --control-listen 127.0.0.1:19091 \
    --rild-socket "$RILD_SOCK" \
    --sysfs-root "$SYSFS_ROOT" \
    --bin-dir "$SHIM_BIN" \
    --state-file "$SHIM_STATE" \
    --dnsmasq-leases "$DNSMASQ_LEASES" \
    --softap-xml "$SOFTAP_XML" \
    --hostapd-ctrl-dir /tmp/sim/hostapd-ctrl \
    --smdp-listen 127.0.0.1:19443 \
    --ca-der-out "$CA_DER" \
    --ota-listen 127.0.0.1:19092 \
    --pubkey-out "$OTA_PUBKEY" \
    --ota-behavior valid \
    --agent-url http://127.0.0.1:9090 \
    --data-dir "$DATA_DIR" \
    --sim-slot 1 \
    --tick-ms 100 >/tmp/sim.log 2>&1 &

i=0
while [ "$i" -lt 300 ]; do
    if curl -sf http://127.0.0.1:19091/_sim/health >/dev/null 2>&1 && [ -S "$RILD_SOCK" ] && [ -f "$CA_DER" ] && [ -f "$OTA_PUBKEY" ]; then
        break
    fi
    i=$((i + 1))
    sleep 0.1
done
curl -sf http://127.0.0.1:19091/_sim/health >/dev/null 2>&1 || fail "sim-la7 serve failed to start"

export PATH="$REAL_BIN:$PATH"
export SIM_LA7_STATE_FILE="$SHIM_STATE"
export SIM_LA7_SYSFS_ROOT="$SYSFS_ROOT"
export SIM_LA7_SOFTAP_XML="$SOFTAP_XML"
export LINKLAN_FAST_SYNC=1
export LINKLAN_DNSMASQ_LEASES="$DNSMASQ_LEASES"
export LINKLAN_SOFTAP_XML="$SOFTAP_XML"
export LINKLAN_HOSTAPD_CTRL_DIR=/tmp/sim/hostapd-ctrl

sh /opt/linklan/scripts/start.sh \
    --data-dir "$DATA_DIR" \
    --bin-dir "$REAL_BIN" \
    --sysfs-root "$SYSFS_ROOT" \
    --rild-socket "$RILD_SOCK" \
    --listen 127.0.0.1:9090 \
    --smdp-url https://127.0.0.1:19443 \
    --ca-der "$CA_DER" \
    --ota-url http://127.0.0.1:19092 \
    --ota-pubkey "$(cat "$OTA_PUBKEY")" \
    --doh-listen 0.0.0.0:5353 \
    --allow-lan-hosts >/tmp/agent.log 2>&1 &

i=0
while [ "$i" -lt 400 ]; do
    if [ -s "$DATA_DIR/lcd.token" ] && curl -sf -H "Authorization: Bearer $(cat "$DATA_DIR/lcd.token")" http://127.0.0.1:9090/api/health >/dev/null 2>&1; then
        break
    fi
    i=$((i + 1))
    sleep 0.1
done
[ -s "$DATA_DIR/lcd.token" ] && curl -sf -H "Authorization: Bearer $(cat "$DATA_DIR/lcd.token")" http://127.0.0.1:9090/api/health >/dev/null 2>&1 || fail "linklan-agent failed to start"

curl -sf -c /tmp/cj -X POST http://127.0.0.1:9090/api/auth/setup \
    -H 'Content-Type: application/json' -d '{"password":"TestAdminPass123!"}' >/dev/null || fail "auth setup failed"
curl -sf -b /tmp/cj -c /tmp/cj -X POST http://127.0.0.1:9090/api/auth/login \
    -H 'Content-Type: application/json' -d '{"password":"TestAdminPass123!"}' >/dev/null || fail "auth login failed"
TOKEN="$(curl -sf -b /tmp/cj -X POST http://127.0.0.1:9090/api/auth/tokens \
    -H 'Origin: http://127.0.0.1:9090' -H 'Content-Type: application/json' \
    -d '{"label":"k414"}' | jq -r '.token')"
[ -n "$TOKEN" ] && [ "$TOKEN" != "null" ] || fail "token issuance failed"
AUTH="Authorization: Bearer $TOKEN"

# SSE check (exit immediately upon receiving first Telemetry event instead of waiting full 4s timeout)
timeout 4 sh -c "curl -sN -H '$AUTH' http://127.0.0.1:9090/api/events | awk '/event: Telemetry/{print; exit}'" > /tmp/sse.txt || true
SSE_OK=0
grep -q "event: Telemetry" /tmp/sse.txt && SSE_OK=1
[ "$SSE_OK" -eq 1 ] || fail "missing Telemetry SSE event"

# Enable Tailscale IPv6 leak rules (must use ip6tables-legacy filter table only!)
curl -sf -H "$AUTH" -X PUT http://127.0.0.1:9090/api/services/tailscale \
    -H 'Content-Type: application/json' \
    -d '{"enabled":true,"exit_node_enabled":false,"advertise_routes":[],"ipv6_leak_protection":true}' >/dev/null || fail "tailscale PUT failed"
ip6tables-legacy -S FORWARD | grep -q "ccmni1 -j DROP" || fail "missing ip6tables DROP rule on 4.14"

# Enable DoH (must install real iptables-legacy nat PREROUTING REDIRECT!)
curl -sf -H "$AUTH" -X PUT http://127.0.0.1:9090/api/services/doh \
    -H 'Content-Type: application/json' -d '{"enabled":true,"provider":"cloudflare"}' >/dev/null || fail "doh PUT failed"
iptables-legacy -t nat -S PREROUTING | grep -q "REDIRECT --to-ports 5353" || fail "missing DoH REDIRECT on 4.14"

# SGP.22 eSIM download over virtual-euicc + mock-smdp
curl -sf -H "$AUTH" -H 'Idempotency-Key: k414-esim-0001' -X POST http://127.0.0.1:9090/api/esim/download \
    -H 'Content-Type: application/json' -d '{"activation_code":"LPA:1$smdp.sim-la7.local$TEST-MATCH-01"}' >/dev/null || fail "esim download POST failed"
ESIM_OK=0
i=0
while [ "$i" -lt 80 ]; do
    if curl -sf -H "$AUTH" http://127.0.0.1:9090/api/esim/euicc | jq -e '.single_flight_locked == false' >/dev/null 2>&1; then
        ESIM_OK=1
        break
    fi
    i=$((i + 1))
    sleep 0.1
done
[ "$ESIM_OK" -eq 1 ] || fail "esim download did not settle"

# Measure TRUE native ARM64 VmRSS on real Linux 4.14 kernel
AGENT_PID="$(cat "$DATA_DIR/state/agent.pid")"
RSS_KB="$(awk '/^VmRSS:/ {print $2}' "/proc/${AGENT_PID}/status")"
FD_COUNT="$(ls -1 "/proc/${AGENT_PID}/fd" | wc -l | tr -d ' ')"
RSS_OK=0
[ -n "$RSS_KB" ] && [ "$RSS_KB" -le 24576 ] && RSS_OK=1

K414_OK=0
[ "$RSS_OK" -eq 1 ] && [ "$CONFIG_GZ_PRESENT" -eq 1 ] && [ "$CORE_FLAGS_OK" -eq 1 ] && [ "$NEG_CONSTRAINTS_OK" -eq 1 ] && K414_OK=1
echo "K414_JSON:{\"ok\":$([ "$K414_OK" -eq 1 ] && echo true || echo false),\"uname\":\"${UNAME_RM}\",\"ip6_nat_rc\":${IP6_NAT_RC},\"nft_present\":${NFT_PRESENT},\"config_gz_present\":${CONFIG_GZ_PRESENT},\"core_flags_ok\":${CORE_FLAGS_OK},\"neg_constraints_ok\":${NEG_CONSTRAINTS_OK},\"wireguard_cfg\":\"${WIREGUARD_CFG}\",\"sse_ok\":${SSE_OK},\"esim_ok\":${ESIM_OK},\"arm64_rss_kb\":${RSS_KB},\"fd_count\":${FD_COUNT},\"rss_cap_kb\":24576}"
sync
poweroff -f
EOF
"${AS_ROOT[@]}" chmod 0755 "${STAGE}/init"

INITRD="${WORK_DIR}/initramfs.cpio.gz"
echo "[kernel-414] Packing initramfs..."
if [[ "${USE_CONCAT_INITRD}" -eq 1 ]]; then
    OVERLAY_CPIO="${WORK_DIR}/overlay.cpio.gz"
    (cd "${STAGE}" && find . -print0 | cpio --null -o --format=newc --owner=0:0 2>/dev/null | gzip -1 >"${OVERLAY_CPIO}")
    cat "${BASE_CPIO}" "${OVERLAY_CPIO}" >"${INITRD}"
else
    (cd "${STAGE}" && "${AS_ROOT[@]}" find . -print0 | "${AS_ROOT[@]}" cpio --null -ov --format=newc 2>/dev/null | gzip -1 >"${INITRD}")
fi

CONSOLE_LOG="${OUT_DIR}/kernel414-console.log"
echo "[kernel-414] Booting qemu-system-aarch64 with real Linux $(cat "${K414_DIR}/built_version.txt")..."
timeout 180 qemu-system-aarch64 \
    -M virt -cpu cortex-a53 -smp 2 -m 512 \
    -nic none \
    -object rng-random,filename=/dev/urandom,id=rng0 \
    -device virtio-rng-device,rng=rng0 \
    -nographic -no-reboot \
    -kernel "${KERNEL_IMAGE}" \
    -initrd "${INITRD}" \
    -append "console=ttyAMA0 quiet panic=1" \
    >"${CONSOLE_LOG}" 2>&1 || true

LINE="$(grep '^K414_JSON:' "${CONSOLE_LOG}" | tail -n1 || true)"
if [[ -z "${LINE}" ]]; then
    echo "[kernel-414] No K414_JSON marker found in console log! Tail:" >&2
    tail -n 40 "${CONSOLE_LOG}" >&2
    exit 1
fi
JSON_BODY="${LINE#K414_JSON:}"
python3 - "${JSON_BODY}" "${CONSOLE_LOG}" "${OUT_DIR}/kernel414-report.json" "${OUT_DIR}/kernel414-guest-config.txt" "${OEM_CONFIG_PATH}" "${K414_DIR}/oem-merge-summary.json" <<'PY'
import gzip, json, pathlib, sys, time

json_body, console_log, report_path, guest_cfg_out, oem_cfg_path, merge_summary_path = sys.argv[1:7]
data = json.loads(json_body)

def parse_cfg(text):
    d = {}
    for raw in text.splitlines():
        line = raw.strip()
        if line.startswith("CONFIG_") and "=" in line:
            k, v = line.split("=", 1)
            d[k] = v
        elif line.startswith("# CONFIG_") and line.endswith(" is not set"):
            k = line[2:].split(" ", 1)[0]
            d[k] = "n"
    return d

# Extract live guest /proc/config.gz router-critical lines from console log.
guest_lines = []
inside = False
for raw in pathlib.Path(console_log).read_text("utf-8", "replace").splitlines():
    line = raw.strip()
    if line == "K414_CONFIG_BEGIN":
        inside = True
        guest_lines = []
        continue
    if line == "K414_CONFIG_END":
        inside = False
        continue
    if inside:
        guest_lines.append(line)

pathlib.Path(guest_cfg_out).write_text("\n".join(guest_lines) + "\n", encoding="utf-8")
guest = parse_cfg("\n".join(guest_lines))

neg_keys = [
    "CONFIG_IP6_NF_NAT",
    "CONFIG_NF_TABLES",
    "CONFIG_IP6_NF_TARGET_MASQUERADE",
    "CONFIG_NF_NAT_IPV6",
    "CONFIG_NF_NAT_MASQUERADE_IPV6",
]
neg_status = {k: guest.get(k, "absent") for k in neg_keys}

parity = {
    "checked": False,
    "oem_config_present": bool(oem_cfg_path and pathlib.Path(oem_cfg_path).is_file()),
    "negative_constraints": neg_status,
    "wireguard_guest": guest.get("CONFIG_WIREGUARD", "absent"),
}

summary_obj = {}
sp = pathlib.Path(merge_summary_path)
if sp.is_file():
    summary_obj = json.loads(sp.read_text("utf-8"))

if parity["oem_config_present"] and summary_obj.get("oem_config_applied"):
    raw = pathlib.Path(oem_cfg_path).read_bytes()
    oem_text = gzip.decompress(raw).decode("utf-8", "replace") if raw[:2] == b"\x1f\x8b" else raw.decode("utf-8", "replace")
    oem = parse_cfg(oem_text)

    # Check router-critical flags against live guest /proc/config.gz.
    key_flags = [
        "CONFIG_NETFILTER",
        "CONFIG_NF_CONNTRACK",
        "CONFIG_NF_CONNTRACK_IPV4",
        "CONFIG_NF_CONNTRACK_IPV6",
        "CONFIG_NF_NAT",
        "CONFIG_NF_NAT_IPV4",
        "CONFIG_IP_NF_IPTABLES",
        "CONFIG_IP_NF_FILTER",
        "CONFIG_IP_NF_NAT",
        "CONFIG_IP_NF_TARGET_MASQUERADE",
        "CONFIG_IP_NF_TARGET_REDIRECT",
        "CONFIG_IP_NF_ARPTABLES",
        "CONFIG_IP6_NF_IPTABLES",
        "CONFIG_IP6_NF_FILTER",
        "CONFIG_IP6_NF_MANGLE",
        "CONFIG_IP6_NF_RAW",
        "CONFIG_IP6_NF_MATCH_RPFILTER",
        "CONFIG_NETFILTER_NETLINK",
        "CONFIG_NETFILTER_NETLINK_LOG",
        "CONFIG_NETFILTER_NETLINK_QUEUE",
        "CONFIG_NF_CT_NETLINK",
        "CONFIG_NETFILTER_XT_MATCH_CONNTRACK",
        "CONFIG_NETFILTER_XT_MATCH_LIMIT",
        "CONFIG_NETFILTER_XT_MATCH_OWNER",
        "CONFIG_NETFILTER_XT_MATCH_QUOTA",
        "CONFIG_NETFILTER_XT_MATCH_U32",
        "CONFIG_NETFILTER_XT_TARGET_TPROXY",
        "CONFIG_NET_SCHED",
        "CONFIG_NET_SCH_HTB",
        "CONFIG_NET_SCH_INGRESS",
        "CONFIG_NET_CLS_U32",
        "CONFIG_NET_CLS_BPF",
        "CONFIG_CGROUPS",
        "CONFIG_CGROUP_BPF",
        "CONFIG_CGROUP_FREEZER",
        "CONFIG_NAMESPACES",
        "CONFIG_NET_NS",
        "CONFIG_PID_NS",
        "CONFIG_UTS_NS",
        "CONFIG_USER_NS",
        "CONFIG_TUN",
        "CONFIG_VETH",
        "CONFIG_BRIDGE",
        "CONFIG_VLAN_8021Q",
        "CONFIG_IPV6",
        "CONFIG_IPV6_ROUTER_PREF",
        "CONFIG_IPV6_TUNNEL",
        "CONFIG_UNIX",
        "CONFIG_IP6_NF_NAT",
        "CONFIG_NF_TABLES",
        "CONFIG_IP6_NF_TARGET_MASQUERADE",
        "CONFIG_NF_NAT_IPV6",
        "CONFIG_WIREGUARD",
    ]
    matched = 0
    mismatches = []
    for k in key_flags:
        ov = oem.get(k, "absent")
        gv = guest.get(k, "absent")
        # Treat OEM 'n' and guest 'absent' as equivalent for disabled/unselected symbols.
        norm_o = "n" if ov in ("n", "absent") else ov
        norm_g = "n" if gv in ("n", "absent") else gv
        if norm_o == norm_g or (ov == "m" and gv == "y"):
            matched += 1
        else:
            mismatches.append({"symbol": k, "oem": ov, "guest": gv})

    # Verify all applied_enable symbols from merge summary survived into running guest kernel.
    dropped = set(s.split(":", 1)[0] for s in summary_obj.get("post_olddefconfig_dropped", []))
    applied_missing = []
    for entry in summary_obj.get("applied_enable", []):
        k, wanted = (entry.split("=", 1) if "=" in entry else (entry, "y"))
        if k in dropped:
            continue
        if guest.get(k) != wanted:
            applied_missing.append({"symbol": k, "wanted": wanted, "guest": guest.get(k, "absent")})

    parity.update({
        "checked": True,
        "oem_kernel_banner": summary_obj.get("oem_kernel_banner"),
        "key_flags_matched": matched,
        "key_flags_total": len(key_flags),
        "key_flag_mismatches": mismatches,
        "applied_enable_missing_in_guest": applied_missing,
        "out_of_tree_excluded": summary_obj.get("excluded_out_of_tree", []),
        "post_olddefconfig_dropped": summary_obj.get("post_olddefconfig_dropped", []),
        "wireguard_status": summary_obj.get("wireguard_status"),
    })
    if mismatches or applied_missing:
        data["ok"] = False

report = {
    "tier": "kernel414",
    "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    **data,
    "oem_parity": parity,
}
with open(report_path, "w", encoding="utf-8") as f:
    json.dump(report, f, indent=2)
print(json.dumps(report, indent=2))
if not report.get("ok"):
    tail_lines = pathlib.Path(console_log).read_text("utf-8", "replace").splitlines()[-60:]
    sys.stderr.write("--- kernel414-console.log tail ---\n" + "\n".join(tail_lines) + "\n")
    raise SystemExit(1)
PY
