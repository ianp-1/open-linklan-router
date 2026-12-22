#!/bin/sh
set -eu

DATA_DIR="${LINKLAN_DATA_DIR:-/data/local/linklan-agent}"
BIN_DIR="${LINKLAN_BIN_DIR:-/system/bin}"
SYSFS_ROOT="${LINKLAN_SYSFS_ROOT:-/sys}"
RILD_SOCKET="${LINKLAN_RILD_SOCKET:-/dev/socket/rild-atci}"
LISTEN_ADDR="${LINKLAN_LISTEN:-0.0.0.0:9090}"
TRIAL_TIMEOUT_S="${LINKLAN_TRIAL_TIMEOUT_S:-60}"
DAEMONIZE=0
MOCK_FLAG=0
ALLOW_LAN_FLAG=0
OTA_URL=""
OTA_PUBKEY=""
SMDP_URL=""
CA_DER=""
DOH_LISTEN=""
TLS_LISTEN="${LINKLAN_TLS_LISTEN:-}"

while [ "$#" -gt 0 ]; do
    case "$1" in
        --daemon) DAEMONIZE=1; shift ;;
        --foreground) DAEMONIZE=0; shift ;;
        --data-dir) DATA_DIR="$2"; shift 2 ;;
        --bin-dir) BIN_DIR="$2"; shift 2 ;;
        --sysfs-root) SYSFS_ROOT="$2"; shift 2 ;;
        --rild-socket) RILD_SOCKET="$2"; shift 2 ;;
        --listen) LISTEN_ADDR="$2"; shift 2 ;;
        --trial-timeout-s) TRIAL_TIMEOUT_S="$2"; shift 2 ;;
        --mock) MOCK_FLAG=1; shift ;;
        --allow-lan-hosts) ALLOW_LAN_FLAG=1; shift ;;
        --ota-url) OTA_URL="$2"; shift 2 ;;
        --ota-pubkey) OTA_PUBKEY="$2"; shift 2 ;;
        --smdp-url) SMDP_URL="$2"; shift 2 ;;
        --ca-der) CA_DER="$2"; shift 2 ;;
        --doh-listen) DOH_LISTEN="$2"; shift 2 ;;
        --tls-listen) TLS_LISTEN="$2"; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

export PATH="$BIN_DIR:$PATH"
STATE_DIR="$DATA_DIR/state"
SLOTS_DIR="$DATA_DIR/slots"
TS_DIR="$DATA_DIR/tailscale"
IPC_DIR="$DATA_DIR/ipc"

mkdir -p "$SLOTS_DIR/a" "$SLOTS_DIR/b" "$STATE_DIR" "$TS_DIR" "$IPC_DIR"
chmod 755 "$DATA_DIR" 2>/dev/null || true
chmod 700 "$STATE_DIR" "$TS_DIR" 2>/dev/null || true
chmod 770 "$IPC_DIR" 2>/dev/null || true
chown root:system "$IPC_DIR" 2>/dev/null || true

build_and_spawn() {
    mode="$1"
    target="$2"
    set -- "$target" \
        --listen "$LISTEN_ADDR" \
        --data-dir "$DATA_DIR" \
        --bin-dir "$BIN_DIR" \
        --sysfs-root "$SYSFS_ROOT" \
        --rild-socket "$RILD_SOCKET" \
        --trial-timeout-s "$TRIAL_TIMEOUT_S"
    [ "$MOCK_FLAG" -eq 1 ] && set -- "$@" --mock
    [ "$ALLOW_LAN_FLAG" -eq 1 ] && set -- "$@" --allow-lan-hosts
    [ -n "$OTA_URL" ] && set -- "$@" --ota-url "$OTA_URL"
    [ -n "$OTA_PUBKEY" ] && set -- "$@" --ota-pubkey "$OTA_PUBKEY"
    [ -n "$SMDP_URL" ] && set -- "$@" --smdp-url "$SMDP_URL"
    [ -n "$CA_DER" ] && set -- "$@" --ca-der "$CA_DER"
    [ -n "$DOH_LISTEN" ] && set -- "$@" --doh-listen "$DOH_LISTEN"
    [ -n "$TLS_LISTEN" ] && set -- "$@" --tls-listen "$TLS_LISTEN"
    case "$mode" in
        setsid) (setsid "$@" </dev/null >>"$LOG_FILE" 2>&1 &) ;;
        nohup) (nohup "$@" </dev/null >>"$LOG_FILE" 2>&1 &) ;;
        *)
            "$@" 9>&- &
            AGENT_PID=$!
            write_atomic "$STATE_DIR/agent.pid" "$AGENT_PID" 600
            ;;
    esac
}

if [ "$DAEMONIZE" -eq 1 ] && [ "${LINKLAN_SUPERVISOR_DAEMONIZED:-0}" != "1" ]; then
    export LINKLAN_SUPERVISOR_DAEMONIZED=1
    LOG_FILE="$STATE_DIR/supervisor.log"
    if command -v setsid >/dev/null 2>&1; then
        build_and_spawn setsid "$0"
    else
        build_and_spawn nohup "$0"
    fi
    exit 0
fi

maybe_sync() {
    [ "${LINKLAN_FAST_SYNC:-0}" = "1" ] || sync 2>/dev/null || true
}

write_atomic() {
    target="$1"
    val="$2"
    mode="${3:-600}"
    tmp="${target}.tmp.$$"
    (
        case "$mode" in
            640|750) umask 027 ;;
            660|770) umask 007 ;;
            *) umask 077 ;;
        esac
        printf '%s\n' "$val" >"$tmp"
        chmod "$mode" "$tmp" 2>/dev/null || true
    )
    maybe_sync
    mv -f "$tmp" "$target"
    chmod "$mode" "$target" 2>/dev/null || true
    maybe_sync
}

gen_token() {
    if [ -r /dev/urandom ] && command -v od >/dev/null 2>&1; then
        od -An -tx1 -N32 /dev/urandom | tr -d ' \n'
    elif [ -r /dev/urandom ] && command -v sha256sum >/dev/null 2>&1; then
        head -c 64 /dev/urandom | sha256sum | cut -d' ' -f1
    else
        printf '%s%s' "$$" "$(date +%s 2>/dev/null || echo 1)"
    fi
}

ensure_loopback_token() {
    tok_path="$1"
    if [ ! -s "$tok_path" ]; then
        tok="$(gen_token)"
        write_atomic "$tok_path" "$tok" 640
    else
        chmod 640 "$tok_path" 2>/dev/null || true
    fi
    chown root:system "$tok_path" 2>/dev/null || true
}

ensure_loopback_token "$DATA_DIR/lcd.token"
ensure_loopback_token "$DATA_DIR/stub.token"
if [ ! -s "$STATE_DIR/active_slot" ]; then
    write_atomic "$STATE_DIR/active_slot" "a" 600
fi

LOCK_FILE="$STATE_DIR/supervisor.lock"
run_supervisor() {
if command -v flock >/dev/null 2>&1; then
    flock -n 9 || exit 0
elif command -v toybox >/dev/null 2>&1; then
    toybox flock -n 9 || exit 0
fi

write_atomic "$STATE_DIR/supervisor.pid" "$$" 600

arm_dev_adb_tailscale() {
    [ -f "$STATE_DIR/dev_adb_tailscale" ] || return 0
    for tbl in iptables ip6tables; do
        command -v "$tbl" >/dev/null 2>&1 || continue
        "$tbl" -D INPUT -i lo -p tcp --dport 5555 -j ACCEPT 2>/dev/null || true
        "$tbl" -D INPUT -i tailscale0 -p tcp --dport 5555 -j ACCEPT 2>/dev/null || true
        "$tbl" -D INPUT -p tcp --dport 5555 -j DROP 2>/dev/null || true
        "$tbl" -I INPUT -p tcp --dport 5555 -j DROP 2>/dev/null || true
        "$tbl" -I INPUT -i tailscale0 -p tcp --dport 5555 -j ACCEPT 2>/dev/null || true
        "$tbl" -I INPUT -i lo -p tcp --dport 5555 -j ACCEPT 2>/dev/null || true
    done
    if command -v getprop >/dev/null 2>&1 && command -v setprop >/dev/null 2>&1; then
        cur_port="$(getprop service.adb.tcp.port 2>/dev/null | tr -d ' \r\n' || true)"
        if [ "$cur_port" != "5555" ]; then
            setprop service.adb.tcp.port 5555 2>/dev/null || true
            setprop ctl.restart adbd 2>/dev/null || true
        fi
    fi
}
arm_dev_adb_tailscale

trim_idle_bootstub() {
    # Release boot-stub's idle ART heap/caches after boot handoff without marking
    # the package stopped: `am send-trim-memory` + `am kill` only affect cached
    # background processes and keep LOCKED_BOOT_COMPLETED, SMS_RECEIVED, and
    # ControlReceiver broadcasts working (unlike `am force-stop`, which sets
    # FLAG_STOPPED and suppresses implicit/boot broadcasts).
    if command -v am >/dev/null 2>&1; then
        am send-trim-memory com.openlinklan.bootstub COMPLETE >/dev/null 2>&1 || true
        am kill com.openlinklan.bootstub >/dev/null 2>&1 || true
    fi
}

apply_package_protections() {
    # Keep com.openlinklan.bootstub eligible for Direct Boot (LOCKED_BOOT_COMPLETED),
    # SMS_RECEIVED, and on-demand ControlReceiver IPC under MediaTek DuraSpeed + Doze.
    # These whitelists prevent broadcast suppression without forcing permanent RAM
    # residency (boot-stub has no Activity/Service and android:persistent is unset).
    for pkg in com.openlinklan.bootstub com.openlinklan.lcd; do
        if command -v dumpsys >/dev/null 2>&1; then
            dumpsys deviceidle whitelist +"$pkg" >/dev/null 2>&1 || true
        fi
        if command -v appops >/dev/null 2>&1; then
            appops set "$pkg" RUN_ANY_IN_BACKGROUND allow >/dev/null 2>&1 || true
            appops set "$pkg" RUN_IN_BACKGROUND allow >/dev/null 2>&1 || true
        fi
    done
    if command -v dumpsys >/dev/null 2>&1; then
        dumpsys duraspeed addwhitelist com.openlinklan.bootstub com.openlinklan.lcd >/dev/null 2>&1 || true
    fi
    trim_idle_bootstub
}

protect_android_packages() {
    [ "$MOCK_FLAG" -eq 0 ] || return 0
    [ -f /system/build.prop ] || return 0
    apply_package_protections
    if command -v dumpsys >/dev/null 2>&1 && ! dumpsys duraspeed config 2>/dev/null | grep -q "com.openlinklan.bootstub"; then
        (
            i=0
            while [ "$i" -lt 4 ]; do
                sleep 15
                apply_package_protections
                if dumpsys duraspeed config 2>/dev/null | grep -q "com.openlinklan.bootstub"; then
                    break
                fi
                i=$((i + 1))
            done
        ) 9>&- </dev/null >/dev/null 2>&1 &
    fi
}
protect_android_packages

detect_boot_stub_version() {
    command -v dumpsys >/dev/null 2>&1 || return 0
    ver="$(dumpsys package com.openlinklan.bootstub 2>/dev/null | sed -n 's/.*versionCode=\([0-9][0-9]*\).*/\1/p' | head -n 1 || true)"
    case "$ver" in
        ''|*[!0-9]*) return 0 ;;
    esac
    write_atomic "$STATE_DIR/boot_stub_version" "$ver" 600
}
detect_boot_stub_version

apply_boot_dataplane_tuning() {
    [ "$MOCK_FLAG" -eq 0 ] || return 0
    [ -f /system/build.prop ] || return 0
    for kv in \
        "net/ipv4/tcp_congestion_control=cubic" \
        "net/ipv4/tcp_slow_start_after_idle=0" \
        "net/ipv4/tcp_mtu_probing=1" \
        "net/ipv4/tcp_fastopen=3" \
        "net/ipv4/tcp_tw_reuse=1" \
        "net/core/rmem_max=2097152" \
        "net/core/wmem_max=2097152" \
        "net/netfilter/nf_conntrack_tcp_timeout_established=3600" \
        "net/core/rps_sock_flow_entries=4096"; do
        rel="${kv%%=*}"
        val="${kv#*=}"
        [ -w "/proc/sys/$rel" ] && printf '%s\n' "$val" >"/proc/sys/$rel" 2>/dev/null || true
    done
    [ -w /proc/sys/net/ipv4/tcp_rmem ] && printf '4096 131072 2097152\n' >/proc/sys/net/ipv4/tcp_rmem 2>/dev/null || true
    [ -w /proc/sys/net/ipv4/tcp_wmem ] && printf '4096 65536 2097152\n' >/proc/sys/net/ipv4/tcp_wmem 2>/dev/null || true
}
apply_boot_dataplane_tuning

PORT="${LISTEN_ADDR##*:}"
[ -n "$PORT" ] || PORT="9090"

read_boottime() {
    if [ -r /proc/uptime ]; then
        cut -d. -f1 /proc/uptime
    else
        date +%s
    fi
}

send_health_req() {
    printf 'GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer %s\r\nConnection: close\r\n\r\n' "$1"
}

probe_health() {
    tok="$(tr -d '\r\n' <"$DATA_DIR/lcd.token" 2>/dev/null || true)"
    if command -v nc >/dev/null 2>&1; then
        if nc -h 2>&1 | grep -q -- '-N'; then
            resp="$(send_health_req "$tok" | nc -N -w 2 127.0.0.1 "$PORT" 2>/dev/null || true)"
        else
            resp="$( (send_health_req "$tok"; sleep 1) | nc -w 2 127.0.0.1 "$PORT" 2>/dev/null || true )"
        fi
    elif command -v toybox >/dev/null 2>&1; then
        resp="$( (send_health_req "$tok"; sleep 1) | toybox nc -w 2 127.0.0.1 "$PORT" 2>/dev/null || true )"
    elif [ -x "$SLOTS_DIR/$active_slot/linklan-agent" ]; then
        "$SLOTS_DIR/$active_slot/linklan-agent" --healthcheck --listen "$LISTEN_ADDR" --data-dir "$DATA_DIR" >/dev/null 2>&1
        return $?
    else
        return 1
    fi
    printf '%s\n' "$resp" | grep -qE '^HTTP/1\.[01] 200'
}

rollback_trial() {
    reason="$1"
    if [ -f "$DATA_DIR/config.toml.bak" ]; then
        cp "$DATA_DIR/config.toml.bak" "$DATA_DIR/config.toml.tmp.$$"
        chmod 600 "$DATA_DIR/config.toml.tmp.$$" 2>/dev/null || true
        maybe_sync
        mv -f "$DATA_DIR/config.toml.tmp.$$" "$DATA_DIR/config.toml"
        rm -f "$DATA_DIR/config.toml.bak"
    fi
    if [ -s "$STATE_DIR/previous_version" ]; then
        pver="$(tr -d '\r\n' <"$STATE_DIR/previous_version")"
        write_atomic "$STATE_DIR/current_version" "$pver" 600
    fi
    if [ -s "$STATE_DIR/previous_build_seq" ]; then
        pseq="$(tr -d '\r\n' <"$STATE_DIR/previous_build_seq")"
        write_atomic "$STATE_DIR/current_build_seq" "$pseq" 600
    fi
    rm -f "$STATE_DIR/trial_slot" "$STATE_DIR/pending_version" "$STATE_DIR/pending_build_seq"
    write_atomic "$STATE_DIR/trial_attempts" "0" 600
    write_atomic "$STATE_DIR/last_rollback_reason" "$reason" 600
}

STOP_REQUESTED=0
AGENT_PID=""
on_term() {
    STOP_REQUESTED=1
    if [ -n "$AGENT_PID" ] && kill -0 "$AGENT_PID" 2>/dev/null; then
        kill -TERM "$AGENT_PID" 2>/dev/null || true
        sleep 1
        kill -KILL "$AGENT_PID" 2>/dev/null || true
    fi
    rm -f "$STATE_DIR/supervisor.pid" "$STATE_DIR/agent.pid"
    exit 0
}
trap on_term TERM INT

launch_slot() {
    export LINKLAN_SUPERVISED=1
    build_and_spawn slot "$SLOTS_DIR/$1/linklan-agent"
}

arm_and_launch_trial() {
    attempts="$1"
    slot="$2"
    attempts=$((attempts + 1))
    write_atomic "$STATE_DIR/trial_attempts" "$attempts" 600
    start_boot="$(read_boottime)"
    launch_slot "$slot"
}

while [ "$STOP_REQUESTED" -eq 0 ]; do
    active_slot="$(tr -d ' \r\n' <"$STATE_DIR/active_slot" 2>/dev/null || echo a)"
    [ "$active_slot" = "a" ] || [ "$active_slot" = "b" ] || active_slot="a"

    trial_slot=""
    if [ -f "$STATE_DIR/trial_slot" ]; then
        trial_slot="$(tr -d ' \r\n' <"$STATE_DIR/trial_slot" 2>/dev/null || true)"
    fi

    if [ "$trial_slot" = "a" ] || [ "$trial_slot" = "b" ]; then
        attempts="$(tr -d ' \r\n' <"$STATE_DIR/trial_attempts" 2>/dev/null || echo 0)"
        case "$attempts" in
            ''|*[!0-9]*) attempts=0 ;;
        esac
        if [ "$attempts" -ge 3 ]; then
            rollback_trial "trial attempts exhausted (max 3)"
            continue
        fi
        if [ ! -x "$SLOTS_DIR/$trial_slot/linklan-agent" ]; then
            rollback_trial "trial slot $trial_slot binary missing"
            continue
        fi

        arm_and_launch_trial "$attempts" "$trial_slot"

        healthy=0
        while [ "$STOP_REQUESTED" -eq 0 ]; do
            if ! kill -0 "$AGENT_PID" 2>/dev/null; then
                wait "$AGENT_PID" 2>/dev/null || true
                AGENT_PID=""
                rollback_trial "trial slot $trial_slot exited before healthy"
                break
            fi
            if probe_health; then
                healthy=1
                write_atomic "$STATE_DIR/active_slot" "$trial_slot" 600
                if [ -s "$STATE_DIR/pending_version" ]; then
                    pver="$(tr -d '\r\n' <"$STATE_DIR/pending_version")"
                    write_atomic "$STATE_DIR/current_version" "$pver" 600
                    write_atomic "$STATE_DIR/slot_${trial_slot}_version" "$pver" 600
                fi
                if [ -s "$STATE_DIR/pending_build_seq" ]; then
                    pseq="$(tr -d '\r\n' <"$STATE_DIR/pending_build_seq")"
                    write_atomic "$STATE_DIR/current_build_seq" "$pseq" 600
                fi
                rm -f "$STATE_DIR/trial_slot" "$STATE_DIR/pending_version" "$STATE_DIR/pending_build_seq" "$STATE_DIR/last_rollback_reason" "$DATA_DIR/config.toml.bak"
                write_atomic "$STATE_DIR/trial_attempts" "0" 600
                break
            fi
            now_boot="$(read_boottime)"
            if [ $((now_boot - start_boot)) -ge "$TRIAL_TIMEOUT_S" ]; then
                kill -TERM "$AGENT_PID" 2>/dev/null || true
                sleep 1
                kill -KILL "$AGENT_PID" 2>/dev/null || true
                wait "$AGENT_PID" 2>/dev/null || true
                AGENT_PID=""
                rollback_trial "trial health timeout (${TRIAL_TIMEOUT_S}s)"
                break
            fi
            sleep 1
        done

        if [ "$healthy" -eq 1 ] && [ -n "$AGENT_PID" ]; then
            wait "$AGENT_PID" 2>/dev/null || true
            AGENT_PID=""
        fi
    else
        if [ ! -x "$SLOTS_DIR/$active_slot/linklan-agent" ]; then
            sleep 1
            continue
        fi
        launch_slot "$active_slot"
        wait "$AGENT_PID" 2>/dev/null || true
        AGENT_PID=""
        if [ ! -f "$STATE_DIR/trial_slot" ]; then
            sleep 1
        fi
    fi
done
}

run_supervisor 9>"$LOCK_FILE"
