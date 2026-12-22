#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
API_DIR="${REPO_ROOT}/apps/api"
SIM_DIR="${REPO_ROOT}/tools/sim-la7"
# shellcheck source=lib-sim.sh
source "${SCRIPT_DIR}/lib-sim.sh"

init_sim_paths
trap cleanup_sim EXIT INT TERM

if [[ "${SIM_LA7_SKIP_BUILD:-0}" != "1" ]]; then
    echo "[e2e] Building sim-la7 and linklan-agent..."
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --bin sim-la7 --bin linklan-agent >/dev/null
else
    echo "[e2e] Skipping build (SIM_LA7_SKIP_BUILD=1)..."
fi

resolve_sim_bins
START_SH="${API_DIR}/scripts/start.sh"
UNINSTALL_SH="${API_DIR}/scripts/uninstall.sh"
for req_script in "${START_SH}" "${UNINSTALL_SH}"; do
    [[ -f "${req_script}" ]] || { echo "Missing required lifecycle script: ${req_script}" >&2; exit 1; }
done

read -r AGENT_PORT CTRL_PORT DOH_PORT SMDP_PORT OTA_PORT < <(pick_ports 5)
BASE_URL="http://127.0.0.1:${AGENT_PORT}"
CTRL_URL="http://127.0.0.1:${CTRL_PORT}"

stage_agent_slot_a
echo "[e2e] Starting sim-la7 serve in ${TMP_DIR}..."
start_sim_serve "${TMP_DIR}/sim-serve.log" crash
wait_sim_health

export_agent_env
echo "[e2e] Starting linklan-agent via start.sh..."
start_agent "${TMP_DIR}/agent.log"
wait_api_health

python3 - "${BASE_URL}" "${BIN_DIR}" "${WLAN_DRIVER_PROC}" <<'PY'
import http.client, json, os, subprocess, sys, time, urllib.parse

base_url, bin_dir, wlan_proc = sys.argv[1:4]
parsed = urllib.parse.urlsplit(base_url)
host, port = parsed.hostname or "127.0.0.1", parsed.port or 80

class Client:
    def __init__(self):
        self.conn = None
        self.cookies = {}
        self.token = None

    def close(self):
        if self.conn is not None:
            try: self.conn.close()
            except Exception: pass
            self.conn = None

    def req(self, method, path, body=None, headers=None, expect=None):
        hdrs = {"Origin": base_url, "Connection": "keep-alive"}
        if self.cookies:
            hdrs["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.cookies.items())
        if self.token:
            hdrs["Authorization"] = f"Bearer {self.token}"
        if headers:
            hdrs.update(headers)
        data = None
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
        for attempt in range(2):
            try:
                if self.conn is None:
                    self.conn = http.client.HTTPConnection(host, port, timeout=10)
                self.conn.request(method, path, body=data, headers=hdrs)
                resp = self.conn.getresponse()
                raw = resp.read().decode("utf-8", errors="replace")
                for sc in resp.headers.get_all("Set-Cookie") or []:
                    pair = sc.split(";", 1)[0].strip()
                    if "=" in pair:
                        k, v = pair.split("=", 1)
                        self.cookies[k] = v
                code = resp.status
                parsed_body = json.loads(raw) if raw.strip().startswith(("{", "[")) else raw
                if expect is not None:
                    assert code == expect, f"{method} {path}: expected {expect}, got {code}: {raw[:200]}"
                else:
                    assert 200 <= code < 300, f"{method} {path}: HTTP {code}: {raw[:200]}"
                return code, parsed_body
            except (http.client.HTTPException, OSError):
                self.close()
                if attempt == 1:
                    raise

def shim_out(*args):
    return subprocess.run([os.path.join(bin_dir, args[0]), *args[1:]], check=True, text=True, capture_output=True).stdout

api = Client()
print("[e2e] Testing onboarding, login, and Bearer token issuance...", flush=True)
api.req("POST", "/api/auth/setup", {"password": "TestAdminPass123!"}, expect=201)
api.req("POST", "/api/auth/login", {"password": "TestAdminPass123!"}, expect=200)
_, tok = api.req("POST", "/api/auth/tokens", {"label": "e2e-cli"})
api.token = tok["token"]

print("[e2e] Checking health, status, and SSE stream...", flush=True)
assert api.req("GET", "/api/health")[1]["active_slot"] == "a"
api.req("GET", "/api/status")

wanted = {"event: Telemetry", "event: Power", "event: Clients"}
seen = set()
sse_conn = http.client.HTTPConnection(host, port, timeout=4.0)
try:
    sse_conn.request("GET", "/api/events", headers={"Authorization": f"Bearer {api.token}"})
    sresp = sse_conn.getresponse()
    deadline = time.monotonic() + 4.0
    while time.monotonic() < deadline and len(seen) < len(wanted):
        line = sresp.readline()
        if not line:
            break
        s = line.decode("utf-8", errors="replace").strip()
        if s in wanted:
            seen.add(s)
finally:
    sse_conn.close()
assert seen == wanted, f"SSE missing events: {wanted - seen}"

print("[e2e] Checking power charging, thermals, modem bands, and AT denylist...", flush=True)
api.req("GET", "/api/power/charging")
assert api.req("PUT", "/api/power/charging", {"enable_sc": True, "sc_tuisoc": 80})[1]["enable_sc"] is True
assert len(api.req("GET", "/api/power/thermals")[1]["zones"]) == 8
api.req("GET", "/api/modem/bands")
api.req("PUT", "/api/modem/bands", {"lte_bands": [1, 3, 7, 20], "nr_bands": [78]})
api.req("POST", "/api/modem/at", {"command": 'AT+EGMR=1,7,"123456789012345"'}, expect=403)

print("[e2e] Exercising native SGP.22 eSIM download + notification flush...", flush=True)
api.req("POST", "/api/esim/download", {"activation_code": "LPA:1$smdp.sim-la7.local$TEST-MATCH-01"},
        headers={"Idempotency-Key": "e2e-esim-dl-0001"})
deadline = time.monotonic() + 15.0
while time.monotonic() < deadline:
    if api.req("GET", "/api/esim/euicc")[1]["single_flight_locked"] is False:
        break
    time.sleep(0.02)
api.req("POST", "/api/esim/notifications/flush")

print("[e2e] Toggling Tailscale (BPF bypass + ip6tables) and DoH...", flush=True)
ts = api.req("PUT", "/api/services/tailscale", {
    "enabled": True, "exit_node_enabled": False, "advertise_routes": [], "ipv6_leak_protection": True,
})[1]
assert ts["tether_offload_disabled"] is True
assert shim_out("settings", "get", "global", "tether_offload_disabled").strip() == "1"
assert "ccmni1 -j DROP" in shim_out("ip6tables", "-S", "FORWARD")
assert api.req("PUT", "/api/services/doh", {"enabled": True, "provider": "cloudflare"})[1]["enabled"] is True

print("[e2e] Exercising MT6635 RAM-only SoftAP TX power control...", flush=True)
assert api.req("GET", "/api/wifi/softap")[1]["tx_power_supported"] is True
sap_base = {
    "enabled": True, "ssid": "OpenLinklan_Test", "passphrase": "TestPassphrase123",
    "security_type": "wpa2", "band": "5ghz", "channel": 149, "hidden": False,
    "max_clients": 16, "ap_isolate": False, "auto_shutdown_minutes": 0,
    "channel_width": "auto", "hw_mode": "auto", "country_code": "US",
}
sap_low = api.req("PUT", "/api/wifi/softap", {**sap_base, "tx_power": "low"})[1]
assert sap_low["tx_power"] == "low" and sap_low["tx_power_dbm"] == 15
assert open(wlan_proc).read().strip() == "SET_PWR_CTRL _G_Scenario 1 [ALL,30]"
sap_max = api.req("PUT", "/api/wifi/softap", {**sap_base, "tx_power": "max"})[1]
assert sap_max["tx_power"] == "max" and sap_max["tx_power_dbm"] == 20
assert open(wlan_proc).read().strip() == "SET_PWR_CTRL _G_Scenario 0"

print("[e2e] Applying reversible Tier 1 + Tier 2 debloat...", flush=True)
deb = api.req("PUT", "/api/system/debloat", {"tier1_enabled": True, "tier2_enabled": True})[1]
assert deb["tier1_enabled"] and deb["tier2_enabled"]

print("[e2e] Applying LCD brightness and timeout settings...", flush=True)
lcd = api.req("PUT", "/api/lcd/settings", {
    "otp_overlay_enabled": True, "stealth": False, "brightness": 160, "screen_timeout_s": 25,
})[1]
assert lcd["brightness"] == 160 and lcd["screen_timeout_s"] == 25
assert shim_out("settings", "get", "system", "screen_brightness").strip() == "160"
assert shim_out("settings", "get", "system", "screen_off_timeout").strip() == "25000"

print("[e2e] Running OTA crash-rollback drill (SLA < 15s with --trial-timeout-s 5)...", flush=True)
assert api.req("POST", "/api/ota/check", {})[1]["update_available"] is True
api.req("POST", "/api/ota/apply", {}, headers={"Idempotency-Key": "e2e-ota-apply-0001"})
api.close()

rb_deadline = time.monotonic() + 15.0
rolled_back = False
while time.monotonic() < rb_deadline:
    try:
        _, h = api.req("GET", "/api/health")
        if h.get("active_slot") == "a" and h.get("last_rollback_reason"):
            print(f"[e2e] Automatic rollback verified: slot={h['active_slot']}, reason={h['last_rollback_reason']}", flush=True)
            rolled_back = True
            break
    except Exception:
        api.close()
    time.sleep(0.025)
api.close()
assert rolled_back, "OTA rollback did not complete within 15s SLA"
PY

echo "[e2e] Running uninstall.sh and verifying zero-diff shim baseline restoration..."
bash "${UNINSTALL_SH}" --data-dir "${DATA_DIR}" --sysfs-root "${SYSFS_ROOT}" --bin-dir "${BIN_DIR}"
"${SIM_BIN}" android-shims diff --state-file "${SHIM_STATE}" --sysfs-root "${SYSFS_ROOT}"
echo "[e2e] PASS: full sim-la7 serve E2E + OTA rollback + zero-diff uninstall verified."
