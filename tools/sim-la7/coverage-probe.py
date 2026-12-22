#!/usr/bin/env python3
"""Live full OpenAPI & 8-SSE-event happy-path coverage + state-mutation + security probe."""
import argparse
import base64
import hashlib
import http.client
import json
import os
import shutil
import threading
import time
import urllib.parse


def encode_der_len(n):
    if n < 0x80:
        return bytes([n])
    be = n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([0x80 | len(be)]) + be


def encode_tlv(tag, val):
    tag_bytes = bytes([tag]) if tag <= 0xFF else tag.to_bytes(2, "big")
    return tag_bytes + encode_der_len(len(val)) + val


def encode_iccid_bcd(iccid):
    s = iccid.strip().upper().ljust(20, "F")
    nibbles = [0xF if ch == "F" else int(ch) for ch in s[:20]]
    return bytes((nibbles[2 * i + 1] << 4) | nibbles[2 * i] for i in range(10))


def build_sample_bpp(tx_bytes, iccid, spn="CovEs10b"):
    meta1 = encode_tlv(0x5A, encode_iccid_bcd(iccid)) + encode_tlv(0x91, spn.encode()) + encode_tlv(0x95, b"\x02")
    a1_body = encode_tlv(0x88, meta1) + encode_tlv(0x88, encode_tlv(0x92, spn.encode()))
    a3_body = encode_tlv(0x86, b"SIM_PROFILE_PART1") + encode_tlv(0x86, b"SIM_PROFILE_PART2")
    return encode_tlv(
        0xBF36,
        encode_tlv(0xBF23, encode_tlv(0x80, tx_bytes))
        + encode_tlv(0xA0, encode_tlv(0x87, b"SIM_FIRST_87"))
        + encode_tlv(0xA1, a1_body)
        + encode_tlv(0xA2, encode_tlv(0x87, b"SIM_SECOND_87"))
        + encode_tlv(0xA3, a3_body),
    )


class KeepAliveClient:
    """Persistent HTTP/1.1 keep-alive client with minimal cookie jar per host."""

    def __init__(self, base_url):
        self.base_url = base_url.rstrip("/")
        parsed = urllib.parse.urlsplit(self.base_url)
        self.host = parsed.hostname or "127.0.0.1"
        self.port = parsed.port or (443 if parsed.scheme == "https" else 80)
        self.conn = None
        self.cookies = {}

    def _reset_conn(self):
        if self.conn is not None:
            try:
                self.conn.close()
            except Exception:
                pass
            self.conn = None

    def _update_cookies(self, resp):
        for raw in resp.headers.get_all("Set-Cookie") or []:
            pair = raw.split(";", 1)[0].strip()
            if "=" in pair:
                k, v = pair.split("=", 1)
                if v == "" or "max-age=0" in raw.lower():
                    self.cookies.pop(k, None)
                else:
                    self.cookies[k] = v

    def request(self, method, path, body=None, token=None, headers=None, allow_status=None):
        hdrs = {"Origin": self.base_url, "Connection": "keep-alive"}
        if self.cookies:
            hdrs["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.cookies.items())
        if headers:
            hdrs.update(headers)
        data = None
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
        if token:
            hdrs["Authorization"] = f"Bearer {token}"

        for attempt in range(2):
            try:
                if self.conn is None:
                    self.conn = http.client.HTTPConnection(self.host, self.port, timeout=15)
                self.conn.request(method, path, body=data, headers=hdrs)
                resp = self.conn.getresponse()
                raw = resp.read().decode("utf-8", errors="replace")
                self._update_cookies(resp)
                parsed = json.loads(raw) if raw.strip().startswith(("{", "[")) else raw
                if 200 <= resp.status < 300 or (allow_status and resp.status in allow_status):
                    return resp.status, parsed
                raise AssertionError(f"{method} {path} returned unexpected HTTP {resp.status}: {raw[:300]}")
            except (http.client.HTTPException, OSError):
                self._reset_conn()
                if attempt == 1:
                    raise


def sse_listener(base_url, token, ready_evt, stop_evt, seen_events):
    parsed = urllib.parse.urlsplit(base_url)
    conn = http.client.HTTPConnection(parsed.hostname or "127.0.0.1", parsed.port or 80, timeout=20)
    try:
        conn.request("GET", "/api/events", headers={"Authorization": f"Bearer {token}"})
        resp = conn.getresponse()
        ready_evt.set()
        while not stop_evt.is_set():
            line = resp.readline()
            if not line:
                break
            text = line.decode("utf-8", errors="replace").strip()
            if text.startswith("event:"):
                seen_events.add(text.split(":", 1)[1].strip())
    except Exception:
        ready_evt.set()
    finally:
        try:
            conn.close()
        except Exception:
            pass


def wait_until(pred, timeout_s=2.0, interval_s=0.02):
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        val = pred()
        if val:
            return val
        time.sleep(interval_s)
    return pred()


def stage_cov_plugin(data_dir, plugin_id="cov-plug"):
    plugin_dir = os.path.join(data_dir, "plugins", plugin_id)
    bin_dir = os.path.join(plugin_dir, "bin")
    os.makedirs(bin_dir, exist_ok=True)
    bin_path = os.path.join(bin_dir, "run.sh")
    script = "#!/bin/sh\necho cov-plug-ready\ntrap 'exit 0' TERM INT\nwhile true; do sleep 1; done\n"
    with open(bin_path, "wb") as f:
        f.write(script.encode("utf-8"))
    os.chmod(bin_path, 0o755)
    sha256 = hashlib.sha256(script.encode("utf-8")).hexdigest()
    manifest_toml = (
        f'id = "{plugin_id}"\nname = "Cov Plugin"\nversion = "1.0.0"\nbinary = "bin/run.sh"\n'
        f'sha256 = "{sha256}"\ncapabilities = ["background"]\n\n'
        '[[config_fields]]\nkey = "greeting"\nlabel = "Greeting"\nfield_type = "string"\ndefault = "hello"\n'
    )
    return plugin_dir, manifest_toml


def evaluate_events(events, expected_ops, allowed_ops, expected_sse):
    hit_ops, hit_sse, status_by_op = set(), set(), {}
    for ev in events:
        if ev.get("kind") == "http":
            key = f"{ev['method']} {ev['path']}"
            hit_ops.add(key)
            status_by_op.setdefault(key, set()).add(int(ev["status"]))
        elif ev.get("kind") == "sse":
            hit_sse.add(ev["event"])
    required_ops = expected_ops - allowed_ops
    missing_ops = sorted(required_ops - hit_ops)
    missing_sse = sorted(expected_sse - hit_sse)
    happy_2xx_ops = sorted(op for op in required_ops if any(200 <= c < 300 for c in status_by_op.get(op, ())))
    non_2xx_only_ops = sorted(
        (op, sorted(status_by_op[op]))
        for op in (required_ops & hit_ops)
        if not any(200 <= c < 300 for c in status_by_op.get(op, ()))
    )
    return hit_ops, hit_sse, status_by_op, missing_ops, missing_sse, happy_2xx_ops, non_2xx_only_ops


def read_cov_events(cov_path):
    events = []
    try:
        with open(cov_path, "r", encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    events.append(json.loads(line))
                except json.JSONDecodeError:
                    pass
    except FileNotFoundError:
        pass
    return events


def main():
    t_start = time.monotonic()
    parser = argparse.ArgumentParser()
    parser.add_argument("--agent-url", required=True)
    parser.add_argument("--ctrl-url", required=True)
    parser.add_argument("--data-dir", required=True)
    parser.add_argument("--openapi", required=True)
    parser.add_argument("--allowlist", required=True)
    parser.add_argument("--coverage-log", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--check-only", action="store_true")
    parser.add_argument("--verify-negative-control", action="store_true")
    args = parser.parse_args()

    spec = json.load(open(args.openapi, "r", encoding="utf-8"))
    allowed_ops = {e["op"] for e in json.load(open(args.allowlist, "r", encoding="utf-8")).get("allowlist", [])}
    expected_ops = {
        f"{m.upper()} {path}"
        for path, obj in spec.get("paths", {}).items()
        for m in ("get", "post", "put", "patch", "delete")
        if m in obj
    }
    expected_sse = set(spec["components"]["schemas"]["SseEvent"]["discriminator"]["mapping"].keys())

    if args.check_only:
        hit_ops, hit_sse, _, missing_ops, missing_sse, happy_2xx_ops, non_2xx_only_ops = evaluate_events(
            read_cov_events(args.coverage_log), expected_ops, allowed_ops, expected_sse
        )
        print(json.dumps({
            "hit_ops": len(hit_ops),
            "expected_ops": len(expected_ops),
            "happy_path_2xx_count": len(happy_2xx_ops),
            "non_2xx_only_ops": [f"{op}: {codes}" for op, codes in non_2xx_only_ops],
            "missing_ops": missing_ops,
            "hit_sse": sorted(hit_sse),
            "missing_sse": missing_sse,
        }, indent=2))
        if missing_ops or missing_sse:
            raise SystemExit(1)
        return

    api = KeepAliveClient(args.agent_url)
    ctrl = KeepAliveClient(args.ctrl_url)
    assertions = []

    def check(name, cond, detail=""):
        assertions.append({"name": name, "ok": bool(cond), "detail": detail})
        if not cond:
            raise AssertionError(f"CHECK FAILED: {name}: {detail}")

    # Security negative check & Auth setup / login / logout / password rotation / CSRF / tokens
    st, _ = api.request("GET", "/api/status", allow_status={401})
    check("unauth_401", st == 401, f"got {st}")
    pw_orig, pw_rot = "TestAdminPass123!", "TestAdminPass456!"
    check("auth_setup", api.request("POST", "/api/auth/setup", {"password": pw_orig})[0] == 201)
    check("auth_login", api.request("POST", "/api/auth/login", {"password": pw_orig})[0] == 200)
    check("auth_logout", api.request("POST", "/api/auth/logout", {})[0] in (200, 204))
    api.request("POST", "/api/auth/login", {"password": pw_orig})
    st, _ = api.request("PUT", "/api/auth/password", {"current_password": "WrongPassword999!", "new_password": pw_rot}, allow_status={401})
    check("auth_password_wrong_401", st == 401, f"got {st}")
    check("auth_password_rotated_200", api.request("PUT", "/api/auth/password", {"current_password": pw_orig, "new_password": pw_rot})[0] == 200)
    check("auth_old_pw_rejected_401", api.request("POST", "/api/auth/login", {"password": pw_orig}, allow_status={401})[0] == 401)
    check("auth_new_pw_login_200", api.request("POST", "/api/auth/login", {"password": pw_rot})[0] == 200)
    check("auth_password_restored_200", api.request("PUT", "/api/auth/password", {"current_password": pw_rot, "new_password": pw_orig})[0] == 200)
    st_csrf, _ = api.request("POST", "/api/auth/tokens", {"label": "bad"}, headers={"Origin": "https://evil.example"}, allow_status={403})
    check("csrf_403", st_csrf == 403, f"got {st_csrf}")
    _, tok_resp = api.request("POST", "/api/auth/tokens", {"label": "cov-probe"})
    token = tok_resp["token"]
    _, tok_temp = api.request("POST", "/api/auth/tokens", {"label": "cov-revoke-me"})
    _, tok_list = api.request("GET", "/api/auth/tokens", token=token)
    check("tokens_non_exposure", token not in json.dumps(tok_list), "raw bearer leaked in GET /api/auth/tokens")
    check("token_revoked_200", api.request("DELETE", f"/api/auth/tokens/{tok_temp['id']}", allow_status={200})[0] == 200)

    def req(m, p, b=None, **kw):
        return api.request(m, p, b, token=token, **kw)

    # Start live SSE subscriber
    ready_evt, stop_evt, sse_seen_wire = threading.Event(), threading.Event(), set()
    t_sse = threading.Thread(target=sse_listener, args=(args.agent_url, token, ready_evt, stop_evt, sse_seen_wire), daemon=True)
    t_sse.start()
    ready_evt.wait(timeout=0.5)

    # Core & diagnostics
    for p in ("/api/health", "/api/bootstrap", "/api/status", "/api/telemetry/history", "/api/telemetry/history?window=24h", "/api/telemetry/history?window=7d", "/api/diagnostics/net"):
        req("GET", p)
    _, bundle = req("GET", "/api/diagnostics/bundle")
    bundle_s = json.dumps(bundle)
    check("diagnostics_redacted", token not in bundle_s and pw_orig not in bundle_s and pw_rot not in bundle_s, "secret leaked")
    check("diag_ping_injection_400", req("POST", "/api/diagnostics/ping", {"target": "1.1.1.1; id"}, allow_status={400})[0] == 400)
    st, ping_resp = req("POST", "/api/diagnostics/ping", {"target": "127.0.0.1", "count": 1, "timeout_s": 1})
    check("diag_ping_200", st == 200 and ping_resp.get("ok") is True, str(ping_resp))
    st, tr_resp = req("POST", "/api/diagnostics/traceroute", {"target": "198.51.100.10", "max_hops": 2, "timeout_s": 1})
    check("diag_traceroute_200", st == 200 and bool(tr_resp.get("hops")), str(tr_resp))
    st, dns_resp = req("POST", "/api/diagnostics/dns", {"hostname": "example.invalid", "server": "127.0.0.1", "record_type": "A"})
    check("diag_dns_200", st == 200 and dns_resp.get("record_type") == "A", str(dns_resp))
    st, spd_resp = req("POST", "/api/diagnostics/speedtest", {"duration_s": 1, "target_url": f"{args.agent_url}/api/health"})
    check("diag_speedtest_200", st == 200 and "grade" in spd_resp, str(spd_resp))

    # Net config & user firewall
    _, orig_net_cfg = req("GET", "/api/net/config")
    _, new_net_cfg = req("PUT", "/api/net/config", {"ipv6_tether_enabled": False, "custom_dns_servers": ["1.1.1.1"]})
    check("net_config_mutated", new_net_cfg.get("custom_dns_servers") == ["1.1.1.1"], str(new_net_cfg))
    req("PUT", "/api/net/config", orig_net_cfg)
    _, orig_fw = req("GET", "/api/net/firewall")
    _, new_fw = req("PUT", "/api/net/firewall", {
        "firewall_enabled": True, "ip_blocklist": ["198.51.100.42"], "dmz_host": None,
        "port_forwards": [{"id": "pf-cov-1", "name": "CovSSH", "proto": "tcp", "external_port": 2222, "internal_ip": "192.168.43.55", "internal_port": 22, "enabled": True}],
    })
    check("net_firewall_mutated", len(new_fw.get("port_forwards", [])) == 1, str(new_fw))
    req("PUT", "/api/net/firewall", orig_fw)

    # Modem + autonomous RF engine & Signal Finder
    for m, p, b in [
        ("GET", "/api/modem/sim-slot", None), ("PUT", "/api/modem/sim-slot", {"slot": 1}),
        ("PUT", "/api/modem/nr-mode", {"nr_mode": "sa_nsa"}), ("PUT", "/api/modem/airplane", {"enabled": False}),
        ("PUT", "/api/modem/data", {"mobile_data_enabled": True, "data_roaming_enabled": False}),
        ("PUT", "/api/modem/bands", {"lte_bands": [1, 3, 7, 20], "nr_bands": [78]}),
    ]:
        req(m, p, b)
    _, bands = req("GET", "/api/modem/bands")
    check("modem_bands_mutated", any(b.get("band") == 78 and b.get("enabled") for b in bands.get("nr_bands", [])), str(bands.get("nr_bands")))
    req("POST", "/api/modem/bands/reset", {})
    req("GET", "/api/modem/cell-lock")
    _, cl = req("PUT", "/api/modem/cell-lock", {"rat": "LTE", "arfcn": 1300, "pci": 100, "lock_mode": 3})
    check("cell_lock_mutated", cl.get("locked") is True or cl.get("arfcn") == 1300, str(cl))
    for m, p, b in [
        ("DELETE", "/api/modem/cell-lock", None), ("POST", "/api/modem/plmn-scan", {}),
        ("POST", "/api/modem/plmn-select", {"mode": "auto"}), ("POST", "/api/modem/ussd", {"code": "*#06#"}),
        ("GET", "/api/modem/apns", None),
    ]:
        req(m, p, b)
    _, apns_after_put = req("PUT", "/api/modem/apns", {"name": "SimAPN", "apn": "internet", "protocol": "IPV4V6", "roaming_protocol": "IPV4V6", "type": "default"})
    created_apn = next((a for a in apns_after_put.get("apns", []) if a.get("name") == "SimAPN"), None)
    check("apn_created", created_apn is not None, str(apns_after_put))
    req("DELETE", f"/api/modem/apns/{created_apn['id']}")
    req("POST", "/api/modem/reset-defaults", {})
    check("modem_reset_202", req("POST", "/api/modem/reset", {})[0] == 202)
    check("at_denylist_403", req("POST", "/api/modem/at", {"command": 'AT+EGMR=1,7,"123456789012345"'}, allow_status={403})[0] == 403)
    req("POST", "/api/modem/at", {"command": "AT"})
    for m, p, b in [
        ("GET", "/api/modem/rf-diagnostics", None), ("GET", "/api/modem/rf-auto", None),
        ("PUT", "/api/modem/rf-auto", {"enabled": False, "mode": "auto", "auto_band_sweep": False, "auto_self_heal": True, "auto_ca_verify": True, "rf_map_enabled": True, "dead_man_rollback_s": 60, "idle_threshold_kbps": 100}),
        ("POST", "/api/modem/rf-auto/preset", {"preset": "auto"}), ("POST", "/api/modem/rf-auto/sweep", {}),
        ("DELETE", "/api/modem/rf-auto/map", None), ("POST", "/api/modem/signal-finder", {"enabled": True, "duration_s": 10}),
        ("POST", "/api/modem/signal-finder", {"enabled": False}),
    ]:
        req(m, p, b)

    # eSIM direct download + active-profile 409 guard + disable/delete 200 + auto-policy/metadata + ES10b
    req("GET", "/api/esim/euicc")
    req("GET", "/api/esim/notifications")
    st_dl, _ = req("POST", "/api/esim/download", {"activation_code": "LPA:1$smdp.sim-la7.local$TEST-MATCH-01"}, headers={"Idempotency-Key": "cov-esim-0001"})
    check("esim_download_202", st_dl == 202, f"got {st_dl}")
    euicc = wait_until(lambda: (lambda r: r if not r.get("single_flight_locked") else None)(req("GET", "/api/esim/euicc")[1]), timeout_s=4.0) or req("GET", "/api/esim/euicc")[1]
    req("POST", "/api/esim/download/cancel", {})
    req("POST", "/api/esim/notifications/flush", {})
    profiles = euicc.get("profiles", [])
    check("esim_profiles_present", len(profiles) >= 1, str(euicc))
    primary_iccid = next((p["iccid"] for p in profiles if p.get("state") == "enabled"), profiles[0]["iccid"])
    req("PATCH", f"/api/esim/profiles/{primary_iccid}", {"nickname": "CovSim"})
    check("esim_delete_active_409", req("DELETE", f"/api/esim/profiles/{primary_iccid}", allow_status={409})[0] == 409)
    victim_iccid = next((p["iccid"] for p in profiles if p["iccid"] != primary_iccid), primary_iccid)
    req("POST", f"/api/esim/profiles/{victim_iccid}/disable", {})
    check("esim_delete_200", req("DELETE", f"/api/esim/profiles/{victim_iccid}")[0] == 200)
    if victim_iccid != primary_iccid:
        req("POST", f"/api/esim/profiles/{primary_iccid}/enable", {})

    for m, p, b in [
        ("GET", "/api/esim/auto-policy", None),
        ("PUT", "/api/esim/auto-policy", {"enabled": False, "failover_on_dead_wan": True, "failover_on_quota_pct": 95, "failover_on_poor_rf": False, "poor_rf_rsrp_dbm": -118.0, "poor_rf_sinr_db": -3.0, "poor_rf_dwell_s": 300, "country_mcc_auto_switch": False, "country_mcc_dwell_s": 600, "roaming_guard_enabled": True, "dwell_s": 1800, "max_switches_per_hour": 2}),
        ("GET", "/api/esim/metadata", None),
        ("PUT", "/api/esim/metadata/p_cov001", {"label": "Cov Profile", "carrier": "SimCarrier", "country_mcc": "310", "roaming_allowed": False, "monthly_quota_mb": 10240, "priority": 10, "slot": 1}),
        ("DELETE", "/api/esim/metadata/p_cov001", None),
    ]:
        req(m, p, b)

    b64 = lambda b: base64.b64encode(b).decode("ascii")
    sig1, sig2, cert = b64(encode_tlv(0x5F37, b"SIM_SIG1")), b64(encode_tlv(0x5F37, b"SIM_SIG2")), b64(encode_tlv(0x30, b"SIM_CERT"))

    def es10b_prepare(tx_bytes, matching_id):
        req("POST", "/api/esim/es10b/challenge", {})
        req("POST", "/api/esim/es10b/authenticate-server", {"server_signed1": b64(encode_tlv(0x30, encode_tlv(0x80, tx_bytes))), "server_signature1": sig1, "euicc_ci_pk_id_to_be_used": "0102030405060708090A", "server_certificate": cert, "matching_id": matching_id})
        req("POST", "/api/esim/es10b/prepare-download", {"smdp_signed2": b64(encode_tlv(0x30, encode_tlv(0x80, tx_bytes) + encode_tlv(0x01, b"\x00"))), "smdp_signature2": sig2, "smdp_certificate": cert})

    tx_cancel, tx_load, es10b_iccid = b"\x01\x02\x03\x04", b"\x05\x06\x07\x08", "8901000000000000099F"
    es10b_prepare(tx_cancel, "COV-CANCEL")
    req("POST", "/api/esim/es10b/cancel", {"transaction_id": tx_cancel.hex(), "reason": "end_user_rejection"})
    es10b_prepare(tx_load, "COV-LOAD")
    _, load_resp = req("POST", "/api/esim/es10b/load-bpp", {"bound_profile_package": b64(build_sample_bpp(tx_load, es10b_iccid))})
    check("es10b_load_bpp_200", bool(load_resp.get("profile_installation_result")), str(load_resp))
    if es10b_iccid != primary_iccid:
        req("POST", f"/api/esim/profiles/{es10b_iccid}/disable", {})
        req("DELETE", f"/api/esim/profiles/{es10b_iccid}")
        req("POST", f"/api/esim/profiles/{primary_iccid}/enable", {})
    req("POST", "/api/esim/notifications/flush", {})

    # SMS
    ctrl.request("POST", "/_sim/scenario", {"action": "sms_inject", "sender": "+15550101", "body": "Cov OTP 123456"})
    sms_resp = wait_until(lambda: (lambda r: r if "123456" in json.dumps(r) else None)(req("GET", "/api/sms")[1]))
    check("sms_ingested", bool(sms_resp), "injected SMS missing")
    tid = sms_resp["threads"][0]["thread_id"]
    check("sms_send_201", req("POST", "/api/sms", {"recipient": "+15550102", "body": "cov reply"}, headers={"X-Idempotency-Key": "cov-sms-0001"})[0] == 201)
    check("sms_marked_read", req("POST", "/api/sms/read", {"thread_id": tid})[1].get("total_unread") == 0)
    check("sms_deleted", req("DELETE", f"/api/sms?thread_id={urllib.parse.quote(tid)}")[1].get("deleted_count", 0) >= 1)
    for m, p, b in [
        ("GET", "/api/services/sms-forwarding", None), ("PUT", "/api/services/sms-forwarding", {"enabled": False, "extract_otp": True}),
        ("GET", "/api/services/sms-forwarding/queue", None), ("POST", "/api/services/sms-forwarding/test", {}),
    ]:
        req(m, p, b)

    # Clients, traffic, SoftAP & services
    ctrl.request("POST", "/_sim/scenario", {"action": "client_join", "mac": "aa:bb:cc:dd:ee:01", "ip": "192.168.43.55", "hostname": "CovPhone"})
    clients_resp = wait_until(lambda: (lambda r: r if r.get("clients") else None)(req("GET", "/api/clients")[1])) or req("GET", "/api/clients")[1]
    clients = clients_resp.get("clients", [])
    check("client_joined", len(clients) >= 1, str(clients_resp))
    cid = clients[0]["id"]
    for m, p, b in [
        ("PATCH", f"/api/clients/{cid}", {"name": "CovRenamed"}),
        ("POST", f"/api/clients/{cid}/block", {"blocked": True}), ("POST", f"/api/clients/{cid}/block", {"blocked": False}),
        ("GET", "/api/traffic", None),
    ]:
        req(m, p, b)
    _, quota_resp = req("PUT", "/api/traffic/quota", {"daily_limit_bytes": 1073741824, "monthly_limit_bytes": 10737418240, "billing_day": 1, "enforce_cap": False})
    check("traffic_quota_mutated", quota_resp.get("daily_limit_bytes") == 1073741824 or "quota" in json.dumps(quota_resp), str(quota_resp))
    for m, p, b in [
        ("POST", "/api/traffic/reset", {"scope": "daily"}), ("GET", "/api/wifi/softap", None),
        ("PUT", "/api/wifi/softap", {"ssid": "LA7-COV", "band": "5ghz", "channel": 149, "passphrase": "CovPassphrase123", "hidden": False, "max_clients": 8, "tx_power": "low"}),
        ("POST", "/api/wifi/acs", {"apply": False}),
        ("GET", "/api/services/tailscale", None),
        ("PUT", "/api/services/tailscale", {"enabled": True, "exit_node_enabled": False, "advertise_routes": [], "ipv6_leak_protection": True}),
        ("POST", "/api/services/tailscale/up", {}), ("POST", "/api/services/tailscale/login", {}), ("POST", "/api/services/tailscale/down", {}),
        ("GET", "/api/services/doh", None), ("PUT", "/api/services/doh", {"enabled": True, "provider": "cloudflare"}),
        ("PUT", "/api/services/doh", {"enabled": False, "provider": "cloudflare"}),
        ("GET", "/api/services/adblock", None), ("PUT", "/api/services/adblock", {"enabled": False, "local_lan_dns": True, "custom_deny": [], "custom_allow": []}),
        ("GET", "/api/net/dataplane", None),
        ("PUT", "/api/net/dataplane", {"reapply_tuner": True, "qos": {"enabled": False, "upload_mbps": 50, "download_mbps": 150, "client_caps": []}, "ttl": {"enabled": False, "ipv4_ttl": 65, "ipv6_hl": 65}}),
        ("GET", "/api/services/scheduler", None), ("PUT", "/api/services/scheduler", {"nightly_reboot_enabled": False, "nightly_reboot_time": "04:00"}),
        ("GET", "/api/services/alerts", None),
        ("PUT", "/api/services/alerts", {"enabled": True, "cooldown_s": 300, "low_battery_pct": 15, "quota_warn_pct": 80, "enabled_events": ["wan_failover", "sim_auto_switch", "quota_warn", "quota_cap", "thermal_throttle", "low_battery", "captive_portal", "unknown_client"], "sinks": []}),
    ]:
        req(m, p, b)
    check("alerts_test_200", req("POST", "/api/services/alerts/test", {"kind": "wan_failover"})[0] == 200)

    # Web Push VAPID, config profiles & backup/restore
    st_vk, vk_resp = req("GET", "/api/services/push/vapid-key")
    check("push_vapid_key_200", st_vk == 200 and bool(vk_resp.get("public_key")), str(vk_resp))
    cov_p256dh = base64.urlsafe_b64encode(bytes([0x04]) + bytes(range(64))).decode("ascii").rstrip("=")
    cov_auth = base64.urlsafe_b64encode(bytes(range(16))).decode("ascii").rstrip("=")
    st_ps, ps_resp = req("POST", "/api/services/push/subscriptions", {"endpoint": "https://push.example.invalid/sub/cov-1", "keys": {"p256dh": cov_p256dh, "auth": cov_auth}, "label": "CovBrowser"})
    check("push_subscribe_200", st_ps == 200 and ps_resp.get("endpoint_host") == "push.example.invalid", str(ps_resp))
    st_pl, pl_resp = req("GET", "/api/services/push/subscriptions")
    check("push_list_200_redacted", st_pl == 200 and "cov-1" not in json.dumps(pl_resp), str(pl_resp))
    st_pd, pd_resp = req("DELETE", f"/api/services/push/subscriptions/{ps_resp['id']}")
    check("push_delete_200", st_pd == 200 and pd_resp.get("deleted") is True, str(pd_resp))
    check("config_profiles_list_200", req("GET", "/api/config/profiles")[0] == 200)
    st_cpc, cpc_resp = req("POST", "/api/config/profiles", {"name": "CI Probe"})
    prof_id = cpc_resp.get("id", "")
    check("config_profiles_create_200", st_cpc == 200 and bool(prof_id), str(cpc_resp))
    st_cpr, cpr_resp = req("POST", f"/api/config/profiles/{prof_id}/restore", {})
    check("config_profiles_restore_200", st_cpr == 200 and cpr_resp.get("ok") is True and cpr_resp.get("profile_id") == prof_id, str(cpr_resp))
    st_cbk, cbk_resp = req("GET", "/api/config/backup")
    check("config_backup_200", st_cbk == 200 and cbk_resp.get("schema_version") == 1, str(cbk_resp))
    st_crs, crs_resp = req("POST", "/api/config/restore", {"backup": cbk_resp, "restore_settings": True, "import_profiles": True})
    check("config_restore_200", st_crs == 200 and crs_resp.get("ok") is True, str(crs_resp))
    check("config_profiles_delete_200", req("DELETE", f"/api/config/profiles/{prof_id}")[0] == 200)

    # Power, System, Device rename, LCD, Controls, OTA, Observability
    req("GET", "/api/power/charging")
    _, chg = req("PUT", "/api/power/charging", {"enable_sc": True, "sc_tuisoc": 60, "desk_preset": "desk_60"})
    check("charging_mutated", chg.get("enable_sc") is True and chg.get("sc_tuisoc") == 60, str(chg))
    for m, p, b in [
        ("POST", "/api/power/top-up", {"enabled": True, "timeout_s": 3600}), ("POST", "/api/power/top-up", {"enabled": False}),
        ("GET", "/api/power/hardware", None), ("GET", "/api/power/thermal-governor", None),
        ("PUT", "/api/power/thermal-governor", {"profile": "balanced"}), ("PUT", "/api/power/thermal-governor", {"profile": "auto"}),
        ("GET", "/api/power/leds", None), ("PUT", "/api/power/leds", {"stealth_mode": True}),
        ("GET", "/api/power/thermals", None), ("GET", "/api/system/debloat", None),
        ("PUT", "/api/system/debloat", {"tier1_enabled": True, "tier2_enabled": False}),
    ]:
        req(m, p, b)
    check("device_renamed", req("PUT", "/api/system/device", {"device_name": "LA7-Cov"})[1].get("device_name") == "LA7-Cov")
    check("device_rename_readback", req("GET", "/api/status")[1].get("device_name") == "LA7-Cov")
    req("GET", "/api/lcd/settings")
    check("lcd_mutated", req("PUT", "/api/lcd/settings", {"otp_overlay_enabled": True, "stealth": False, "brightness": 180, "screen_timeout_s": 30})[1].get("brightness") == 180)
    check("controls_default_stock", req("GET", "/api/controls")[1].get("preset") == "stock")
    _, ctrl1 = req("PUT", "/api/controls", {"preset": "two_button_nav"})
    check("controls_preset_two_button", ctrl1.get("preset") == "two_button_nav" and ctrl1.get("intercept_power_button") is True, str(ctrl1))
    _, ctrl_sim = req("POST", "/api/controls/simulate", {"trigger": "chord_short", "dry_run": False})
    check("controls_simulate_chord", ctrl_sim.get("ok") is True and ctrl_sim.get("action") == "confirm", str(ctrl_sim))
    req("PUT", "/api/controls", {"preset": "stock"})
    req("GET", "/api/ota/status")
    req("POST", "/api/ota/check", {})
    check("ota_rollback_no_slotb_409", req("POST", "/api/ota/rollback", {}, allow_status={409})[0] == 409)
    for m, p, b in [
        ("GET", "/api/settings/observability", None),
        ("PUT", "/api/settings/observability", {"enabled": False, "endpoint": "https://otel.example.invalid", "traces_enabled": False, "logs_enabled": False, "metrics_enabled": False, "log_level": "info", "metrics_interval_s": 60}),
        ("POST", "/api/settings/observability/test", {}), ("POST", "/api/telemetry/ingest", {"source": "web", "spans": [], "logs": []}),
    ]:
        req(m, p, b)

    # Multi-WAN
    req("GET", "/api/wan")
    _, scan_resp = req("POST", "/api/wan/wifi/scan", {})
    req("GET", "/api/wan/wifi/scan")
    check("wifi_scan_results", len(scan_resp.get("networks", [])) >= 1, str(scan_resp))
    req("POST", "/api/wan/wifi/connect", {"ssid": "SimHotel_24G", "security": "wpa2", "passphrase": "CovPassphrase123", "save_profile": True})
    _, profs = req("GET", "/api/wan/wifi/profiles")
    prof = next((p for p in profs.get("profiles", []) if p.get("ssid") == "SimHotel_24G"), None)
    check("wifi_profile_saved", prof is not None, str(profs))
    req("POST", "/api/wan/wifi/disconnect", {})
    _, profs_after = req("DELETE", f"/api/wan/wifi/profiles/{prof['id']}")
    check("wifi_profile_deleted", all(p.get("id") != prof["id"] for p in profs_after.get("profiles", [])), str(profs_after))
    for m, p, b in [
        ("PUT", "/api/wan/policy", {"mode": "cellular_only", "priority": ["cellular", "wifi", "ethernet"]}),
        ("PUT", "/api/wan/policy", {"mode": "auto_failover", "priority": ["ethernet", "wifi", "cellular"]}),
        ("PUT", "/api/wan/ethernet/role", {"role": "lan_tether", "quiet_ap": True}),
        ("PUT", "/api/wan/ethernet/role", {"role": "wan", "quiet_ap": False}),
        ("PUT", "/api/wan/ethernet/ip", {"mode": "dhcp"}),
    ]:
        req(m, p, b)
    ctrl.request("POST", "/_sim/wan", {"eth_plugged": True, "eth_carrier": True})
    _, mac_cloned = req("PUT", "/api/wan/mac", {"source": "ethernet", "mac": "02:00:00:00:00:ab"})
    check("wan_mac_cloned", "02:00:00:00:00:ab" in json.dumps(mac_cloned).lower(), str(mac_cloned))
    req("PUT", "/api/wan/mac", {"source": "ethernet", "mac": None})
    ctrl.request("POST", "/_sim/wan", {"eth_plugged": False, "eth_carrier": False})
    check("wifi_clone_client_mac_200", req("POST", "/api/wan/wifi/clone-client-mac", {"client_id": cid})[0] == 200)
    req("PUT", "/api/wan/mac", {"source": "wifi", "mac": None})
    req("POST", "/api/wan/captive-portal/assist", {"enabled": False})

    # VPN: WireGuard ephemeral keys + up/down + client routes + profiles
    wg_priv = base64.b64encode(os.urandom(32)).decode("ascii")
    wg_peer = base64.b64encode(os.urandom(32)).decode("ascii")
    req("GET", "/api/vpn")
    req("GET", "/api/vpn/wireguard")
    st_wg, wg_cfg_resp = req("PUT", "/api/vpn/wireguard", {"enabled": False, "auto_start": False, "endpoint": "198.51.100.1:51820", "interface_address": "10.99.0.2/32", "peer_public_key": wg_peer, "private_key": wg_priv, "allowed_ips": ["0.0.0.0/0"], "mtu": 1420})
    check("wg_put_200_redacted", st_wg == 200 and wg_cfg_resp.get("private_key_configured") is True and wg_priv not in json.dumps(wg_cfg_resp), "wg put failed or leaked private_key")
    has_dev_net_tun = os.path.exists("/dev/net/tun")
    require_ceiling = os.environ.get("CI_REQUIRE_CEILING", "").strip().lower() in ("1", "true", "yes", "on")
    env_degraded_ops, env_degraded_reasons, wg_up_tun_missing = [], {}, False
    try:
        _, wg_up = req("POST", "/api/vpn/wireguard/up", {})
    except AssertionError as exc:
        if not has_dev_net_tun and not require_ceiling and "returned unexpected HTTP 500:" in str(exc) and "tun device missing: /dev/net/tun" in str(exc):
            wg_up_tun_missing = True
            env_degraded_ops.append("POST /api/vpn/wireguard/up")
            env_degraded_reasons["POST /api/vpn/wireguard/up"] = "host lacks /dev/net/tun"
            print("WARNING: POST /api/vpn/wireguard/up degraded (host lacks /dev/net/tun; CI_REQUIRE_CEILING is unset); skipping post-up tunnel-active assertion.")
        else:
            raise
    if not wg_up_tun_missing:
        check("wg_up_running", wg_up.get("status", {}).get("running") is True, str(wg_up))
    st_wg_down, wg_down = req("POST", "/api/vpn/wireguard/down", {})
    check("wg_down_stopped", st_wg_down == 200 and wg_down.get("status", {}).get("running") is False, str(wg_down))
    for m, p, b in [
        ("PUT", "/api/vpn/client-routes", {"ip": "192.168.43.55", "table": "ccmni1"}),
        ("DELETE", "/api/vpn/client-routes?ip=192.168.43.55", None),
        ("GET", "/api/vpn/wireguard/profiles", None),
        ("POST", "/api/vpn/wireguard/profiles", {"id": "cov-wg", "name": "CovWG", "endpoint": "198.51.100.1:51820", "interface_address": "10.99.0.2/32", "peer_public_key": wg_peer, "private_key": wg_priv, "allowed_ips": ["0.0.0.0/0"], "activate": False}),
        ("DELETE", "/api/vpn/wireguard/profiles/cov-wg", None),
        ("POST", "/api/vpn/wireguard/import-conf", {"id": "cov-wg-imp", "name": "CovImp", "conf": f"[Interface]\nPrivateKey = {wg_priv}\nAddress = 10.99.0.3/32\n[Peer]\nPublicKey = {wg_peer}\nEndpoint = 198.51.100.2:51820\nAllowedIPs = 0.0.0.0/0\n", "activate": False}),
        ("DELETE", "/api/vpn/wireguard/profiles/cov-wg-imp", None),
        ("PUT", "/api/vpn/kill-switch", {"enabled": False}),
        ("PUT", "/api/vpn/client-policy", {"ip": "192.168.43.55", "policy": "default"}),
    ]:
        req(m, p, b)

    # Plugins full 201..204 lifecycle
    plugin_dir, manifest_toml = stage_cov_plugin(args.data_dir, "cov-plug")
    try:
        req("GET", "/api/plugins")
        check("plugin_installed_201", req("POST", "/api/plugins", {"manifest_toml": manifest_toml})[0] == 201)
        req("GET", "/api/plugins/cov-plug")
        req("GET", "/api/plugins/cov-plug/config")
        check("plugin_config_mutated", req("PUT", "/api/plugins/cov-plug/config", {"values": {"greeting": "world"}})[1].get("values", {}).get("greeting") == "world")
        check("plugin_started", req("POST", "/api/plugins/cov-plug/start", {})[1].get("status", {}).get("state") == "running")
        plogs_ok = wait_until(lambda: "cov-plug-ready" in json.dumps(req("GET", "/api/plugins/cov-plug/logs")[1]), timeout_s=2.0)
        check("plugin_logs_observed", bool(plogs_ok), "missing cov-plug-ready in plugin logs")
        check("plugin_restarted", req("POST", "/api/plugins/cov-plug/restart", {})[1].get("status", {}).get("state") == "running")
        check("plugin_stopped", req("POST", "/api/plugins/cov-plug/stop", {})[1].get("status", {}).get("state") == "stopped")
        check("plugin_deleted_204", req("DELETE", "/api/plugins/cov-plug")[0] == 204)
    finally:
        if os.path.exists(plugin_dir):
            shutil.rmtree(plugin_dir, ignore_errors=True)

    # System reboot + OTA apply -> rollback (both 202)
    check("reboot_202", req("POST", "/api/system/reboot", {})[0] == 202)
    check("ota_apply_202", req("POST", "/api/ota/apply", {}, headers={"Idempotency-Key": "cov-ota-0001"})[0] == 202)
    try:
        st_rb, _ = req("POST", "/api/ota/rollback", {})
    except (http.client.HTTPException, OSError):
        wait_until(lambda: req("GET", "/api/health")[0] == 200, timeout_s=5.0, interval_s=0.05)
        st_rb, _ = req("POST", "/api/ota/rollback", {})
    check("ota_rollback_202", st_rb == 202, f"got {st_rb}")

    # Poll until all SSE events & OpenAPI ops are observed
    def all_observed():
        _, _, _, m_ops, m_sse, _, _ = evaluate_events(read_cov_events(args.coverage_log), expected_ops, allowed_ops, expected_sse)
        return not m_ops and not m_sse and expected_sse.issubset(sse_seen_wire)

    wait_until(all_observed, timeout_s=4.0, interval_s=0.025)
    stop_evt.set()
    t_sse.join(timeout=1.0)
    api._reset_conn()
    ctrl._reset_conn()

    raw_events = read_cov_events(args.coverage_log)
    hit_ops, hit_sse, status_by_op, missing_ops, missing_sse, happy_2xx_ops, non_2xx_only_ops = evaluate_events(
        raw_events, expected_ops, allowed_ops, expected_sse
    )
    env_degraded_set = set(env_degraded_ops)
    unexpected_non_2xx = [(op, codes) for op, codes in non_2xx_only_ops if op not in env_degraded_set]
    expected_happy_total = len(expected_ops - allowed_ops)
    probe_duration_s = round(time.monotonic() - t_start, 3)

    report = {
        "tier": "coverage",
        "ok": (
            len(missing_ops) == 0
            and len(missing_sse) == 0
            and len(unexpected_non_2xx) == 0
            and len(happy_2xx_ops) == expected_happy_total - len(env_degraded_ops)
        ),
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "probe_duration_s": probe_duration_s,
        "openapi_ops_total": len(expected_ops),
        "openapi_ops_allowlisted": len(allowed_ops),
        "openapi_ops_hit": len(hit_ops),
        "happy_path_2xx_count": len(happy_2xx_ops),
        "happy_path_2xx_total": expected_happy_total,
        "env_degraded_ops": env_degraded_ops,
        "env_degraded_reasons": env_degraded_reasons,
        "non_2xx_only_ops": [{"op": op, "statuses": codes} for op, codes in non_2xx_only_ops],
        "missing_ops": missing_ops,
        "sse_expected": sorted(expected_sse),
        "sse_hit": sorted(hit_sse),
        "sse_wire_observed": sorted(sse_seen_wire),
        "missing_sse": missing_sse,
        "assertions": assertions,
        "status_codes_by_op": {k: sorted(v) for k, v in sorted(status_by_op.items())},
    }

    if args.verify_negative_control:
        neg_events = [
            ev for ev in raw_events
            if not (ev.get("kind") == "http" and ev.get("method") == "GET" and ev.get("path") == "/api/status")
            and not (ev.get("kind") == "sse" and ev.get("event") == "WanState")
        ]
        _, _, _, neg_m_ops, neg_m_sse, _, _ = evaluate_events(neg_events, expected_ops, allowed_ops, expected_sse)
        if "GET /api/status" not in neg_m_ops or "WanState" not in neg_m_sse:
            raise AssertionError(f"Negative control failed: missing_ops={neg_m_ops}, missing_sse={neg_m_sse}")
        report["negative_control"] = {
            "ok": True,
            "dropped_op": "GET /api/status",
            "dropped_sse": "WanState",
            "checker_exit_code": 1,
        }
        print("[coverage] PASS: Negative control rejected missing GET /api/status and WanState (rc=1)")

    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
    print(json.dumps({
        "ok": report["ok"],
        "probe_duration_s": probe_duration_s,
        "openapi_ops_hit": report["openapi_ops_hit"],
        "openapi_ops_total": report["openapi_ops_total"],
        "happy_path_2xx_count": report["happy_path_2xx_count"],
        "happy_path_2xx_total": report["happy_path_2xx_total"],
        "env_degraded_ops": report["env_degraded_ops"],
        "env_degraded_reasons": report["env_degraded_reasons"],
        "non_2xx_only_ops": [f"{op}: {codes}" for op, codes in non_2xx_only_ops],
        "missing_ops": missing_ops,
        "sse_hit": report["sse_hit"],
        "missing_sse": missing_sse,
        "assertions_passed": len(assertions),
    }, indent=2))
    if not report["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
