#!/bin/sh
set -u

DATA_DIR="${LINKLAN_DATA_DIR:-/data/local/linklan-agent}"
SYSFS_ROOT="${LINKLAN_SYSFS_ROOT:-/sys}"
BIN_DIR="${LINKLAN_BIN_DIR:-}"
WLAN_PROC_DIR="${LINKLAN_WLAN_PROC_DIR:-/proc/net/wlan}"

while [ "$#" -gt 0 ]; do
    case "$1" in
        --data-dir) DATA_DIR="$2"; shift 2 ;;
        --sysfs-root) SYSFS_ROOT="$2"; shift 2 ;;
        --bin-dir) BIN_DIR="$2"; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

if [ -n "$BIN_DIR" ]; then
    export PATH="$BIN_DIR:$PATH"
fi

STATE_DIR="$DATA_DIR/state"

stop_pid_file() {
    pid_file="$1"
    if [ -f "$pid_file" ]; then
        pid="$(tr -d ' \r\n' <"$pid_file" 2>/dev/null || true)"
        if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
            kill -TERM "$pid" 2>/dev/null || true
            sleep 1
            kill -KILL "$pid" 2>/dev/null || true
        fi
    fi
}

stop_pid_file "$STATE_DIR/supervisor.pid"
stop_pid_file "$STATE_DIR/agent.pid"
for pid_file in "$DATA_DIR"/plugins/*/state/*.pid "$DATA_DIR"/vpn/*/*.pid "$DATA_DIR"/wireguard/*.pid; do
    [ ! -L "$pid_file" ] && [ -f "$pid_file" ] || continue
    stop_pid_file "$pid_file"
    rm -f "$pid_file" 2>/dev/null || true
done
ip link del wg0 2>/dev/null || true
if [ -x "$DATA_DIR/tailscale/tailscale" ]; then
    "$DATA_DIR/tailscale/tailscale" --socket="$DATA_DIR/tailscale/tailscaled.sock" down >/dev/null 2>&1 || true
elif command -v tailscale >/dev/null 2>&1; then
    tailscale --socket="$DATA_DIR/tailscale/tailscaled.sock" down >/dev/null 2>&1 || true
elif command -v tailscaled >/dev/null 2>&1 && tailscaled --version 2>/dev/null | grep -q -- '-sim'; then
    tailscaled down >/dev/null 2>&1 || true
fi
stop_pid_file "$DATA_DIR/tailscale/tailscaled.pid"
rm -f "$DATA_DIR/tailscale/tailscaled.sock" "$DATA_DIR/tailscale/tailscaled.pid" 2>/dev/null || true
if [ "$DATA_DIR" = "/data/local/linklan-agent" ] && command -v pkill >/dev/null 2>&1; then
    pkill -TERM -f "linklan-agent/start.sh" 2>/dev/null || true
    pkill -TERM -x linklan-agent 2>/dev/null || true
    pkill -TERM -x tailscaled 2>/dev/null || true
fi

flush_iptables_table() {
    tool="$1"
    table="$2"
    rules="$($tool -t "$table" -S 2>/dev/null || true)"
    [ -n "$rules" ] || return 0
    printf '%s\n' "$rules" | while IFS= read -r line; do
        case "$line" in
            -A\ *LINKLAN_*)
                del_args="$(printf '%s' "$line" | sed 's/^-A /-D /')"
                printf '%s\n' "$del_args" | xargs "$tool" -t "$table" 2>/dev/null || true
                ;;
        esac
    done
    printf '%s\n' "$rules" | while IFS= read -r line; do
        case "$line" in
            -N\ LINKLAN_*)
                read -r _ ch _ <<EOF
$line
EOF
                [ -n "${ch:-}" ] || continue
                $tool -t "$table" -F "$ch" 2>/dev/null || true
                $tool -t "$table" -X "$ch" 2>/dev/null || true
                ;;
        esac
    done
}

for tbl in filter nat mangle raw; do
    flush_iptables_table iptables "$tbl"
done
for tbl in filter mangle raw; do
    flush_iptables_table ip6tables "$tbl"
done

if command -v tc >/dev/null 2>&1; then
    for iface in ap0 rndis0 eth0 ccmni0 ccmni1 wlan0 wg0; do
        tc qdisc del dev "$iface" root 2>/dev/null || true
    done
fi

iptables -D INPUT -p tcp --dport 8882 -j DROP 2>/dev/null || true
iptables -D INPUT -i ap0 -p tcp --dport 8882 -j DROP 2>/dev/null || true
iptables -D INPUT -i rndis0 -p tcp --dport 8882 -j DROP 2>/dev/null || true
for tbl in iptables ip6tables; do
    "$tbl" -D INPUT -i lo -p tcp --dport 5555 -j ACCEPT 2>/dev/null || true
    "$tbl" -D INPUT -i tailscale0 -p tcp --dport 5555 -j ACCEPT 2>/dev/null || true
    "$tbl" -D INPUT -p tcp --dport 5555 -j DROP 2>/dev/null || true
done
iptables -D tetherctrl_FORWARD -i ap0 -o tailscale0 -j ACCEPT 2>/dev/null || true
iptables -D tetherctrl_FORWARD -i tailscale0 -o ap0 -j ACCEPT 2>/dev/null || true
iptables -D tetherctrl_FORWARD -i rndis0 -o tailscale0 -j ACCEPT 2>/dev/null || true
iptables -D tetherctrl_FORWARD -i tailscale0 -o rndis0 -j ACCEPT 2>/dev/null || true
iptables -D tetherctrl_FORWARD -i eth0 -o tailscale0 -j ACCEPT 2>/dev/null || true
iptables -D tetherctrl_FORWARD -i tailscale0 -o eth0 -j ACCEPT 2>/dev/null || true
iptables -t nat -D POSTROUTING -o tailscale0 -j MASQUERADE 2>/dev/null || true

doh_ports="5354 5353"
if [ -n "${LINKLAN_DOH_PORT:-}" ]; then
    case " $doh_ports " in
        *" $LINKLAN_DOH_PORT "*) ;;
        *) doh_ports="$doh_ports $LINKLAN_DOH_PORT" ;;
    esac
fi
if [ -f "$STATE_DIR/doh_port" ]; then
    dp="$(tr -d ' \r\n' <"$STATE_DIR/doh_port" 2>/dev/null || true)"
    case " $doh_ports " in
        *" $dp "*) ;;
        *) [ -n "$dp" ] && doh_ports="$doh_ports $dp" ;;
    esac
fi
for p in $doh_ports; do
    for iface in ap0 rndis0 eth0; do
        for proto in udp tcp; do
            iptables -t nat -D PREROUTING -i "$iface" -p "$proto" --dport 53 -j REDIRECT --to-ports "$p" 2>/dev/null || true
        done
    done
    for proto in udp tcp; do
        for iface in ap0 rndis0 eth0 lo; do
            iptables -D INPUT -i "$iface" -p "$proto" --dport "$p" -j ACCEPT 2>/dev/null || true
        done
        iptables -D INPUT -p "$proto" --dport "$p" -j ACCEPT 2>/dev/null || true
    done
done

for iface in ap0 rndis0 eth0; do
    for wan in ccmni0 ccmni1 wlan0 eth0; do
        [ "$iface" = "$wan" ] && continue
        ip6tables -D FORWARD -i "$iface" -o "$wan" -j DROP 2>/dev/null || true
        ip6tables -D FORWARD -i "$wan" -o "$iface" -j DROP 2>/dev/null || true
    done
    for proto in udp tcp; do
        ip6tables -D FORWARD -i "$iface" -p "$proto" --dport 53 -j DROP 2>/dev/null || true
    done
done

cleanup_ip_rules() {
    family="$1"
    ip "$family" rule show 2>/dev/null | while IFS= read -r line; do
        pref="${line%%:*}"
        case "$line" in
            *"fwmark 0x80000"*|*"lookup tailscale"*)
                ip "$family" rule del pref "$pref" 2>/dev/null || true
                ;;
            *)
                case "$pref" in
                    5[0-9][0-9][0-9]|17500)
                        ip "$family" rule del pref "$pref" 2>/dev/null || true
                        ;;
                esac
                ;;
        esac
    done
}
cleanup_ip_rules -4
cleanup_ip_rules -6
ip -4 rule del pref 17500 2>/dev/null || true
ip -6 rule del pref 17500 2>/dev/null || true

CHG_DIR="$SYSFS_ROOT/devices/platform/charger"
if [ -e "$CHG_DIR/enable_sc" ]; then
    printf '0\n' >"$CHG_DIR/enable_sc" 2>/dev/null || true
fi
if [ -e "$CHG_DIR/sc_etime" ]; then
    printf '80000\n' >"$CHG_DIR/sc_etime" 2>/dev/null || true
fi
if [ -e "$CHG_DIR/sc_tuisoc" ]; then
    printf '80\n' >"$CHG_DIR/sc_tuisoc" 2>/dev/null || true
fi

BASE_FILE="$STATE_DIR/tether_offload_base"
if [ -f "$BASE_FILE" ]; then
    base_val="$(tr -d ' \r\n' <"$BASE_FILE" 2>/dev/null || echo null)"
    if [ -z "$base_val" ] || [ "$base_val" = "null" ]; then
        settings delete global tether_offload_disabled 2>/dev/null || true
    else
        settings put global tether_offload_disabled "$base_val" 2>/dev/null || true
    fi
fi

WIFI_BASE_FILE="$STATE_DIR/wifi_on_base"
if [ -f "$WIFI_BASE_FILE" ]; then
    wifi_base="$(tr -d ' \r\n' <"$WIFI_BASE_FILE" 2>/dev/null || true)"
    if [ "$wifi_base" = "1" ]; then
        settings put global wifi_on 1 2>/dev/null || true
        cmd wifi set-wifi-enabled enabled >/dev/null 2>&1 || true
    elif [ "$wifi_base" = "0" ]; then
        cmd wifi set-wifi-enabled disabled >/dev/null 2>&1 || true
        settings put global wifi_on 0 2>/dev/null || true
    elif [ -n "$wifi_base" ] && [ "$wifi_base" != "null" ]; then
        settings put global wifi_on "$wifi_base" 2>/dev/null || true
    fi
fi

LCD_BASE_FILE="$STATE_DIR/lcd_settings_base"
if [ -f "$LCD_BASE_FILE" ]; then
    while IFS='=' read -r k v; do
        k="$(printf '%s' "$k" | tr -d ' \r\n')"
        v="$(printf '%s' "$v" | tr -d ' \r\n')"
        case "$k" in
            screen_brightness|screen_brightness_mode|screen_off_timeout)
                if [ -z "$v" ] || [ "$v" = "null" ]; then
                    settings delete system "$k" 2>/dev/null || true
                else
                    settings put system "$k" "$v" 2>/dev/null || true
                fi
                ;;
        esac
    done <"$LCD_BASE_FILE"
fi

am broadcast -a com.openlinklan.bootstub.ACTION_SET_ETH_TETHER -n com.openlinklan.bootstub/.ControlReceiver --ez enabled false >/dev/null 2>&1 || true
setprop persist.vendor.service.atci.sim 0 2>/dev/null || true
setprop sys.kte.exec.su "" 2>/dev/null || true
for p in kte.softap.ap_isolate kte.softap.force_band kte.softap.hw_mode kte.softap.channel_width; do
    setprop "$p" "" 2>/dev/null || true
done
if [ -e "$WLAN_PROC_DIR/autoPerfCfg" ]; then
    printf 'ForceEnable:0\n' >"$WLAN_PROC_DIR/autoPerfCfg" 2>/dev/null || true
fi
FD_BASE_JSON="$STATE_DIR/fd_base.json"
if [ -f "$FD_BASE_JSON" ]; then
    fd_flat="$(tr '\r\n' '  ' <"$FD_BASE_JSON" 2>/dev/null || true)"
    for pair in "fd_off_counter:persist.vendor.radio.fd.off.counter" "fd_off_r8_counter:persist.vendor.radio.fd.off.r8.counter"; do
        jkey="${pair%%:*}"
        prop="${pair#*:}"
        val="$(printf '%s\n' "$fd_flat" | sed -n "s/.*\"${jkey}\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p")"
        if [ -z "$val" ]; then
            val="$(printf '%s\n' "$fd_flat" | sed -n "s/.*\"${jkey}\"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p")"
        fi
        if [ -n "$val" ]; then
            setprop "$prop" "$val" 2>/dev/null || true
        elif printf '%s\n' "$fd_flat" | grep -q "\"${jkey}\"[[:space:]]*:[[:space:]]*\(\"\"\|null\)"; then
            setprop "$prop" "" 2>/dev/null || true
        fi
    done
elif [ -f "$STATE_DIR/fd_base" ]; then
    while IFS='=' read -r k v; do
        k="$(printf '%s' "$k" | tr -d ' \r\n')"
        v="$(printf '%s' "$v" | tr -d ' \r\n')"
        case "$k" in
            fd_off_counter|persist.vendor.radio.fd.off.counter)
                [ "$v" = "null" ] && v=""
                setprop persist.vendor.radio.fd.off.counter "$v" 2>/dev/null || true
                ;;
            fd_off_r8_counter|persist.vendor.radio.fd.off.r8.counter)
                [ "$v" = "null" ] && v=""
                setprop persist.vendor.radio.fd.off.r8.counter "$v" 2>/dev/null || true
                ;;
        esac
    done <"$STATE_DIR/fd_base"
fi
if [ -f "$STATE_DIR/dev_adb_tailscale" ]; then
    cur_adb_port="$(getprop service.adb.tcp.port 2>/dev/null | tr -d ' \r\n' || true)"
    if [ "$cur_adb_port" = "5555" ]; then
        setprop service.adb.tcp.port "" 2>/dev/null || true
        setprop ctl.restart adbd 2>/dev/null || true
    fi
fi

cmd package set-home-activity com.android.launcher3/.uioverrides.QuickstepLauncher 2>/dev/null || true
pm uninstall com.openlinklan.lcd 2>/dev/null || true
pm uninstall com.openlinklan.bootstub 2>/dev/null || true

if [ -f "$STATE_DIR/disabled_packages.list" ]; then
    # Restore every disabled APK across Tier 1/2/3 (including opt-in systemui, ims, se, media provider).
    while IFS= read -r pkg || [ -n "$pkg" ]; do
        pkg="$(printf '%s' "$pkg" | tr -d ' \r\n')"
        [ -n "$pkg" ] || continue
        pm enable "$pkg" 2>/dev/null || true
    done <"$STATE_DIR/disabled_packages.list"
fi

if [ -f "$STATE_DIR/stopped_services.list" ]; then
    # Restore every stopped init service across Tier 1/2/3 (including zygote_secondary, vibrator, secure element HAL) via ctl.start.
    while IFS= read -r svc || [ -n "$svc" ]; do
        svc="$(printf '%s' "$svc" | tr -d ' \r\n')"
        [ -n "$svc" ] || continue
        setprop ctl.start "$svc" 2>/dev/null || true
    done <"$STATE_DIR/stopped_services.list"
fi

AGENT_BIN=""
for cand in "$DATA_DIR/slots/a/linklan-agent" "$DATA_DIR/slots/b/linklan-agent"; do
    if [ -x "$cand" ]; then
        AGENT_BIN="$cand"
        break
    fi
done
if [ -n "$AGENT_BIN" ]; then
    "$AGENT_BIN" --rf-restore-defaults --rild-socket "${LINKLAN_RILD_SOCKET:-/dev/socket/rild-atci}" >/dev/null 2>&1 || true
fi
rm -f "$STATE_DIR/rf_rollback.json" "$STATE_DIR/rf_map.json" \
    "$STATE_DIR/esim_meta.json" "$STATE_DIR/rf_history.json" \
    "$STATE_DIR/scenes.json" "$STATE_DIR/alerts.json" 2>/dev/null || true

rm -f "$DATA_DIR/lcd.token" "$DATA_DIR/stub.token" 2>/dev/null || true
rm -rf "$DATA_DIR" 2>/dev/null || true
exit 0
