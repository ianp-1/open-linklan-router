#!/usr/bin/env bash
set -euo pipefail

# Read-only puller for LA7-5G OEM private analysis artifacts.
# Never modifies device state, never writes flash/calibration partitions,
# never dumps /data, nvram, nvdata, proinfo, boot_*, or subscriber PII.

CACHE_ROOT="${OPEN_LINKLAN_CACHE_DIR:-${XDG_CACHE_HOME:-${HOME}/.cache}/open-linklan}"
DEFAULT_TARGET="${LA7_ADB_TARGET:-${LINKLAN_ADB_SERIAL:-}}"
DEFAULT_DEST="${OEM_PRIVATE_DIR:-${CACHE_ROOT}/oem-private}"

TARGET="$DEFAULT_TARGET" DEST="$DEFAULT_DEST" VIA_SSH="${LA7_VIA_SSH:-}" INCLUDE_IMAGES=0

usage() {
  cat <<EOF
Usage: scripts/pull-oem-private.sh --target <adb-serial> [options]
  --target <adb-serial>  ADB target serial or host:port (required, or set LA7_ADB_TARGET / LINKLAN_ADB_SERIAL)
  --dest <dir>           Output directory (default: $DEFAULT_DEST; env: OEM_PRIVATE_DIR)
  --via-ssh <host>       Run adb on a remote host via SSH (env: LA7_VIA_SSH)
  --include-images       Also stream read-only ro dm-verity images (/, /vendor, /product)
  -h, --help             Show this help message
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --target) [ "$#" -ge 2 ] || { echo "error: --target requires a value" >&2; exit 2; }; TARGET="$2"; shift 2 ;;
    --dest) [ "$#" -ge 2 ] || { echo "error: --dest requires a value" >&2; exit 2; }; DEST="$2"; shift 2 ;;
    --via-ssh) [ "$#" -ge 2 ] || { echo "error: --via-ssh requires a value" >&2; exit 2; }; VIA_SSH="$2"; shift 2 ;;
    --include-images) INCLUDE_IMAGES=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [ -z "$TARGET" ]; then
  echo "error: --target <adb-serial> is required (or set LA7_ADB_TARGET / LINKLAN_ADB_SERIAL)" >&2
  usage >&2
  exit 2
fi

export TMPDIR="${TMPDIR:-${CACHE_ROOT}/tmp}"
mkdir -p "$TMPDIR"

ADB_BIN=""
if [ -n "$VIA_SSH" ]; then
  command -v ssh >/dev/null 2>&1 || { echo "error: ssh required when using --via-ssh" >&2; exit 1; }
  ADB_BIN="adb"
elif command -v adb >/dev/null 2>&1; then ADB_BIN="$(command -v adb)"
elif [ -x "${ANDROID_HOME:-$HOME/.local/android-sdk}/platform-tools/adb" ]; then ADB_BIN="${ANDROID_HOME:-$HOME/.local/android-sdk}/platform-tools/adb"
elif [ -x "$HOME/.local/android-sdk/platform-tools/adb" ]; then ADB_BIN="$HOME/.local/android-sdk/platform-tools/adb"
else echo "error: adb not found on PATH or at \$ANDROID_HOME/platform-tools/adb" >&2; exit 1; fi

READELF_BIN="$(command -v readelf || command -v llvm-readelf || true)"
[ -n "$READELF_BIN" ] || { echo "error: readelf or llvm-readelf required" >&2; exit 1; }
for tool in python3 sha256sum tar gzip awk sed sort mktemp; do
  command -v "$tool" >/dev/null 2>&1 || { echo "error: missing required tool: $tool" >&2; exit 1; }
done

sh_quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

adb_exec() {
  if [ -n "$VIA_SSH" ]; then
    local remote_line="export PATH=\"/opt/homebrew/bin:/usr/local/bin:\$HOME/.local/android-sdk/platform-tools:\$PATH\"; adb" arg
    for arg in "$@"; do remote_line="$remote_line $(sh_quote "$arg")"; done
    ssh -o BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=4 "$VIA_SSH" "$remote_line"
  else
    "$ADB_BIN" "$@"
  fi
}
adb_cmd() { adb_exec -s "$TARGET" "$@"; }
adb_ro_stream() { adb_cmd exec-out "su 0 sh -c $(sh_quote "$1")" </dev/null; }
adb_ro_text() { adb_cmd shell "su 0 sh -c $(sh_quote "$1")" </dev/null | tr -d '\r'; }

# Single-ADB-call batch existence probe (replaces N sequential round-trips).
filter_existing_ro() {
  local test_flag="$1"; shift
  local script="" p
  for p in "$@"; do script="${script}[ ${test_flag} \"$p\" ] && printf 'OK\\t%s\\n' \"$p\" || printf 'MISS\\t%s\\n' \"$p\"; "; done
  adb_ro_text "$script"
}

pull_file_ro() {
  local remote_path="$1" local_path="$2"
  mkdir -p "$(dirname "$local_path")"
  if ! adb_ro_stream "gzip -1 -c \"$remote_path\"" | gzip -dc >"$local_path.tmp"; then
    rm -f "$local_path.tmp"; echo "error: failed to pull $remote_path" >&2; return 1
  fi
  if [ ! -s "$local_path.tmp" ]; then
    rm -f "$local_path.tmp"; echo "error: pulled empty file from $remote_path" >&2; return 1
  fi
  mv -f "$local_path.tmp" "$local_path"
}

pull_tar_list_ro() {
  local local_dir="$1"; shift
  [ "$#" -gt 0 ] || return 0
  mkdir -p "$local_dir"
  local joined="" p
  for p in "$@"; do joined="$joined \"${p#/}\""; done
  adb_ro_stream "tar -C / -cf - $joined | gzip -1" | gzip -dc | tar -C "$local_dir" -xf -
}

check_connection() {
  [[ "$TARGET" == *:* ]] && adb_exec connect "$TARGET" >/dev/null
  local id_out; id_out="$(adb_ro_text "id -u")"
  [ "$id_out" = "0" ] || { echo "error: expected su 0 uid=0 on $TARGET, got: $id_out" >&2; exit 1; }
  echo "Connected read-only to $TARGET${VIA_SSH:+ via ssh:$VIA_SSH} (su uid=0 verified)"
}

pull_kernel() {
  echo "[1/7] Pulling kernel/config.gz..."
  pull_file_ro "/proc/config.gz" "$STAGE/kernel/config.gz"
}

pull_framework() {
  echo "[2/7] Pulling framework JARs..."
  local -a jars=(
    "/system/framework/framework.jar" "/system/framework/services.jar" "/system/framework/telephony-common.jar"
    "/apex/com.android.wifi/javalib/service-wifi.jar" "/apex/com.android.wifi/javalib/framework-wifi.jar"
    "/apex/com.android.tethering/javalib/framework-tethering.jar"
  )
  local st p
  while IFS=$'\t' read -r st p; do
    if [ "$st" = "OK" ]; then
      echo "  pulling $(basename "$p")..."
      pull_file_ro "$p" "$STAGE/framework/$(basename "$p")"
    else
      echo "  [missing] $p"
    fi
  done < <(filter_existing_ro -f "${jars[@]}")
}

pull_init_rc() {
  echo "[3/7] Pulling init-rc files and wpa_supplicant.conf..."
  local rc_list; rc_list="$(adb_ro_text '
    for d in /system/etc/init /vendor/etc/init /product/etc/init /system_ext/etc/init /odm/etc/init; do
      [ -d "$d" ] && find "$d" -type f -name "*.rc" 2>/dev/null
    done
    find / -maxdepth 1 -type f -name "*.rc" 2>/dev/null
    [ -f /vendor/etc/wifi/wpa_supplicant.conf ] && echo /vendor/etc/wifi/wpa_supplicant.conf
    [ -e /system/etc/wifi/wpa_supplicant.conf ] && echo /system/etc/wifi/wpa_supplicant.conf
  ' | sort -u)"
  local -a files=() batch=()
  local line count=0
  while IFS= read -r line; do [ -n "$line" ] && files+=("$line"); done <<< "$rc_list"
  echo "  Streaming ${#files[@]} init/config files..."
  printf '%s\n' "${files[@]}" >"$WORK/rc-paths.txt"
  for line in "${files[@]}"; do
    batch+=("$line"); count=$((count + 1))
    if [ "$count" -ge 40 ]; then pull_tar_list_ro "$STAGE/init-rc" "${batch[@]}"; batch=(); count=0; fi
  done
  [ "${#batch[@]}" -gt 0 ] && pull_tar_list_ro "$STAGE/init-rc" "${batch[@]}"
}

pull_re_artifacts() {
  echo "[4/7] Pulling RE binaries and APKs..."
  local -a re_files=(
    "/vendor/bin/hw/mtkfusionrild" "/vendor/lib64/libmtk-ril.so" "/vendor/lib64/librilfusion.so"
    "/vendor/lib64/vendor.mediatek.hardware.atci@1.0.so" "/vendor/lib64/libril.so" "/vendor/lib64/libmtkrilutils.so"
    "/system/app/Mifi_lianla/Mifi_lianla.apk" "/system/app/LinksField/LinksField.apk"
    "/system/bin/kted" "/system/bin/ktecmdexec" "/system/bin/netd"
  )
  local -a present=()
  local st f
  while IFS=$'\t' read -r st f; do
    if [ "$st" = "OK" ]; then present+=("$f"); else echo "  [missing] $f"; fi
  done < <(filter_existing_ro -e "${re_files[@]}")
  pull_tar_list_ro "$STAGE/re" "${present[@]}"
}

pull_bionic_closure() {
  echo "[5/7] Pulling bionic shell/network binaries and recursive DT_NEEDED .so closure..."
  local -a seed_bins=(
    "/system/bin/sh" "/system/bin/toybox" "/system/bin/iptables" "/system/bin/ip"
    "/system/bin/dnsmasq" "/system/bin/netd" "/vendor/bin/hostapd_cli" "/system/bin/linker64"
  )
  local lib_index="$WORK/remote-lib-index.txt" seed_map="$WORK/seed-map.txt"
  # Single ADB round-trip: build remote library index AND resolve all seed binaries + /system/bin/mksh check.
  local seed_probe="$WORK/seed-probe.txt"
  adb_ro_text '
    for d in /apex/com.android.runtime/lib64/bionic /apex/com.android.runtime/lib64 /apex/com.android.resolv/lib64 /apex/com.android.vndk.v30/lib64 /system/lib64/bootstrap /system/lib64 /system_ext/lib64 /vendor/lib64 /vendor/lib64/hw /product/lib64 /apex/*/lib64; do
      [ -d "$d" ] || continue
      for f in "$d"/*.so; do
        [ -e "$f" ] || continue
        printf "LIB\t%s\t%s\t%s\n" "$(basename "$f")" "$f" "$(readlink -f "$f" 2>/dev/null || echo "$f")"
      done
    done
    for b in /system/bin/sh /system/bin/toybox /system/bin/iptables /system/bin/ip /system/bin/dnsmasq /system/bin/netd /vendor/bin/hostapd_cli /system/bin/linker64; do
      [ -e "$b" ] && printf "SEED\t%s\t%s\n" "$b" "$(readlink -f "$b" 2>/dev/null || echo "$b")" || printf "SEED\t%s\tMISSING\n" "$b"
    done
    [ -e /system/bin/mksh ] && printf "MKSH\tyes\n" || printf "MKSH\tno\n"
  ' >"$seed_probe"

  awk -F'\t' '$1=="LIB"{print $2"\t"$3"\t"$4}' "$seed_probe" >"$lib_index"
  : >"$seed_map"
  local -a initial_files=()
  local kind b real_b
  while IFS=$'\t' read -r kind b real_b; do
    if [ "$kind" = "SEED" ]; then
      if [ "$real_b" = "MISSING" ]; then echo "  [missing] $b"; continue; fi
      [ "$real_b" != "$b" ] && echo "  [redirect] $b -> $real_b"
      printf '%s\t%s\n' "$b" "$real_b" >>"$seed_map"
      initial_files+=("$real_b")
    elif [ "$kind" = "MKSH" ] && [ "$b" = "no" ]; then
      echo "  [missing-expected] /system/bin/mksh (real shell is /system/bin/sh)"
    fi
  done <"$seed_probe"

  pull_tar_list_ro "$STAGE/bionic" "${initial_files[@]}"
  if [ -f "$STAGE/bionic/apex/com.android.runtime/bin/linker64" ]; then
    mkdir -p "$STAGE/bionic/system/bin"
    ln -sfn "../../apex/com.android.runtime/bin/linker64" "$STAGE/bionic/system/bin/linker64"
  fi
  [ -f "$STAGE/bionic/system/bin/iptables" ] && ln -sfn "iptables" "$STAGE/bionic/system/bin/ip6tables"

  READELF_BIN="$READELF_BIN" VIA_SSH="$VIA_SSH" python3 - "$STAGE/bionic" "$lib_index" "$seed_map" "$STAGE/bionic/ld-closure.json" "$ADB_BIN" "$TARGET" <<'PY'
import json, os, re, shlex, subprocess, sys

bionic_root, lib_index_path, seed_map_path, closure_json_path, adb_bin, target = sys.argv[1:7]
readelf_bin, via_ssh = os.environ["READELF_BIN"], os.environ.get("VIA_SSH", "")
DIR_PRIORITY = [
    "/apex/com.android.runtime/lib64/bionic", "/apex/com.android.runtime/lib64",
    "/system/lib64/bootstrap", "/system/lib64", "/system_ext/lib64",
    "/vendor/lib64", "/vendor/lib64/hw", "/product/lib64",
    "/apex/com.android.resolv/lib64", "/apex/com.android.vndk.v30/lib64",
]
PRIO_MAP = {d: i for i, d in enumerate(DIR_PRIORITY)}

candidates = {}
with open(lib_index_path, "r", encoding="utf-8") as fh:
    for raw in fh:
        parts = raw.rstrip("\n").split("\t")
        if len(parts) == 3:
            candidates.setdefault(parts[0], []).append((parts[1], parts[2]))

def resolve_soname(soname, req_path):
    entries = candidates.get(soname)
    if not entries:
        return None
    req_vendor = req_path.startswith("/vendor/")
    def key(item):
        p = item[0]
        pen = 0 if (req_vendor and p.startswith(("/vendor/", "/apex/com.android.runtime/", "/apex/com.android.vndk"))) or (not req_vendor and not p.startswith("/vendor/")) else 1
        return (pen, PRIO_MAP.get(os.path.dirname(p), len(DIR_PRIORITY)), p)
    return min(entries, key=key)

NEEDED_RE = re.compile(r"\(NEEDED\)\s+Shared library:\s+\[([^\]]+)\]")
def get_needed(local_path):
    proc = subprocess.run([readelf_bin, "-d", local_path], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, check=False)
    return NEEDED_RE.findall(proc.stdout) if proc.returncode == 0 else []

def pull_batch(remote_paths):
    if not remote_paths:
        return
    quoted = " ".join(f'"{p.lstrip("/")}"' for p in remote_paths)
    tar_cmd = f"su 0 sh -c {shlex.quote(f'tar -C / -cf - {quoted} | gzip -1')}"
    if via_ssh:
        remote_line = 'export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.local/android-sdk/platform-tools:$PATH"; ' + " ".join(shlex.quote(x) for x in ["adb", "-s", target, "exec-out", tar_cmd])
        p1_cmd = ["ssh", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4", via_ssh, remote_line]
    else:
        p1_cmd = [adb_bin, "-s", target, "exec-out", tar_cmd]
    p1 = subprocess.Popen(p1_cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
    p2 = subprocess.Popen(["gzip", "-dc"], stdin=p1.stdout, stdout=subprocess.PIPE)
    p3 = subprocess.Popen(["tar", "-C", bionic_root, "-xf", "-"], stdin=p2.stdout)
    p1.stdout.close(); p2.stdout.close()
    if p3.wait() or p2.wait() or p1.wait():
        raise RuntimeError(f"tar batch failed for {len(remote_paths)} files")

seeds = dict(line.rstrip("\n").split("\t") for line in open(seed_map_path, encoding="utf-8") if "\t" in line)
seen_real, symlinks = set(seeds.values()), {o: r for o, r in seeds.items() if o != r}
queue, deps_map, missing, round_num = list(seeds.values()), {}, {}, 0

while queue:
    round_num += 1
    needed_to_fetch = {}
    for req_path in queue:
        local_req = os.path.join(bionic_root, req_path.lstrip("/"))
        if not os.path.isfile(local_req):
            continue
        needed = get_needed(local_req)
        deps_map[req_path] = needed
        for soname in needed:
            resolved = resolve_soname(soname, req_path)
            if resolved is None:
                missing.setdefault(req_path, []).append(soname)
                continue
            cand_path, real_path = resolved
            if cand_path != real_path:
                symlinks[cand_path] = real_path
            if real_path not in seen_real:
                needed_to_fetch[real_path] = soname
    new_paths = sorted(needed_to_fetch)
    if not new_paths:
        break
    print(f"  DT_NEEDED round {round_num}: fetching {len(new_paths)} libraries...")
    for i in range(0, len(new_paths), 40):
        pull_batch(new_paths[i:i+40])
    seen_real.update(new_paths)
    queue = new_paths

for link_path, target_path in sorted(symlinks.items()):
    local_link = os.path.join(bionic_root, link_path.lstrip("/"))
    local_target = os.path.join(bionic_root, target_path.lstrip("/"))
    if os.path.exists(local_target) and not os.path.lexists(local_link):
        os.makedirs(os.path.dirname(local_link), exist_ok=True)
        os.symlink(os.path.relpath(local_target, os.path.dirname(local_link)), local_link)

report = {
    "seeds": seeds, "resolved_files_count": len(seen_real), "symlinks_count": len(symlinks),
    "missing_count": sum(len(v) for v in missing.values()), "missing": missing, "dependencies": dict(sorted(deps_map.items())),
}
with open(closure_json_path, "w", encoding="utf-8") as fh:
    json.dump(report, fh, indent=2); fh.write("\n")
print(f"  DT_NEEDED closure complete: {len(seen_real)} files, {len(symlinks)} symlinks, {report['missing_count']} unresolved")
PY
}

pull_selinux() {
  echo "[6/7] Pulling selinux/policy..."
  pull_file_ro "/sys/fs/selinux/policy" "$STAGE/selinux/policy"
}

pull_sysfs_schema() {
  echo "[7/7] Collecting PII-scrubbed sysfs-schema.json..."
  local raw_schema="$WORK/sysfs-raw.txt"
  adb_ro_text '
    scan_dir() {
      base="$1"; depth="$2"; sample_mode="${3:-sample}"
      [ -d "$base" ] || { echo "MISSING_DIR|$base"; return; }
      find "$base" -maxdepth "$depth" 2>/dev/null | sort | while IFS= read -r p; do
        mode="$(stat -c "%a" "$p" 2>/dev/null || echo "?")"
        kind="$(stat -c "%F" "$p" 2>/dev/null || echo "unknown")"
        [ -L "$p" ] && kind="symlink"
        case "$kind" in
          directory|symlink) echo "ENTRY|$p|$kind|$mode|" ;;
          *)
            case "$(basename "$p")" in
              address|perm_addr|dev_id|serial|serialno|uevent|ifalias|phys_port_id|phys_switch_id|driver|product|manufacturer|modalias)
                echo "ENTRY|$p|$kind|$mode|REDACTED_KEY" ;;
              type)
                echo "ENTRY|$p|$kind|$mode|TYPE:$(timeout 1 head -c 64 "$p" 2>/dev/null | tr "\r\n\t|" "    " || echo "")" ;;
              *)
                if [ "$sample_mode" = "meta_only" ]; then echo "ENTRY|$p|$kind|$mode|PROC_SCHEMA"
                elif [ -r "$p" ]; then echo "ENTRY|$p|$kind|$mode|SAMPLE:$(timeout 1 head -c 96 "$p" 2>/dev/null | tr "\r\n\t|" "    " || echo "")"
                else echo "ENTRY|$p|$kind|$mode|UNREADABLE"; fi ;;
            esac ;;
        esac
      done
    }
    for spec in "/sys/class/power_supply:2:sample" "/sys/class/power_supply/battery:1:sample" "/sys/class/power_supply/charger:1:sample" "/sys/class/power_supply/ac:1:sample" "/sys/class/power_supply/usb:1:sample" "/sys/class/thermal:2:sample" "/sys/devices/platform/charger:1:sample" "/sys/class/dual_role_usb:2:sample" "/sys/class/net:2:sample" "/sys/class/net/ap0:2:sample" "/sys/class/net/wlan0:2:sample" "/sys/class/net/eth0:2:sample" "/sys/class/net/rndis0:2:sample" "/sys/class/net/ccmni1:2:sample" "/proc/driver/thermal:1:meta_only" "/proc/net/wlan:1:meta_only"; do
      IFS=":" read -r d depth mode <<EOF
$spec
EOF
      scan_dir "$d" "$depth" "$mode"
    done
    for f in /proc/loadavg /proc/stat /proc/meminfo /proc/net/dev /proc/version /proc/self/status /proc/self/statm; do
      [ -e "$f" ] && echo "ENTRY|$f|proc_file|$(stat -c "%a" "$f" 2>/dev/null || echo "?")|PROC_SCHEMA" || echo "MISSING_FILE|$f"
    done
    echo "MEMINFO_KEYS|$(awk -F: "{print \$1}" /proc/meminfo 2>/dev/null | tr "\n" ",")"
    echo "NETDEV_IFACES|$(awk -F: "NR>2{gsub(/ /,\"\",\$1); print \$1}" /proc/net/dev 2>/dev/null | tr "\n" ",")"
    echo "SELINUX_ENFORCE|$(getenforce 2>/dev/null || echo unknown)"
  ' >"$raw_schema"

  python3 - "$raw_schema" "$STAGE/sysfs-schema.json" <<'PY'
import json, re, sys

raw_path, out_path = sys.argv[1:3]
MAC_RE = re.compile(r"\b[0-9a-fA-F]{2}(?::[0-9a-fA-F]{2}){5}\b")
HEX_ADDR_RE = re.compile(r"\b0x[0-9a-fA-F]{6,}\b")
LONG_DIGITS_RE = re.compile(r"\b\d{12,}\b")
INT_RE, FLOAT_RE = re.compile(r"^-?\d+$"), re.compile(r"^-?\d+\.\d+$")
SAFE_TYPE_RE = re.compile(r"^[A-Za-z0-9._-]{1,40}$")
SENSITIVE = {"address", "perm_addr", "serial", "serialno", "imei", "meid", "iccid", "imsi", "eid", "uevent", "dev_id", "phys_port_id", "phys_switch_id"}

def classify_value(path, tag):
    if path.rsplit("/", 1)[-1].lower() in SENSITIVE or tag == "REDACTED_KEY": return {"value_type": "redacted"}
    if tag == "UNREADABLE": return {"value_type": "unreadable"}
    if tag == "PROC_SCHEMA": return {"value_type": "proc_schema"}
    if tag == "TYPE:": return {"value_type": "empty"}
    if tag.startswith("TYPE:"):
        v = tag[5:].strip()
        return {"value_type": "enum_str", "type_label": v} if SAFE_TYPE_RE.match(v) and not LONG_DIGITS_RE.search(v) and not MAC_RE.search(v) else {"value_type": "str_redacted"}
    if not tag.startswith("SAMPLE:"): return {"value_type": "unknown"}
    s = tag[7:].strip()
    if not s: return {"value_type": "empty"}
    if MAC_RE.search(s): return {"value_type": "mac_redacted"}
    if LONG_DIGITS_RE.search(s): return {"value_type": "long_numeric_redacted"}
    if HEX_ADDR_RE.search(s): return {"value_type": "hex_redacted"}
    if INT_RE.match(s): return {"value_type": "int"}
    if FLOAT_RE.match(s): return {"value_type": "float"}
    if "=" in s:
        keys = sorted({t.split("=", 1)[0].strip() for t in s.split() if "=" in t and re.match(r"^[A-Za-z0-9_.-]{1,32}$", t.split("=", 1)[0].strip())})
        return {"value_type": "key_value", "keys": keys}
    if s.lower() in {"0", "1", "true", "false", "yes", "no", "enabled", "disabled"}: return {"value_type": "bool"}
    return {"value_type": "str", "length_bucket": "short" if re.match(r"^[A-Za-z][A-Za-z0-9 _./:-]{0,31}$", s) else "other"}

nodes, missing, meminfo_keys, netdev_ifaces, selinux_enforce = {}, [], [], [], "unknown"
for line in open(raw_path, encoding="utf-8", errors="replace"):
    line = line.rstrip("\n")
    if line.startswith(("MISSING_DIR|", "MISSING_FILE|")): missing.append(line.split("|", 1)[1])
    elif line.startswith("MEMINFO_KEYS|"): meminfo_keys = sorted(k for k in line.split("|", 1)[1].split(",") if k)
    elif line.startswith("NETDEV_IFACES|"): netdev_ifaces = sorted(k for k in line.split("|", 1)[1].split(",") if k)
    elif line.startswith("SELINUX_ENFORCE|"): selinux_enforce = line.split("|", 1)[1].strip() or "unknown"
    elif line.startswith("ENTRY|"):
        parts = line.split("|", 4)
        if len(parts) == 5 and parts[1] not in nodes:
            _, p, kind, mode, tag = parts
            entry = {"kind": kind, "mode": mode}
            if kind not in {"directory", "symlink"}: entry.update(classify_value(p, tag))
            nodes[p] = entry

thermal_zones = {m.group(1): nodes[p]["type_label"] for p in sorted(nodes) if (m := re.match(r"^/sys/class/thermal/(thermal_zone\d+)/type$", p)) and "type_label" in nodes[p]}
doc = {
    "schema_version": 1, "pii_scrubbed": True, "selinux_enforce": selinux_enforce, "node_count": len(nodes),
    "missing_paths": sorted(set(missing)), "thermal_zone_types": thermal_zones, "proc_meminfo_keys": meminfo_keys,
    "proc_net_dev_ifaces": netdev_ifaces, "nodes": dict(sorted(nodes.items())),
}
serialized = json.dumps(doc, indent=2) + "\n"
if MAC_RE.search(serialized): raise SystemExit("error: PII check failed: MAC address pattern found in sysfs-schema.json")
if re.search(r"\b\d{14,}\b", serialized): raise SystemExit("error: PII check failed: 14+ digit identifier found in sysfs-schema.json")
with open(out_path, "w", encoding="utf-8") as fh: fh.write(serialized)
print(f"  Wrote sysfs-schema.json: {len(nodes)} nodes, {len(thermal_zones)} thermal zones, selinux={selinux_enforce}")
PY
}

write_checksums() {
  echo "Writing SHA256SUMS..."
  (cd "$DEST" && find . -type f ! -path './SHA256SUMS' ! -path './SHA256SUMS.tmp' ! -path './images/*' -print0 | sort -z | xargs -0 sha256sum >"$WORK/SHA256SUMS.tmp")
  mv -f "$WORK/SHA256SUMS.tmp" "$DEST/SHA256SUMS"
}

pull_images() {
  echo "[images] Resolving active read-only dm-verity block devices..."
  local img_dir="$DEST/images" mounts spec mount_pt out_name expected_prefix
  mkdir -p "$img_dir"
  mounts="$(adb_ro_text 'mount')"
  for spec in "/:system.img:system" "/vendor:vendor.img:vendor" "/product:product.img:product"; do
    IFS=':' read -r mount_pt out_name expected_prefix <<< "$spec"
    local line dev opts dm_name size_bytes actual_bytes
    line="$(printf '%s\n' "$mounts" | awk -v mp="$mount_pt" '$3 == mp {print; exit}')"
    [ -n "$line" ] || { echo "error: could not find mount entry for $mount_pt" >&2; exit 1; }
    dev="$(printf '%s\n' "$line" | awk '{print $1}')"
    opts="$(printf '%s\n' "$line" | awk '{print $6}')"
    case "$dev" in /dev/block/dm-[0-9]*) ;; *) echo "error: refusing non-dm-verity device $dev for $mount_pt" >&2; exit 1 ;; esac
    case "$opts" in "(ro,"*|"(ro)") ;; *) echo "error: refusing non-read-only mount $mount_pt ($opts)" >&2; exit 1 ;; esac
    dm_name="$(adb_ro_text "cat /sys/block/$(basename "$dev")/dm/name")"
    case "$dm_name" in "$expected_prefix"*) ;; *) echo "error: refusing unexpected dm name '$dm_name' for $mount_pt" >&2; exit 1 ;; esac
    size_bytes="$(adb_ro_text "blockdev --getsize64 $dev")"
    echo "  Streaming $mount_pt ($dev, $dm_name, ${size_bytes} bytes) -> images/$out_name"
    adb_ro_stream "gzip -1 -c $dev" | gzip -dc >"$img_dir/$out_name.tmp"
    actual_bytes="$(wc -c <"$img_dir/$out_name.tmp" | tr -d '[:space:]')"
    [ "$actual_bytes" = "$size_bytes" ] || { echo "error: size mismatch for $out_name: got $actual_bytes, expected $size_bytes" >&2; rm -f "$img_dir/$out_name.tmp"; exit 1; }
    mv -f "$img_dir/$out_name.tmp" "$img_dir/$out_name"
  done
  (cd "$img_dir" && sha256sum system.img vendor.img product.img >SHA256SUMS.tmp && mv -f SHA256SUMS.tmp SHA256SUMS)
  echo "  Images verified and checksummed in $img_dir/SHA256SUMS"
}

WORK="$(mktemp -d "$TMPDIR/pull-oem.XXXXXX")"
STAGE="$WORK/stage"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$DEST" "$STAGE"
check_connection
pull_kernel; pull_framework; pull_init_rc; pull_re_artifacts; pull_bionic_closure; pull_selinux; pull_sysfs_schema
for sub in kernel framework init-rc bionic re selinux; do rm -rf "$DEST/$sub" && mv "$STAGE/$sub" "$DEST/$sub"; done
mv -f "$STAGE/sysfs-schema.json" "$DEST/sysfs-schema.json"
write_checksums
[ "$INCLUDE_IMAGES" -eq 1 ] && pull_images
echo "Done: $DEST"
