#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
OUT_DIR="${REPO_ROOT}/.audit/verify/ceiling"
SKIP_BUILD=0
REQUIRE_HWSIM="${CI_REQUIRE_HWSIM:-0}"
REQUIRE_WG="${CI_REQUIRE_WG:-0}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) OUT_DIR="$2"; shift 2 ;;
        --skip-build) SKIP_BUILD=1; shift ;;
        --require-hwsim) REQUIRE_HWSIM=1; shift ;;
        --require-wg) REQUIRE_WG=1; shift ;;
        *) echo "Usage: $0 [--out <dir>] [--skip-build] [--require-hwsim] [--require-wg]" >&2; exit 2 ;;
    esac
done

mkdir -p "${OUT_DIR}"
REPORT_JSON="${OUT_DIR}/netns-report.json"

if [[ "${SKIP_BUILD}" -eq 0 && "${EUID}" -ne 0 ]]; then
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/open-linklan/target-host}"
    export LINKLAN_SKIP_WEB_DIST=1
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7 --bin linklan-agent
fi

if [[ "${EUID}" -ne 0 ]]; then
    TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/open-linklan/target-host}"
    exec sudo -n env "CARGO_TARGET_DIR=${TARGET_DIR}" "CI_REQUIRE_HWSIM=${REQUIRE_HWSIM}" "CI_REQUIRE_WG=${REQUIRE_WG}" bash "$0" --out "${OUT_DIR}" --skip-build
fi

if [[ "${SIM_NETNS_MOUNTED:-0}" != "1" ]]; then
    exec unshare -m env "SIM_NETNS_MOUNTED=1" "CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/root/.cache/open-linklan/target-host}" "CI_REQUIRE_HWSIM=${REQUIRE_HWSIM}" "CI_REQUIRE_WG=${REQUIRE_WG}" bash "$0" --out "${OUT_DIR}" --skip-build
fi

mount --make-rprivate /
[[ -w /proc/sys/net/ipv4/ip_forward ]] || mount -o remount,rw /proc/sys 2>/dev/null || true

TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
SIM_BIN="${TARGET_DIR}/debug/sim-la7"
AGENT_BIN="${TARGET_DIR}/debug/linklan-agent"
[[ -x "${SIM_BIN}" ]] || SIM_BIN="${REPO_ROOT}/target/debug/sim-la7"
[[ -x "${AGENT_BIN}" ]] || AGENT_BIN="${REPO_ROOT}/target/debug/linklan-agent"
[[ -x "${SIM_BIN}" && -x "${AGENT_BIN}" ]] || { echo "Missing sim-la7 (${SIM_BIN}) or linklan-agent (${AGENT_BIN}). Build first as non-root." >&2; exit 1; }

TMP_DIR="$(mktemp -d /tmp/linklan-netns.XXXXXX)"
DATA_DIR="${TMP_DIR}/data"; SHIM_BIN_DIR="${TMP_DIR}/shims-bin"; REAL_BIN_DIR="${TMP_DIR}/real-bin"
SYSFS_ROOT="${TMP_DIR}/sysfs"; RILD_SOCK="${TMP_DIR}/rild-atci.sock"; SHIM_STATE="${TMP_DIR}/shims-state.json"
DNSMASQ_LEASES="${TMP_DIR}/dnsmasq.leases"; SOFTAP_XML="${TMP_DIR}/WifiConfigStoreSoftAp.xml"
HOSTAPD_CTRL_DIR="${TMP_DIR}/hostapd-ctrl"; CA_DER="${TMP_DIR}/smdp-ca.der"; OTA_PUBKEY="${TMP_DIR}/ota-pubkey.hex"
RT_TABLES="${TMP_DIR}/rt_tables"; HWSIM_MARKER="${TMP_DIR}/hwsim_loaded"
NAMESPACES=(la7-router la7-client-a la7-client-b la7-usb la7-wan-cell la7-wan-wifi la7-ts-peer la7-wg-peer)
PIDS=()

cleanup() {
    local rc=$?
    for pid in "${PIDS[@]:-}"; do
        [[ -n "${pid}" ]] && kill -0 "${pid}" 2>/dev/null && kill "${pid}" 2>/dev/null || true
    done
    for pid in "${PIDS[@]:-}"; do
        [[ -n "${pid}" ]] && wait "${pid}" 2>/dev/null || true
    done
    if [[ -f "${HWSIM_MARKER}" ]]; then
        rmmod mac80211_hwsim 2>/dev/null || true
        rm -f "${HWSIM_MARKER}" 2>/dev/null || true
    fi
    for ns in "${NAMESPACES[@]}"; do
        ip netns del "${ns}" 2>/dev/null || rm -f "/run/netns/${ns}" 2>/dev/null || true
    done
    if [[ "${rc}" -ne 0 && -d "${TMP_DIR}" ]]; then
        echo "--- sim-serve.log ---" >&2; cat "${TMP_DIR}/sim-serve.log" 2>/dev/null || true
        echo "--- agent.log ---" >&2; cat "${TMP_DIR}/agent.log" 2>/dev/null || true
    fi
    rm -rf "${TMP_DIR}"
    exit "${rc}"
}
trap cleanup EXIT INT TERM

mkdir -p /run/netns /etc/iproute2
mount -t tmpfs tmpfs /run/netns
cat >"${RT_TABLES}" <<'EOF'
255 local
254 main
253 default
0 unspec
1001 ccmni1
1002 wlan0
1003 eth0
1004 ccmni0
5241 wg0
EOF
[[ -f /etc/iproute2/rt_tables ]] || touch /etc/iproute2/rt_tables
mount --bind "${RT_TABLES}" /etc/iproute2/rt_tables

for ns in "${NAMESPACES[@]}"; do
    ip netns del "${ns}" 2>/dev/null || true
    ip netns add "${ns}"
done

# Create all veth pairs in one host ip -batch invocation
ip -batch - <<'EOF'
link add veth-ap-a netns la7-router type veth peer name eth0 netns la7-client-a
link add veth-ap-b netns la7-router type veth peer name eth0 netns la7-client-b
link add rndis0 netns la7-router type veth peer name eth0 netns la7-usb
link add ccmni1 netns la7-router type veth peer name cell0 netns la7-wan-cell
link add wlan0 netns la7-router type veth peer name wifi0 netns la7-wan-wifi
link add tailscale0 netns la7-router type veth peer name ts0 netns la7-ts-peer
link add veth-wg-r netns la7-router type veth peer name veth-wg-p netns la7-wg-peer
EOF

# Configure each namespace in batched ip calls (iproute2 -batch requires -4/-6 on the outer command)
ip -4 -n la7-router -batch - <<'EOF'
link set lo up
link add ap0 type bridge
link set ap0 up
addr add 192.168.43.1/24 dev ap0
link set veth-ap-a master ap0 up
link set veth-ap-b master ap0 up
link set rndis0 up
addr add 192.168.42.1/24 dev rndis0
link set ccmni1 up
addr add 10.200.1.2/30 dev ccmni1
link set wlan0 up
addr add 10.200.2.2/30 dev wlan0
link set tailscale0 up
addr add 100.64.99.2/30 dev tailscale0
link set veth-wg-r up
addr add 10.200.3.2/30 dev veth-wg-r
route add default via 10.200.1.1 dev ccmni1 table ccmni1
route add 10.200.1.0/30 dev ccmni1 src 10.200.1.2 table ccmni1
route add 192.168.43.0/24 dev ap0 table ccmni1
route add default via 10.200.2.1 dev wlan0 table wlan0
route add 10.200.2.0/30 dev wlan0 src 10.200.2.2 table wlan0
route add 192.168.43.0/24 dev ap0 table wlan0
rule add pref 10500 to 100.64.99.0/30 lookup main
rule add pref 10501 to 10.200.3.0/30 lookup main
rule add pref 18000 iif ap0 lookup ccmni1
rule add pref 22000 fwmark 0x0/0xffff iif lo lookup ccmni1
EOF

ip -6 -n la7-router -batch - <<'EOF'
addr add fd43::1/64 dev ap0 nodad
addr add fd42::1/64 dev rndis0 nodad
addr add fd01::2/64 dev ccmni1 nodad
addr add fd02::2/64 dev wlan0 nodad
route add default via fd01::1 dev ccmni1 table ccmni1
route add fd01::/64 dev ccmni1 table ccmni1
route add fd43::/64 dev ap0 table ccmni1
route add default via fd02::1 dev wlan0 table wlan0
route add fd02::/64 dev wlan0 table wlan0
route add fd43::/64 dev ap0 table wlan0
rule add pref 18000 iif ap0 lookup ccmni1
rule add pref 22000 fwmark 0x0/0xffff iif lo lookup ccmni1
EOF

ip -4 -n la7-client-a -batch - <<'EOF'
link set lo up
link set eth0 up
addr add 192.168.43.10/24 dev eth0
route add default via 192.168.43.1
EOF
ip -6 -n la7-client-a -batch - <<'EOF'
addr add fd43::10/64 dev eth0 nodad
route add default via fd43::1
EOF

ip -4 -n la7-client-b -batch - <<'EOF'
link set lo up
link set eth0 up
addr add 192.168.43.11/24 dev eth0
route add default via 192.168.43.1
EOF
ip -6 -n la7-client-b -batch - <<'EOF'
addr add fd43::11/64 dev eth0 nodad
route add default via fd43::1
EOF

ip -4 -n la7-usb -batch - <<'EOF'
link set lo up
link set eth0 up
addr add 192.168.42.10/24 dev eth0
EOF
ip -6 -n la7-usb -batch - <<'EOF'
addr add fd42::10/64 dev eth0 nodad
EOF

ip -4 -n la7-wan-cell -batch - <<'EOF'
link set lo up
link set cell0 up
addr add 10.200.1.1/30 dev cell0
route add 192.168.43.0/24 via 10.200.1.2
EOF
ip -6 -n la7-wan-cell -batch - <<'EOF'
addr add fd01::1/64 dev cell0 nodad
route add fd43::/64 via fd01::2
EOF

ip -4 -n la7-wan-wifi -batch - <<'EOF'
link set lo up
link set wifi0 up
addr add 10.200.2.1/30 dev wifi0
route add 192.168.43.0/24 via 10.200.2.2
EOF
ip -6 -n la7-wan-wifi -batch - <<'EOF'
addr add fd02::1/64 dev wifi0 nodad
route add fd43::/64 via fd02::2
EOF

ip -n la7-ts-peer -batch - <<'EOF'
link set lo up
link set ts0 up
addr add 100.64.99.1/30 dev ts0
route add 192.168.43.0/24 via 100.64.99.2
EOF

ip -n la7-wg-peer -batch - <<'EOF'
link set lo up
link set veth-wg-p up
addr add 10.200.3.1/30 dev veth-wg-p
EOF

ip netns exec la7-router sysctl -q -w \
    net.ipv4.ip_forward=1 net.ipv6.conf.all.forwarding=1 \
    net.ipv4.conf.all.rp_filter=0 net.ipv4.conf.default.rp_filter=0 \
    net.ipv4.conf.ap0.rp_filter=0 net.ipv4.conf.ccmni1.rp_filter=0 \
    net.ipv4.conf.wlan0.rp_filter=0 net.ipv4.conf.tailscale0.rp_filter=0 \
    net.ipv4.conf.veth-wg-r.rp_filter=0
ip netns exec la7-wg-peer sysctl -q -w net.ipv4.conf.all.rp_filter=0 net.ipv4.conf.veth-wg-p.rp_filter=0

ip netns exec la7-router iptables-legacy-restore --noflush <<'EOF'
*filter
:tetherctrl_FORWARD - [0:0]
-A FORWARD -j tetherctrl_FORWARD
COMMIT
*nat
:tetherctrl_nat_POSTROUTING - [0:0]
-A POSTROUTING -j tetherctrl_nat_POSTROUTING
COMMIT
EOF

mkdir -p "${DATA_DIR}/slots/a" "${DATA_DIR}/state" "${SHIM_BIN_DIR}" "${REAL_BIN_DIR}" "${HOSTAPD_CTRL_DIR}"
"${SIM_BIN}" android-shims init --bin-dir "${SHIM_BIN_DIR}" --state-file "${SHIM_STATE}" --reset >/dev/null
printf '#!/bin/sh\nexec /usr/sbin/ip "$@"\n' >"${REAL_BIN_DIR}/ip"
printf '#!/bin/sh\nexec /usr/sbin/tc "$@"\n' >"${REAL_BIN_DIR}/tc"
printf '#!/bin/sh\nexec /usr/sbin/iptables-legacy "$@"\n' >"${REAL_BIN_DIR}/iptables"
cat >"${REAL_BIN_DIR}/ip6tables" <<'EOF'
#!/bin/sh
# Match LA7-5G Linux 4.14.186 kernel (CONFIG_IP6_NF_NAT is unset)
prev=""
for a in "$@"; do
    if [ "$prev" = "-t" ] && [ "$a" = "nat" ]; then
        echo "ip6tables v1.8.x (legacy): can't initialize ip6tables table \`nat': Table does not exist (do you need to insmod?)" >&2
        exit 3
    fi
    prev="$a"
done
exec /usr/sbin/ip6tables-legacy "$@"
EOF
for tool in settings pm dumpsys getprop setprop am cmd hostapd_cli tailscaled ndc input; do
    printf '#!/bin/sh\nexec "%s/%s" "$@"\n' "${SHIM_BIN_DIR}" "${tool}" >"${REAL_BIN_DIR}/${tool}"
done
chmod 0755 "${REAL_BIN_DIR}"/*

AGENT_PORT=19090; CTRL_PORT=19091; DOH_PORT=5353; SMDP_PORT=19443; OTA_PORT=19092

SIM_LA7_STATE_FILE="${SHIM_STATE}" SIM_LA7_SYSFS_ROOT="${SYSFS_ROOT}" SIM_LA7_SOFTAP_XML="${SOFTAP_XML}" \
ip netns exec la7-router "${SIM_BIN}" serve \
    --control-listen "127.0.0.1:${CTRL_PORT}" --rild-socket "${RILD_SOCK}" --sysfs-root "${SYSFS_ROOT}" \
    --bin-dir "${SHIM_BIN_DIR}" --state-file "${SHIM_STATE}" --dnsmasq-leases "${DNSMASQ_LEASES}" \
    --softap-xml "${SOFTAP_XML}" --hostapd-ctrl-dir "${HOSTAPD_CTRL_DIR}" --smdp-listen "127.0.0.1:${SMDP_PORT}" \
    --ca-der-out "${CA_DER}" --ota-listen "127.0.0.1:${OTA_PORT}" --pubkey-out "${OTA_PUBKEY}" \
    --ota-behavior valid --agent-url "http://127.0.0.1:${AGENT_PORT}" --data-dir "${DATA_DIR}" \
    --sim-slot 1 --tick-ms 100 >"${TMP_DIR}/sim-serve.log" 2>&1 &
PIDS+=($!)

ip netns exec la7-router python3 - "http://127.0.0.1:${CTRL_PORT}/_sim/health" "${RILD_SOCK}" "${CA_DER}" "${OTA_PUBKEY}" <<'PY'
import os, stat, sys, time, urllib.request
url, sock, ca, pub = sys.argv[1:5]
dl = time.monotonic() + 10.0
while time.monotonic() < dl:
    try:
        if stat.S_ISSOCK(os.stat(sock).st_mode) and os.path.isfile(ca) and os.path.isfile(pub):
            with urllib.request.urlopen(url, timeout=0.5): sys.exit(0)
    except Exception: pass
    time.sleep(0.02)
sys.exit(1)
PY

ip netns exec la7-router env \
    PATH="${REAL_BIN_DIR}:${PATH}" SIM_LA7_STATE_FILE="${SHIM_STATE}" SIM_LA7_SYSFS_ROOT="${SYSFS_ROOT}" \
    SIM_LA7_SOFTAP_XML="${SOFTAP_XML}" LINKLAN_ACTIVE_SLOT=a LINKLAN_FAST_SYNC=1 \
    "${AGENT_BIN}" \
    --listen "127.0.0.1:${AGENT_PORT}" --data-dir "${DATA_DIR}" --bin-dir "${REAL_BIN_DIR}" \
    --sysfs-root "${SYSFS_ROOT}" --rild-socket "${RILD_SOCK}" --doh-listen "0.0.0.0:${DOH_PORT}" \
    --smdp-url "https://127.0.0.1:${SMDP_PORT}" --ca-der "${CA_DER}" --ota-url "http://127.0.0.1:${OTA_PORT}" \
    --ota-pubkey "$(cat "${OTA_PUBKEY}")" --dnsmasq-leases "${DNSMASQ_LEASES}" --softap-xml "${SOFTAP_XML}" \
    --hostapd-ctrl-dir "${HOSTAPD_CTRL_DIR}" --allow-lan-hosts >"${TMP_DIR}/agent.log" 2>&1 &
PIDS+=($!)

ip netns exec la7-router python3 - "http://127.0.0.1:${AGENT_PORT}/api/health" <<'PY'
import sys, time, urllib.error, urllib.request
url = sys.argv[1]
dl = time.monotonic() + 10.0
while time.monotonic() < dl:
    try:
        with urllib.request.urlopen(url, timeout=0.5): sys.exit(0)
    except urllib.error.HTTPError:
        sys.exit(0)
    except Exception:
        pass
    time.sleep(0.02)
sys.exit(1)
PY

PROBE_ARGS=(--agent-url "http://127.0.0.1:${AGENT_PORT}" --ctrl-url "http://127.0.0.1:${CTRL_PORT}" \
    --bin-dir "${REAL_BIN_DIR}" --hwsim-marker "${HWSIM_MARKER}" --host-netns-pid "$$" --out "${REPORT_JSON}")
[[ "${REQUIRE_HWSIM}" -eq 1 ]] && PROBE_ARGS+=(--require-hwsim)
[[ "${REQUIRE_WG}" -eq 1 ]] && PROBE_ARGS+=(--require-wg)

ip netns exec la7-router python3 "${SCRIPT_DIR}/netns-probe.py" "${PROBE_ARGS[@]}"
