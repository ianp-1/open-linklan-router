#!/bin/sh
set -eu

DEPLOY_MODE=0
if [ "${1:-}" = "--deploy" ]; then
    DEPLOY_MODE=1
    shift
fi

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/../../.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
DEFAULT_BIN="$TARGET_DIR/aarch64-unknown-linux-musl/release/linklan-agent"
if [ ! -f "$DEFAULT_BIN" ] && [ -f "$ROOT_DIR/apps/api/target/aarch64-unknown-linux-musl/release/linklan-agent" ]; then
    DEFAULT_BIN="$ROOT_DIR/apps/api/target/aarch64-unknown-linux-musl/release/linklan-agent"
fi
BIN_PATH="${LINKLAN_AGENT_BIN:-$DEFAULT_BIN}"
BOOT_STUB_APK="${LINKLAN_BOOT_STUB_APK:-$ROOT_DIR/apps/api/boot-stub/build/boot-stub.apk}"
DATA_DIR="${LINKLAN_DATA_DIR:-/data/local/linklan-agent}"
LISTEN_ADDR="${LINKLAN_LISTEN:-0.0.0.0:9090}"
PORT="${LISTEN_ADDR##*:}"
[ -n "$PORT" ] || PORT="9090"
ADB_SERIAL="${ANDROID_SERIAL:-}"

adb_cmd() {
    if [ -n "$ADB_SERIAL" ]; then
        adb -s "$ADB_SERIAL" "$@"
    else
        adb "$@"
    fi
}

if [ ! -f "$BIN_PATH" ]; then
    echo "missing binary: $BIN_PATH" >&2
    exit 1
fi

adb_cmd wait-for-device

if [ "$DEPLOY_MODE" -eq 1 ]; then
    adb_cmd shell "su 0 sh -c 'if [ -f $DATA_DIR/state/supervisor.pid ]; then kill \$(cat $DATA_DIR/state/supervisor.pid) 2>/dev/null || true; fi; if [ -f $DATA_DIR/state/agent.pid ]; then kill \$(cat $DATA_DIR/state/agent.pid) 2>/dev/null || true; fi'"
    target_slot="$(adb_cmd shell "su 0 cat $DATA_DIR/state/active_slot 2>/dev/null || echo a" | tr -d ' \r\n')"
    [ "$target_slot" = "a" ] || [ "$target_slot" = "b" ] || target_slot="a"
    adb_cmd shell "su 0 mkdir -p $DATA_DIR/ipc && su 0 chmod 755 $DATA_DIR && su 0 chmod 770 $DATA_DIR/ipc && (su 0 chown root:system $DATA_DIR/ipc 2>/dev/null || true)"
else
    usb_cfg="$(adb_cmd shell getprop persist.sys.usb.config | tr -d '\r\n')"
    case "$usb_cfg" in
        *adb*) ;;
        *) echo "unsafe USB config ($usb_cfg); aborting without modifying persist.sys.usb.config" >&2; exit 1 ;;
    esac
    target_slot="a"
    adb_cmd shell "su 0 mkdir -p $DATA_DIR/slots/a $DATA_DIR/slots/b $DATA_DIR/state $DATA_DIR/tailscale $DATA_DIR/ipc"
    adb_cmd shell "su 0 chmod 755 $DATA_DIR && su 0 chmod 700 $DATA_DIR/state $DATA_DIR/tailscale && su 0 chmod 770 $DATA_DIR/ipc && (su 0 chown root:system $DATA_DIR/ipc 2>/dev/null || true)"
    adb_cmd shell "su 0 sh -c 'if [ ! -f $DATA_DIR/state/tether_offload_base ]; then settings get global tether_offload_disabled > $DATA_DIR/state/tether_offload_base; fi'"
fi

adb_cmd push "$BIN_PATH" /data/local/tmp/linklan-agent.new
adb_cmd push "$SCRIPT_DIR/start.sh" /data/local/tmp/start.sh.new
adb_cmd push "$SCRIPT_DIR/uninstall.sh" /data/local/tmp/uninstall.sh.new

adb_cmd shell "su 0 mv -f /data/local/tmp/linklan-agent.new $DATA_DIR/slots/$target_slot/linklan-agent && su 0 chmod 755 $DATA_DIR/slots/$target_slot/linklan-agent"
adb_cmd shell "su 0 mv -f /data/local/tmp/start.sh.new $DATA_DIR/start.sh && su 0 chmod 755 $DATA_DIR/start.sh"
adb_cmd shell "su 0 mv -f /data/local/tmp/uninstall.sh.new $DATA_DIR/uninstall.sh && su 0 chmod 755 $DATA_DIR/uninstall.sh"
if [ "$DEPLOY_MODE" -eq 0 ]; then
    adb_cmd shell "su 0 sh -c 'printf \"a\\n\" > $DATA_DIR/state/active_slot'"
fi

if [ -f "$BOOT_STUB_APK" ]; then
    adb_cmd install -r "$BOOT_STUB_APK"
    # Fresh receiver-only APK installs start in FLAG_STOPPED, which drops SMS_RECEIVED/LOCKED_BOOT_COMPLETED.
    adb_cmd shell "am broadcast --include-stopped-packages -n com.openlinklan.bootstub/.ControlReceiver -a com.openlinklan.bootstub.ACTION_GET_CONNECTIVITY >/dev/null 2>&1 || true"
fi

adb_cmd shell "su 0 sh $DATA_DIR/start.sh --daemon --data-dir $DATA_DIR"
sleep 2
adb_cmd shell "su 0 sh -c 'tok=\$(tr -d \"\\015\\012\" < $DATA_DIR/lcd.token); (printf \"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer %s\r\nConnection: close\r\n\r\n\" \"\$tok\"; sleep 1) | toybox nc -w 2 127.0.0.1 $PORT'"
