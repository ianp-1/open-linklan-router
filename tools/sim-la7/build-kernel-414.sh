#!/usr/bin/env bash
set -euo pipefail

CACHE_DIR="${HOME}/.cache/open-linklan/kernel-414"
KERNEL_IMAGE="${CACHE_DIR}/Image"
ROOTFS_DIR="${CACHE_DIR}/alpine-rootfs"
ROOTFS_TAR="${CACHE_DIR}/alpine-minirootfs-aarch64.tar.gz"
FORCE=0
FORCE_KERNEL=0
KERNEL_VER="${KERNEL_414_VERSION:-4.14.186}"
OEM_CONFIG_ARG="${OEM_CONFIG:-}"
OEM_CONFIG_EXPLICIT=0
NO_OEM_CONFIG=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --cache-dir) CACHE_DIR="$2"; KERNEL_IMAGE="${CACHE_DIR}/Image"; ROOTFS_DIR="${CACHE_DIR}/alpine-rootfs"; ROOTFS_TAR="${CACHE_DIR}/alpine-minirootfs-aarch64.tar.gz"; shift 2 ;;
        --version) KERNEL_VER="$2"; shift 2 ;;
        --oem-config) OEM_CONFIG_ARG="$2"; OEM_CONFIG_EXPLICIT=1; shift 2 ;;
        --no-oem-config) NO_OEM_CONFIG=1; shift ;;
        --force) FORCE=1; FORCE_KERNEL=1; shift ;;
        --force-kernel) FORCE_KERNEL=1; shift ;;
        *) echo "Usage: $0 [--cache-dir <dir>] [--version <4.14.186|4.14.336>] [--oem-config <path|none>] [--no-oem-config] [--force-kernel] [--force]" >&2; exit 2 ;;
    esac
done

resolve_oem_config() {
    if [[ "${NO_OEM_CONFIG}" -eq 1 || "${OEM_CONFIG_ARG}" == "none" ]]; then
        printf ''
        return 0
    fi
    if [[ "${OEM_CONFIG_EXPLICIT}" -eq 1 ]]; then
        if [[ ! -s "${OEM_CONFIG_ARG}" ]]; then
            echo "[kernel-414] ERROR: --oem-config not found or empty: ${OEM_CONFIG_ARG}" >&2
            exit 1
        fi
        printf '%s' "${OEM_CONFIG_ARG}"
        return 0
    fi
    if [[ -n "${OEM_CONFIG_ARG}" ]]; then
        if [[ -s "${OEM_CONFIG_ARG}" ]]; then
            printf '%s' "${OEM_CONFIG_ARG}"
            return 0
        fi
        echo "[kernel-414] WARNING: OEM_CONFIG=${OEM_CONFIG_ARG} not found; falling back to baseline." >&2
    fi
    local candidates=(
        "$(dirname "${CACHE_DIR}")/oem-private/kernel/config.gz"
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
if [[ -n "${OEM_CONFIG_PATH}" ]]; then
    echo "[kernel-414] Using OEM kernel config: ${OEM_CONFIG_PATH}"
else
    echo "[kernel-414] No OEM config.gz found; using baseline la7.fragment (CI fallback)."
fi

mkdir -p "${CACHE_DIR}"

build_kernel_version() {
    local ver="$1"
    local tarball="${CACHE_DIR}/linux-${ver}.tar.xz"
    local src_dir="${CACHE_DIR}/linux-${ver}"
    local build_dir="${CACHE_DIR}/build-${ver}"
    local url="https://cdn.kernel.org/pub/linux/kernel/v4.x/linux-${ver}.tar.xz"

    if [[ ! -s "${tarball}" ]]; then
        echo "[kernel-414] Downloading ${url}..."
        curl -fSL -o "${tarball}.tmp" "${url}"
        mv -f "${tarball}.tmp" "${tarball}"
    fi
    if [[ ! -d "${src_dir}" ]]; then
        echo "[kernel-414] Extracting linux-${ver}..."
        tar -xf "${tarball}" -C "${CACHE_DIR}"
    fi

    rm -rf "${build_dir}"
    mkdir -p "${build_dir}"

    # Minimal 4.14 -> GCC 15 compatibility flags (avoid -Werror, relax modern GCC defaults)
    local host_cflags="-O2 -std=gnu89 -Wno-error -fcommon"
    local k_cflags="-Wno-error -Wno-attribute-alias -Wno-packed-not-aligned -Wno-stringop-overflow -Wno-array-bounds -Wno-dangling-pointer -Wno-address -fno-pie"

    # Patch scripts/dtc/dtc-lexer.l yylloc duplicate symbol if present (GCC 10+)
    if [[ -f "${src_dir}/scripts/dtc/dtc-lexer.l" ]]; then
        sed -i 's/^YYLTYPE yylloc;/extern YYLTYPE yylloc;/' "${src_dir}/scripts/dtc/dtc-lexer.l"
    fi
    if [[ -f "${src_dir}/scripts/dtc/dtc-lexer.lex.c_shipped" ]]; then
        sed -i 's/^YYLTYPE yylloc;/extern YYLTYPE yylloc;/' "${src_dir}/scripts/dtc/dtc-lexer.lex.c_shipped"
    fi

    echo "[kernel-414] Configuring linux-${ver} (arm64 + LA7-5G netfilter fragment)..."
    make -C "${src_dir}" O="${build_dir}" ARCH=arm64 CROSS_COMPILE=aarch64-linux-gnu- \
        HOSTCFLAGS="${host_cflags}" KCFLAGS="${k_cflags}" defconfig >/dev/null

    local frag="${build_dir}/la7.fragment"
    cat >"${frag}" <<'EOF'
# Core VM + serial + initramfs + /proc/config.gz
CONFIG_BLK_DEV_INITRD=y
CONFIG_RD_GZIP=y
CONFIG_DEVTMPFS=y
CONFIG_DEVTMPFS_MOUNT=y
CONFIG_TMPFS=y
CONFIG_VIRTIO=y
CONFIG_VIRTIO_MMIO=y
CONFIG_VIRTIO_NET=y
CONFIG_VIRTIO_BLK=y
CONFIG_SERIAL_AMBA_PL011=y
CONFIG_SERIAL_AMBA_PL011_CONSOLE=y
CONFIG_ZRAM=y
CONFIG_F2FS_FS=y
CONFIG_IKCONFIG=y
CONFIG_IKCONFIG_PROC=y

# LA7-5G networking & netfilter (built-in for initramfs simplicity)
CONFIG_CGROUPS=y
CONFIG_NAMESPACES=y
CONFIG_NET_NS=y
CONFIG_UNIX=y
CONFIG_VETH=y
CONFIG_TUN=y
CONFIG_BRIDGE=y
CONFIG_IP_ADVANCED_ROUTER=y
CONFIG_IP_MULTIPLE_TABLES=y
CONFIG_IPV6=y
CONFIG_IPV6_MULTIPLE_TABLES=y
CONFIG_NETFILTER=y
CONFIG_NF_CONNTRACK=y
CONFIG_NF_CONNTRACK_IPV4=y
CONFIG_NF_CONNTRACK_IPV6=y
CONFIG_NF_NAT=y
CONFIG_NF_NAT_IPV4=y
CONFIG_IP_NF_IPTABLES=y
CONFIG_IP_NF_FILTER=y
CONFIG_IP_NF_NAT=y
CONFIG_IP_NF_TARGET_MASQUERADE=y
CONFIG_IP_NF_TARGET_REDIRECT=y
CONFIG_IP_NF_TARGET_REJECT=y
CONFIG_IP_NF_MANGLE=y
CONFIG_IP_NF_RAW=y
CONFIG_IP6_NF_IPTABLES=y
CONFIG_IP6_NF_FILTER=y
CONFIG_IP6_NF_MANGLE=y
CONFIG_IP6_NF_RAW=y
CONFIG_IP6_NF_MATCH_RPFILTER=y
CONFIG_IP6_NF_TARGET_REJECT=y
CONFIG_NETFILTER_XTABLES=y
CONFIG_NETFILTER_XT_MARK=y
CONFIG_NETFILTER_XT_CONNMARK=y
CONFIG_NETFILTER_XT_MATCH_MARK=y
CONFIG_NETFILTER_XT_MATCH_CONNMARK=y
CONFIG_NETFILTER_XT_MATCH_CONNTRACK=y
CONFIG_NETFILTER_XT_MATCH_COMMENT=y
CONFIG_NETFILTER_XT_MATCH_STATE=y
CONFIG_NETFILTER_XT_TARGET_MARK=y
CONFIG_NETFILTER_XT_TARGET_REDIRECT=y
CONFIG_NF_NAT_MASQUERADE_IPV4=y
CONFIG_NETFILTER_XT_TARGET_TCPMSS=y
EOF

    local neg_frag="${build_dir}/la7-negative.fragment"
    cat >"${neg_frag}" <<'EOF'
# Explicit LA7-5G negative constraints (absent/disabled on physical 4.14.186!)
# CONFIG_IP6_NF_NAT is not set
# CONFIG_NF_TABLES is not set
# CONFIG_IP6_NF_TARGET_MASQUERADE is not set
# CONFIG_NF_NAT_IPV6 is not set
# CONFIG_NF_NAT_MASQUERADE_IPV6 is not set
EOF

    "${src_dir}/scripts/kconfig/merge_config.sh" -m -O "${build_dir}" "${build_dir}/.config" "${frag}" >/dev/null

    local oem_frag="${build_dir}/oem-la7.fragment"
    local summary_json="${CACHE_DIR}/oem-merge-summary.json"
    local mode_label="baseline"
    if [[ -n "${OEM_CONFIG_PATH}" ]]; then
        echo "[kernel-414] Merging router-critical CONFIG_ knobs from OEM config.gz..."
        python3 - "${OEM_CONFIG_PATH}" "${src_dir}" "${build_dir}/.config" "${oem_frag}" "${summary_json}" <<'PY'
import gzip, json, pathlib, re, sys

oem_path, src_dir, base_cfg_path, out_frag_path, summary_path = sys.argv[1:6]
raw = pathlib.Path(oem_path).read_bytes()
if raw[:2] == b"\x1f\x8b":
    oem_text = gzip.decompress(raw).decode("utf-8", "replace")
else:
    oem_text = raw.decode("utf-8", "replace")

def parse_cfg(text):
    d = {}
    for line in text.splitlines():
        if line.startswith("CONFIG_") and "=" in line:
            k, v = line.split("=", 1)
            d[k] = v
        elif line.startswith("# CONFIG_") and line.endswith(" is not set"):
            k = line[2:].split(" ", 1)[0]
            d[k] = "n"
    return d

oem = parse_cfg(oem_text)
base = parse_cfg(pathlib.Path(base_cfg_path).read_text("utf-8", "replace"))

banner = next(
    (ln.lstrip("# ").strip() for ln in oem_text.splitlines()[:10] if "Kernel Configuration" in ln),
    "unknown",
)

# Collect Kconfig symbols present in this vanilla kernel source tree.
sym_re = re.compile(r"^\s*(?:menu)?config\s+([A-Z0-9_]+)\b", re.M)
vanilla_syms = set()
for kc in pathlib.Path(src_dir).rglob("Kconfig*"):
    try:
        txt = kc.read_text("utf-8", "ignore")
    except OSError:
        continue
    for m in sym_re.finditer(txt):
        vanilla_syms.add("CONFIG_" + m.group(1))

# Negative constraints enforced unconditionally even if OEM ever changed.
negative_constraints = [
    "CONFIG_IP6_NF_NAT",
    "CONFIG_NF_TABLES",
    "CONFIG_IP6_NF_TARGET_MASQUERADE",
    "CONFIG_NF_NAT_IPV6",
    "CONFIG_NF_NAT_MASQUERADE_IPV6",
]
neg_warnings = []
for k in negative_constraints:
    if oem.get(k) in ("y", "m"):
        neg_warnings.append(f"{k}={oem[k]} in OEM config; forcing unset per LA7-5G constraint")

# Router-critical CONFIG_ knobs to synchronize from OEM config.gz.
include_prefixes = (
    "CONFIG_NET_",
    "CONFIG_NETWORK_",
    "CONFIG_NF_",
    "CONFIG_IP_NF_",
    "CONFIG_IP6_NF_",
    "CONFIG_NETFILTER_",
    "CONFIG_CGROUP_",
)
include_exact = {
    "CONFIG_NET",
    "CONFIG_NETFILTER",
    "CONFIG_CGROUPS",
    "CONFIG_NAMESPACES",
    "CONFIG_NET_NS",
    "CONFIG_PID_NS",
    "CONFIG_IPC_NS",
    "CONFIG_UTS_NS",
    "CONFIG_USER_NS",
    "CONFIG_TUN",
    "CONFIG_VETH",
    "CONFIG_BRIDGE",
    "CONFIG_VLAN_8021Q",
    "CONFIG_UNIX",
    "CONFIG_IPV6",
    "CONFIG_BPF_SYSCALL",
    "CONFIG_WIREGUARD",
}

def is_target(k):
    return (
        k in include_exact
        or k.startswith(include_prefixes)
        or k.startswith("CONFIG_IPV6_")
        or k.startswith("CONFIG_UNIX_")
    )

# Keep QEMU virt/arm64/storage/console/9p and generic NIC vendors intact.
qemu_preserve_prefixes = (
    "CONFIG_NET_VENDOR_",
    "CONFIG_NET_9P",
    "CONFIG_NET_XGENE",
    "CONFIG_VIRTIO",
    "CONFIG_SERIAL_AMBA_PL011",
    "CONFIG_IKCONFIG",
    "CONFIG_HW_RANDOM",
)
qemu_preserve_exact = {
    "CONFIG_NETWORK_FILESYSTEMS",
    "CONFIG_NET_CADENCE",
    "CONFIG_NET_PACKET_ENGINE",
    "CONFIG_NET_PTP_CLASSIFY",
    "CONFIG_NETXEN_NIC",
    "CONFIG_NET_FC",
    "CONFIG_NET_SB1000",
    "CONFIG_NET_TULIP",
    "CONFIG_BLK_DEV_INITRD",
    "CONFIG_RD_GZIP",
    "CONFIG_DEVTMPFS",
    "CONFIG_DEVTMPFS_MOUNT",
    "CONFIG_TMPFS",
    "CONFIG_ZRAM",
    "CONFIG_F2FS_FS",
    "CONFIG_TUN",
    "CONFIG_VETH",
    "CONFIG_BRIDGE",
}

def is_qemu_preserved(k):
    return k in qemu_preserve_exact or k.startswith(qemu_preserve_prefixes)

# Only propagate OEM "=n" for netfilter/router parity knobs (never strip VM drivers).
disable_prefixes = (
    "CONFIG_NF_",
    "CONFIG_IP_NF_",
    "CONFIG_IP6_NF_",
    "CONFIG_NETFILTER_",
)
disable_exact = {"CONFIG_USER_NS"}

frag_lines = ["# Auto-generated from OEM config.gz (router-critical knobs only)"]
applied_enable = []
applied_disable = []
excluded_oot = []
excluded_qemu = []

for k in sorted(oem):
    if not is_target(k):
        continue
    if k in negative_constraints:
        continue
    val = oem[k]
    if is_qemu_preserved(k):
        if base.get(k) != val:
            excluded_qemu.append(f"{k}={val}(kept {base.get(k, 'absent')})")
        continue
    if val in ("y", "m"):
        if k not in vanilla_syms:
            excluded_oot.append(k)
            continue
        # Promote OEM "m" or "y" to built-in "y" for initramfs simplicity.
        target_val = "y"
        if base.get(k) != target_val:
            frag_lines.append(f"{k}={target_val}")
            applied_enable.append(k)
    elif val == "n":
        if (k in disable_exact or k.startswith(disable_prefixes)) and base.get(k) in ("y", "m"):
            frag_lines.append(f"# {k} is not set")
            applied_disable.append(k)
    else:
        # Numeric/string knobs (e.g., CONFIG_NET_EMATCH_STACK=32) when symbol exists.
        if k in vanilla_syms and base.get(k) != val:
            frag_lines.append(f"{k}={val}")
            applied_enable.append(f"{k}={val}")

# Note: CONFIG_CGROUP_BPF=y depends on CONFIG_BPF_SYSCALL=y in 4.14 Kconfig.
if "CONFIG_CGROUP_BPF" in applied_enable and oem.get("CONFIG_BPF_SYSCALL") == "y" and "CONFIG_BPF_SYSCALL" not in applied_enable:
    frag_lines.append("CONFIG_BPF_SYSCALL=y")
    applied_enable.append("CONFIG_BPF_SYSCALL")

pathlib.Path(out_frag_path).write_text("\n".join(frag_lines) + "\n", encoding="utf-8")

wg_oem = oem.get("CONFIG_WIREGUARD", "absent")
wg_vanilla = "CONFIG_WIREGUARD" in vanilla_syms
c25519_oem = oem.get("CONFIG_CRYPTO_CURVE25519", "absent")
c25519_vanilla = "CONFIG_CRYPTO_CURVE25519" in vanilla_syms

summary = {
    "oem_config_applied": True,
    "oem_kernel_banner": banner,
    "applied_enable_count": len(applied_enable),
    "applied_enable": applied_enable,
    "applied_disable_count": len(applied_disable),
    "applied_disable": applied_disable,
    "excluded_out_of_tree": excluded_oot,
    "excluded_qemu_preserve": excluded_qemu,
    "negative_constraints_oem_status": {k: oem.get(k, "absent") for k in negative_constraints},
    "negative_constraints_warnings": neg_warnings,
    "wireguard_status": {
        "CONFIG_WIREGUARD_oem": wg_oem,
        "CONFIG_WIREGUARD_vanilla_kconfig": wg_vanilla,
        "CONFIG_CRYPTO_CURVE25519_oem": c25519_oem,
        "CONFIG_CRYPTO_CURVE25519_vanilla_kconfig": c25519_vanilla,
        "note": "WireGuard merged into mainline Linux 5.6; absent in both LA7-5G OEM config.gz and vanilla 4.14.186 (requires wireguard-linux-compat backport or userspace boringtun).",
    },
}
pathlib.Path(summary_path).write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
for w in neg_warnings:
    print(f"[kernel-414] WARNING: {w}", file=sys.stderr)
print(
    f"[kernel-414] OEM fragment: +{len(applied_enable)} enabled, "
    f"-{len(applied_disable)} disabled, "
    f"{len(excluded_oot)} out-of-tree skipped, "
    f"{len(excluded_qemu)} QEMU-preserved, "
    f"CONFIG_WIREGUARD oem={wg_oem} vanilla={wg_vanilla}"
)
PY
        "${src_dir}/scripts/kconfig/merge_config.sh" -m -O "${build_dir}" "${build_dir}/.config" "${oem_frag}" >/dev/null
        mode_label="oem-merged"
    else
        python3 - "${summary_json}" <<'PY'
import json, pathlib, sys
summary = {
    "oem_config_applied": False,
    "oem_kernel_banner": None,
    "note": "Built with baseline la7.fragment (no OEM config.gz present).",
}
pathlib.Path(sys.argv[1]).write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
PY
    fi

    # Re-apply explicit LA7-5G negative constraints last so nothing can override them.
    "${src_dir}/scripts/kconfig/merge_config.sh" -m -O "${build_dir}" "${build_dir}/.config" "${neg_frag}" >/dev/null
    make -C "${src_dir}" O="${build_dir}" ARCH=arm64 CROSS_COMPILE=aarch64-linux-gnu- \
        HOSTCFLAGS="${host_cflags}" KCFLAGS="${k_cflags}" olddefconfig >/dev/null

    # Post-olddefconfig verification: ensure negative constraints stayed unset and record any dropped symbols.
    python3 - "${build_dir}/.config" "${oem_frag}" "${summary_json}" <<'PY'
import json, pathlib, sys

cfg_path, oem_frag_path, summary_path = sys.argv[1:4]
final = {}
for line in pathlib.Path(cfg_path).read_text("utf-8", "replace").splitlines():
    if line.startswith("CONFIG_") and "=" in line:
        k, v = line.split("=", 1)
        final[k] = v
    elif line.startswith("# CONFIG_") and line.endswith(" is not set"):
        final[line[2:].split(" ", 1)[0]] = "n"

neg = [
    "CONFIG_IP6_NF_NAT",
    "CONFIG_NF_TABLES",
    "CONFIG_IP6_NF_TARGET_MASQUERADE",
    "CONFIG_NF_NAT_IPV6",
    "CONFIG_NF_NAT_MASQUERADE_IPV6",
]
leaked = [f"{k}={final[k]}" for k in neg if final.get(k) in ("y", "m")]
if leaked:
    raise SystemExit(f"[kernel-414] ERROR: negative constraint(s) enabled after olddefconfig: {', '.join(leaked)}")

summary = json.loads(pathlib.Path(summary_path).read_text("utf-8"))
summary["negative_constraints_final"] = {k: final.get(k, "absent") for k in neg}

dropped = []
fp = pathlib.Path(oem_frag_path)
if fp.exists():
    for line in fp.read_text("utf-8").splitlines():
        if line.startswith("CONFIG_") and "=" in line:
            k, v = line.split("=", 1)
            if final.get(k) != v:
                dropped.append(f"{k}: wanted={v} got={final.get(k, 'absent')}")
        elif line.startswith("# CONFIG_") and line.endswith(" is not set"):
            k = line[2:].split(" ", 1)[0]
            if final.get(k, "n") != "n":
                dropped.append(f"{k}: wanted=n got={final.get(k)}")
summary["post_olddefconfig_dropped"] = dropped
pathlib.Path(summary_path).write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
if dropped:
    print(f"[kernel-414] NOTE: {len(dropped)} symbol(s) adjusted by olddefconfig: {', '.join(dropped[:10])}")
PY

    echo "[kernel-414] Compiling linux-${ver} Image (${mode_label}) with -j$(nproc)..."
    make -C "${src_dir}" O="${build_dir}" ARCH=arm64 CROSS_COMPILE=aarch64-linux-gnu- \
        HOSTCFLAGS="${host_cflags}" KCFLAGS="${k_cflags}" -j"$(nproc)" Image

    cp -f "${build_dir}/arch/arm64/boot/Image" "${KERNEL_IMAGE}"
    printf '%s\n' "${ver}" >"${CACHE_DIR}/built_version.txt"
    printf '%s\n' "${mode_label}" >"${CACHE_DIR}/oem_merge_mode.txt"
    if [[ "${KEEP_KERNEL_BUILD:-0}" != "1" ]]; then
        rm -rf "${build_dir}" "${src_dir}" "${tarball}"
    fi
    echo "[kernel-414] Built ${KERNEL_IMAGE} (linux-${ver}, ${mode_label})"
}

if [[ "${FORCE_KERNEL}" -eq 1 || ! -s "${KERNEL_IMAGE}" ]]; then
    if ! build_kernel_version "${KERNEL_VER}"; then
        if [[ "${KERNEL_VER}" == "4.14.186" ]]; then
            echo "[kernel-414] linux-4.14.186 failed; falling back to 4.14.336 LTS..." >&2
            build_kernel_version "4.14.336"
        else
            exit 1
        fi
    fi
else
    echo "[kernel-414] Using cached ${KERNEL_IMAGE} ($(cat "${CACHE_DIR}/built_version.txt" 2>/dev/null || echo unknown), $(cat "${CACHE_DIR}/oem_merge_mode.txt" 2>/dev/null || echo baseline))"
fi

# Build cached minimal Alpine aarch64 rootfs with busybox, iptables (+ /usr/lib/xtables), iptables-legacy, ip6tables-legacy, iproute2, curl
if [[ "${FORCE}" -eq 1 || ! -x "${ROOTFS_DIR}/sbin/iptables-legacy" || ! -d "${ROOTFS_DIR}/usr/lib/xtables" ]]; then
    echo "[kernel-414] Building Alpine aarch64 minimal rootfs..."
    QEMU_BIN="$(command -v qemu-aarch64-static || command -v qemu-aarch64)"
    ALPINE_SERIES="v3.20"
    ALPINE_VER="3.20.3"
    ALPINE_URL="https://dl-cdn.alpinelinux.org/alpine/${ALPINE_SERIES}/releases/aarch64/alpine-minirootfs-${ALPINE_VER}-aarch64.tar.gz"
    if [[ ! -s "${ROOTFS_TAR}" ]]; then
        curl -fSL -o "${ROOTFS_TAR}.tmp" "${ALPINE_URL}"
        mv -f "${ROOTFS_TAR}.tmp" "${ROOTFS_TAR}"
    fi
    AS_ROOT=()
    if [[ "${EUID}" -ne 0 ]]; then
        if sudo -n true 2>/dev/null; then
            AS_ROOT=(sudo -n)
        else
            echo "[kernel-414] Root required for Alpine chroot (run with: wsl -d Ubuntu -u root -- ...)" >&2
            exit 1
        fi
    fi
    "${AS_ROOT[@]}" rm -rf "${ROOTFS_DIR}"
    "${AS_ROOT[@]}" mkdir -p "${ROOTFS_DIR}"
    "${AS_ROOT[@]}" tar -xzf "${ROOTFS_TAR}" -C "${ROOTFS_DIR}"
    # Prefer native host apk.static (--root + --arch aarch64 --no-scripts) so rootfs
    # builds reliably even inside containers without binfmt_misc or static qemu-user.
    HOST_ARCH="$(uname -m)"
    APK_STATIC="${CACHE_DIR}/apk.static.${HOST_ARCH}"
    if [[ ! -x "${APK_STATIC}" ]]; then
        APK_PKG="$(curl -fsSL "https://dl-cdn.alpinelinux.org/alpine/${ALPINE_SERIES}/main/${HOST_ARCH}/" \
            | grep -oE 'apk-tools-static-[0-9][^"]+\.apk' | head -n1 || true)"
        if [[ -n "${APK_PKG}" ]]; then
            TMP_APK_DIR="$(mktemp -d "${CACHE_DIR}/apk-static.XXXXXX")"
            if curl -fsSL "https://dl-cdn.alpinelinux.org/alpine/${ALPINE_SERIES}/main/${HOST_ARCH}/${APK_PKG}" \
                | tar -xz -C "${TMP_APK_DIR}" sbin/apk.static 2>/dev/null \
                && [[ -x "${TMP_APK_DIR}/sbin/apk.static" ]]; then
                mv -f "${TMP_APK_DIR}/sbin/apk.static" "${APK_STATIC}"
                chmod 0755 "${APK_STATIC}"
            fi
            rm -rf "${TMP_APK_DIR}"
        fi
    fi
    if [[ -x "${APK_STATIC}" ]]; then
        "${AS_ROOT[@]}" "${APK_STATIC}" --root "${ROOTFS_DIR}" --arch aarch64 --no-scripts --no-cache \
            add iptables iptables-legacy iproute2 curl ca-certificates jq
    elif [[ -e /proc/sys/fs/binfmt_misc/qemu-aarch64 ]] && grep -q 'F' /proc/sys/fs/binfmt_misc/qemu-aarch64; then
        "${AS_ROOT[@]}" sh -c "cp /etc/resolv.conf '${ROOTFS_DIR}/etc/resolv.conf' && chroot '${ROOTFS_DIR}' /bin/sh -c 'apk add --no-cache iptables iptables-legacy iproute2 curl ca-certificates jq'"
    else
        cp -f "${QEMU_BIN}" "${ROOTFS_DIR}/usr/bin/qemu-aarch64-static"
        "${AS_ROOT[@]}" sh -c "cp /etc/resolv.conf '${ROOTFS_DIR}/etc/resolv.conf' && chroot '${ROOTFS_DIR}' /usr/bin/qemu-aarch64-static /bin/sh -c 'apk add --no-cache iptables iptables-legacy iproute2 curl ca-certificates jq'"
        "${AS_ROOT[@]}" rm -f "${ROOTFS_DIR}/usr/bin/qemu-aarch64-static"
    fi
    "${AS_ROOT[@]}" chmod -R a+rX "${ROOTFS_DIR}"
    echo "[kernel-414] Alpine rootfs ready at ${ROOTFS_DIR}"
else
    echo "[kernel-414] Using cached Alpine rootfs at ${ROOTFS_DIR}"
fi
