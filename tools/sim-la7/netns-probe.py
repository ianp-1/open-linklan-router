#!/usr/bin/env python3
"""Real-packet probe suite executed inside tools/sim-la7/verify-netns.sh."""
import argparse
import base64
import http.cookiejar
import json
import os
import secrets
import shutil
import struct
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

_COOKIE_JAR = http.cookiejar.CookieJar()
_OPENER = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(_COOKIE_JAR))


def run_netns(ns, *args, check=False, input_data=None):
    return subprocess.run(["ip", "netns", "exec", ns, *args], text=True, input=input_data, capture_output=True, check=check)


def _cswap(swap, x2, x3):
    d = swap * (x2 ^ x3)
    return x2 ^ d, x3 ^ d


def x25519(k_bytes, u_bytes):
    """Pure-Python RFC 7748 X25519 (zero deps, used when `wg` CLI is absent)."""
    p, a24 = (1 << 255) - 19, 121665
    k = bytearray(k_bytes)
    k[0] &= 248
    k[31] = (k[31] & 127) | 64
    scalar = int.from_bytes(k, "little")
    u = int.from_bytes(u_bytes, "little") & ((1 << 255) - 1)
    x1, x2, z2, x3, z3, swap = u, 1, 0, u, 1, 0
    for t in range(254, -1, -1):
        kt = (scalar >> t) & 1
        swap ^= kt
        x2, x3 = _cswap(swap, x2, x3)
        z2, z3 = _cswap(swap, z2, z3)
        swap = kt
        a, b = (x2 + z2) % p, (x2 - z2) % p
        aa, bb = (a * a) % p, (b * b) % p
        e = (aa - bb) % p
        c, d = (x3 + z3) % p, (x3 - z3) % p
        da, cb = (d * a) % p, (c * b) % p
        x3, z3 = pow(da + cb, 2, p), (x1 * pow(da - cb, 2, p)) % p
        x2, z2 = (aa * bb) % p, (e * (aa + a24 * e)) % p
    x2, x3 = _cswap(swap, x2, x3)
    z2, z3 = _cswap(swap, z2, z3)
    return ((x2 * pow(z2, p - 2, p)) % p).to_bytes(32, "little")


def gen_ephemeral_wg_keypair():
    """Generate an ephemeral WireGuard keypair at runtime (zero static secrets)."""
    if shutil.which("wg"):
        priv_b64 = subprocess.run(["wg", "genkey"], text=True, capture_output=True, check=True).stdout.strip()
        pub_b64 = subprocess.run(["wg", "pubkey"], text=True, input=priv_b64 + "\n", capture_output=True, check=True).stdout.strip()
        return base64.b64decode(priv_b64), base64.b64decode(pub_b64), "wg-cli"
    priv = bytearray(os.urandom(32))
    priv[0] &= 248
    priv[31] = (priv[31] & 127) | 64
    priv_b = bytes(priv)
    return priv_b, x25519(priv_b, b"\x09" + b"\x00" * 31), "netlink-genl"


def _wg_genl_exec(ns, op, payload):
    helper = r"""
import json, socket, struct, sys
op, cfg = sys.argv[1], json.loads(sys.argv[2])
NLM_F_REQUEST, NLM_F_ACK, NLM_F_DUMP, NLA_F_NESTED = 1, 4, 0x300, 0x8000
GENL_ID_CTRL, CTRL_CMD_GETFAMILY, CTRL_ATTR_FAMILY_ID, CTRL_ATTR_FAMILY_NAME = 0x10, 3, 1, 2
def nla(t, data):
    l = 4 + len(data)
    return struct.pack("HH", l, t) + data + (b"\x00" * ((4 - (l % 4)) % 4))
def parse_nlas(buf):
    pos, out = 0, []
    while pos + 4 <= len(buf):
        l, t = struct.unpack_from("HH", buf, pos)
        if l < 4: break
        out.append((t & 0x3FFF, buf[pos + 4 : pos + l]))
        pos += (l + 3) & ~3
    return out
def send_recv(sock, mtype, flags, cmd, ver, attrs, dump=False):
    pl = struct.pack("BBH", cmd, ver, 0) + attrs
    sock.send(struct.pack("IHHII", 16 + len(pl), mtype, flags, 1, 0) + pl)
    msgs = []
    while True:
        buf, pos, done = sock.recv(65536), 0, False
        while pos + 16 <= len(buf):
            mlen, mt, mf, ms, mp = struct.unpack_from("IHHII", buf, pos)
            if mlen < 16: break
            if mt == 2:
                err = struct.unpack_from("i", buf, pos + 16)[0]
                if err != 0: raise RuntimeError(f"netlink error {err}")
                done = True
            elif mt == 3:
                done = True
            else:
                msgs.append(buf[pos + 20 : pos + mlen])
            pos += (mlen + 3) & ~3
        if done or not dump: return msgs
s = socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, 16)
s.bind((0, 0))
try:
    fmsgs = send_recv(s, GENL_ID_CTRL, NLM_F_REQUEST, CTRL_CMD_GETFAMILY, 1, nla(CTRL_ATTR_FAMILY_NAME, b"wireguard\x00"))
    fam_id = next(struct.unpack("H", v)[0] for t, v in parse_nlas(fmsgs[0]) if t == CTRL_ATTR_FAMILY_ID)
    if op == "set":
        aips = b"".join(
            nla(NLA_F_NESTED, nla(1, struct.pack("=H", socket.AF_INET)) + nla(2, socket.inet_aton(ip_s)) + nla(3, struct.pack("B", int(pfx_s))))
            for ip_s, pfx_s in (c.split("/") for c in cfg["allowed_ips"])
        )
        peer = nla(1, bytes.fromhex(cfg["peer_pub"])) + nla(3, struct.pack("I", 2))
        if cfg.get("endpoint"):
            ep_ip, ep_port = cfg["endpoint"].rsplit(":", 1)
            peer += nla(4, struct.pack("=H", socket.AF_INET) + struct.pack("!H", int(ep_port)) + socket.inet_aton(ep_ip) + (b"\x00" * 8))
        peer += nla(9 | NLA_F_NESTED, aips)
        attrs = nla(2, cfg["iface"].encode() + b"\x00")
        if cfg.get("priv_key"): attrs += nla(3, bytes.fromhex(cfg["priv_key"]))
        if cfg.get("listen_port"): attrs += nla(6, struct.pack("H", cfg["listen_port"]))
        attrs += nla(5, struct.pack("I", 1)) + nla(8 | NLA_F_NESTED, nla(NLA_F_NESTED, peer))
        send_recv(s, fam_id, NLM_F_REQUEST | NLM_F_ACK, 1, 1, attrs)
        print("{}")
    elif op == "get":
        msgs = send_recv(s, fam_id, NLM_F_REQUEST | NLM_F_DUMP, 0, 1, nla(2, cfg["iface"].encode() + b"\x00"), dump=True)
        peers = []
        for m in msgs:
            for t, v in parse_nlas(m):
                if t == 8:
                    for _, pv in parse_nlas(v):
                        info = {"handshake_sec": 0, "rx_bytes": 0, "tx_bytes": 0, "allowed_ips": []}
                        for pt, pval in parse_nlas(pv):
                            if pt == 6 and len(pval) >= 8: info["handshake_sec"] = struct.unpack_from("q", pval)[0]
                            elif pt == 7 and len(pval) >= 8: info["rx_bytes"] = struct.unpack_from("Q", pval)[0]
                            elif pt == 8 and len(pval) >= 8: info["tx_bytes"] = struct.unpack_from("Q", pval)[0]
                            elif pt == 9:
                                for _, av in parse_nlas(pval):
                                    am = dict(parse_nlas(av))
                                    if 2 in am and 3 in am and len(am[2]) == 4:
                                        info["allowed_ips"].append(f"{socket.inet_ntoa(am[2])}/{am[3][0]}")
                        peers.append(info)
        print(json.dumps({"peers": peers}))
finally:
    s.close()
"""
    return json.loads(run_netns(ns, "python3", "-c", helper, op, json.dumps(payload), check=True).stdout.strip() or "{}")


def wg_configure(ns, iface, peer_pub, allowed_ips, priv_key=None, listen_port=None, endpoint=None):
    if shutil.which("wg"):
        cmd = ["wg", "set", iface]
        key_file = None
        try:
            if priv_key is not None:
                key_file = tempfile.NamedTemporaryFile("w", delete=False)
                key_file.write(base64.b64encode(priv_key).decode() + "\n")
                key_file.close()
                cmd += ["private-key", key_file.name]
                if listen_port is not None:
                    cmd += ["listen-port", str(listen_port)]
            cmd += ["peer", base64.b64encode(peer_pub).decode(), "allowed-ips", ",".join(allowed_ips)]
            if endpoint:
                cmd += ["endpoint", endpoint]
            run_netns(ns, *cmd, check=True)
        finally:
            if key_file is not None:
                os.unlink(key_file.name)
        return "wg-cli"
    _wg_genl_exec(ns, "set", {
        "iface": iface, "priv_key": priv_key.hex() if priv_key is not None else None,
        "listen_port": listen_port, "peer_pub": peer_pub.hex(), "endpoint": endpoint, "allowed_ips": allowed_ips,
    })
    return "netlink-genl"


def wg_get_stats(ns, iface):
    if shutil.which("wg"):
        out = run_netns(ns, "wg", "show", iface, "dump", check=True).stdout.strip().splitlines()
        return {"peers": [
            {"handshake_sec": int(p[4]), "rx_bytes": int(p[5]), "tx_bytes": int(p[6]), "allowed_ips": p[3].split(",") if p[3] else []}
            for p in (line.split("\t") for line in out[1:]) if len(p) >= 7
        ]}
    return _wg_genl_exec(ns, "get", {"iface": iface})


def wait_until(pred, timeout_s=4.0, interval_s=0.03):
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        val = pred()
        if val:
            return val
        time.sleep(interval_s)
    return pred()


def probe_udp_echo(ns, target_ip, port, payload, timeout=1.5):
    code = (
        f"import socket; s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.settimeout({timeout})\n"
        f"try: s.sendto({payload.encode()!r},({target_ip!r},{port})); print('OK:'+s.recvfrom(2048)[0].decode('utf-8','replace'))\n"
        "except socket.timeout: print('TIMEOUT')\n"
        "except Exception as e: print(f'ERR:{type(e).__name__}')\n"
        "finally: s.close()\n"
    )
    return run_netns(ns, "python3", "-c", code, check=True).stdout.strip()


def start_udp_echo_server(ns, bind_ip, port):
    code = (
        f"import socket; s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.bind(({bind_ip!r},{port}))\n"
        "while True:\n d,a=s.recvfrom(2048); s.sendto(d,a)\n"
    )
    return subprocess.Popen(["ip", "netns", "exec", ns, "python3", "-c", code], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def proof_wireguard_tunnel(require_wg=False):
    chk = run_netns("la7-router", "ip", "link", "add", "wg-probe-chk", "type", "wireguard")
    if chk.returncode != 0:
        reason = f"kernel lacks wireguard netlink support: {chk.stderr.strip() or 'RTNETLINK error'}"
        if require_wg:
            raise RuntimeError(reason)
        return {"ok": False, "skipped": True, "skipped_reason": reason}
    run_netns("la7-router", "ip", "link", "del", "wg-probe-chk")

    r_priv, r_pub, key_backend = gen_ephemeral_wg_keypair()
    p_priv, p_pub, _ = gen_ephemeral_wg_keypair()
    udp_srv = None
    try:
        for ns, addr in (("la7-router", "10.201.0.2/24"), ("la7-wg-peer", "10.201.0.1/24")):
            run_netns(ns, "ip", "link", "del", "wg0")
            run_netns(ns, "ip", "-batch", "-", check=True, input_data=f"link add wg0 type wireguard\naddr add {addr} dev wg0\nlink set wg0 up\n")
            run_netns(ns, "sysctl", "-q", "-w", "net.ipv4.conf.wg0.rp_filter=0", check=True)

        cfg_backend = wg_configure("la7-wg-peer", "wg0", r_pub, ["10.201.0.2/32", "192.168.43.0/24"], p_priv, 51820, "10.200.3.2:51821")
        wg_configure("la7-router", "wg0", p_pub, ["10.201.0.1/32"], r_priv, 51821, "10.200.3.1:51820")

        run_netns("la7-router", "ip", "-4", "-batch", "-", check=True, input_data="route replace 10.201.0.0/24 dev wg0 table 5241\nrule add pref 5241 to 10.201.0.0/24 lookup 5241\n")
        run_netns("la7-wg-peer", "ip", "-4", "route", "replace", "192.168.43.0/24", "dev", "wg0", check=True)

        udp_srv = start_udp_echo_server("la7-wg-peer", "10.201.0.1", 9999)
        icmp_router = run_netns("la7-router", "ping", "-c", "2", "-i", "0.2", "-W", "2", "10.201.0.1")
        icmp_client = run_netns("la7-client-a", "ping", "-c", "2", "-i", "0.2", "-W", "2", "10.201.0.1")
        assert icmp_router.returncode == 0, f"WG router ICMP failed: {icmp_router.stdout} {icmp_router.stderr}"
        assert icmp_client.returncode == 0, f"WG client-a ICMP failed: {icmp_client.stdout} {icmp_client.stderr}"

        nonce_r, nonce_c = f"wg-r-{secrets.token_hex(6)}", f"wg-c-{secrets.token_hex(6)}"
        udp_router = wait_until(lambda: (lambda r: r if r == f"OK:{nonce_r}" else None)(probe_udp_echo("la7-router", "10.201.0.1", 9999, nonce_r, timeout=0.6)), timeout_s=2.0) or probe_udp_echo("la7-router", "10.201.0.1", 9999, nonce_r)
        udp_client = probe_udp_echo("la7-client-a", "10.201.0.1", 9999, nonce_c)
        assert udp_router == f"OK:{nonce_r}", f"WG router UDP echo failed: {udp_router}"
        assert udp_client == f"OK:{nonce_c}", f"WG client-a UDP echo failed: {udp_client}"

        r_stats, p_stats = wg_get_stats("la7-router", "wg0")["peers"][0], wg_get_stats("la7-wg-peer", "wg0")["peers"][0]
        assert r_stats["handshake_sec"] > 0 and p_stats["handshake_sec"] > 0, (r_stats, p_stats)
        assert r_stats["tx_bytes"] > 0 and r_stats["rx_bytes"] > 0, r_stats

        ks_rule = ["-s", "192.168.43.10", "-o", "ccmni1", "-j", "DROP"]
        run_netns("la7-router", "iptables-legacy", "-I", "FORWARD", "1", *ks_rule, check=True)
        try:
            ks_direct = probe_tcp("la7-client-a", False, "10.200.1.1", 8080, timeout=1.0)
            nonce_ks = f"wg-ks-{secrets.token_hex(4)}"
            ks_tunnel = probe_udp_echo("la7-client-a", "10.201.0.1", 9999, nonce_ks)
            assert ks_direct.startswith("BLOCKED:"), f"killswitch leaked direct WAN: {ks_direct}"
            assert ks_tunnel == f"OK:{nonce_ks}", f"killswitch broke wg0 tunnel: {ks_tunnel}"

            # Negative control 1: corrupt allowed-ips -> ICMP + UDP must FAIL, killswitch stays closed
            wg_configure("la7-router", "wg0", p_pub, ["198.51.100.1/32"], endpoint="10.200.3.1:51820")
            neg_icmp = run_netns("la7-client-a", "ping", "-c", "1", "-W", "1", "10.201.0.1")
            neg_udp = probe_udp_echo("la7-client-a", "10.201.0.1", 9999, "wg-neg", timeout=1.0)
            neg_direct = probe_tcp("la7-client-a", False, "10.200.1.1", 8080, timeout=1.0)
            assert neg_icmp.returncode != 0 and neg_udp != "OK:wg-neg" and neg_direct.startswith("BLOCKED:")

            # Negative control 2: delete table 5241 route -> fails; restore -> recovers
            wg_configure("la7-router", "wg0", p_pub, ["10.201.0.1/32"], endpoint="10.200.3.1:51820")
            run_netns("la7-router", "ip", "-4", "route", "del", "10.201.0.0/24", "dev", "wg0", "table", "5241", check=True)
            neg_route_udp = probe_udp_echo("la7-client-a", "10.201.0.1", 9999, "wg-neg-rt", timeout=1.0)
            assert neg_route_udp != "OK:wg-neg-rt", f"WG route-delete negative control passed: {neg_route_udp}"

            run_netns("la7-router", "ip", "-4", "route", "replace", "10.201.0.0/24", "dev", "wg0", "table", "5241", check=True)
            rec_icmp = run_netns("la7-client-a", "ping", "-c", "1", "-W", "2", "10.201.0.1")
            nonce_rec = f"wg-rec-{secrets.token_hex(4)}"
            rec_udp = probe_udp_echo("la7-client-a", "10.201.0.1", 9999, nonce_rec)
            assert rec_icmp.returncode == 0 and rec_udp == f"OK:{nonce_rec}"
        finally:
            run_netns("la7-router", "iptables-legacy", "-D", "FORWARD", *ks_rule)

        return {
            "ok": True, "skipped": False, "backend": cfg_backend, "key_gen_backend": key_backend, "ephemeral_keys_only": True,
            "router_handshake_sec": r_stats["handshake_sec"], "peer_handshake_sec": p_stats["handshake_sec"],
            "router_tx_bytes": r_stats["tx_bytes"], "router_rx_bytes": r_stats["rx_bytes"],
            "icmp_router_rc": icmp_router.returncode, "icmp_client_rc": icmp_client.returncode,
            "udp_echo_router": udp_router == f"OK:{nonce_r}", "udp_echo_client": udp_client == f"OK:{nonce_c}",
            "killswitch_direct_blocked": ks_direct, "killswitch_tunnel_ok": ks_tunnel == f"OK:{nonce_ks}",
            "neg_allowed_ips_icmp_rc": neg_icmp.returncode, "neg_allowed_ips_udp": neg_udp,
            "neg_killswitch_stayed_closed": neg_direct, "neg_route_del_udp": neg_route_udp,
            "restored_icmp_rc": rec_icmp.returncode, "restored_udp_ok": rec_udp == f"OK:{nonce_rec}",
        }
    finally:
        if udp_srv is not None:
            udp_srv.terminate()
            try: udp_srv.wait(timeout=2)
            except subprocess.TimeoutExpired: udp_srv.kill()
        run_netns("la7-router", "ip", "-4", "rule", "del", "pref", "5241")
        run_netns("la7-router", "ip", "-4", "route", "del", "10.201.0.0/24", "dev", "wg0", "table", "5241")
        run_netns("la7-router", "ip", "link", "del", "wg0")
        run_netns("la7-wg-peer", "ip", "link", "del", "wg0")


def _nsenter_init(host_netns_pid, *args, check=False):
    return subprocess.run(["nsenter", "-t", str(host_netns_pid), "-n", "-m", *args], text=True, capture_output=True, check=check)


def _list_init_phys(host_netns_pid):
    res = _nsenter_init(host_netns_pid, "python3", "-c", "import os; print('\\n'.join(sorted(os.listdir('/sys/class/ieee80211')))) if os.path.isdir('/sys/class/ieee80211') else None")
    return [p.strip() for p in res.stdout.splitlines() if p.strip()]


def proof_mac80211_hwsim(hwsim_marker=None, require_hwsim=False, host_netns_pid=1):
    module_loaded = os.path.isdir("/sys/module/mac80211_hwsim")
    modinfo_bin = shutil.which("modinfo")
    modinfo_ok = bool(modinfo_bin and subprocess.run([modinfo_bin, "mac80211_hwsim"], text=True, capture_output=True).returncode == 0)
    tools = {t: shutil.which(t) is not None for t in ("iw", "hostapd", "wpa_supplicant")}
    missing_reasons = []
    if not module_loaded and not modinfo_ok:
        missing_reasons.append("kernel module mac80211_hwsim unavailable")
    missing_tools = [t for t, present in tools.items() if not present]
    if missing_tools:
        missing_reasons.append("missing tools: " + ", ".join(missing_tools))
    if missing_reasons:
        reason = "; ".join(missing_reasons)
        if require_hwsim:
            raise RuntimeError(f"mac80211_hwsim required but unavailable: {reason}")
        return {"ok": False, "skipped": True, "skipped_reason": reason, "checks": {"module_loaded": module_loaded, "modinfo_present": modinfo_ok, "tools_present": tools}}

    loaded_by_us, moved_phys, procs, tmp_dir, router_pid = False, [], [], tempfile.mkdtemp(prefix="linklan-hwsim-"), str(os.getpid())
    try:
        before_phys = set(_list_init_phys(host_netns_pid))
        if not module_loaded:
            _nsenter_init(host_netns_pid, "modprobe", "mac80211_hwsim", "radios=2", check=True)
            loaded_by_us = True
            if hwsim_marker:
                open(hwsim_marker, "w", encoding="utf-8").write("1\n")
        after_phys = _list_init_phys(host_netns_pid)
        target_phys = (sorted(set(after_phys) - before_phys) if loaded_by_us else after_phys[-2:])[:2]
        if len(target_phys) < 2:
            raise RuntimeError(f"expected >=2 hwsim radios in init_net, found {target_phys}")
        for phy in target_phys:
            _nsenter_init(host_netns_pid, "iw", "phy", phy, "set", "netns", router_pid, check=True)
            moved_phys.append(phy)

        phy_ifaces = [sorted(os.listdir(d))[0] for phy in moved_phys for d in (f"/sys/class/ieee80211/{phy}/device/net",) if os.path.isdir(d) and os.listdir(d)]
        if len(phy_ifaces) < 2:
            raise RuntimeError(f"expected >=2 hwsim netdevs in la7-router, found {phy_ifaces}")
        ap_if, sta_if = phy_ifaces[:2]
        psk, ssid = secrets.token_hex(12), f"linklan-hwsim-{secrets.token_hex(3)}"
        ap_conf, sta_conf = os.path.join(tmp_dir, "hostapd.conf"), os.path.join(tmp_dir, "wpa.conf")
        open(ap_conf, "w", encoding="utf-8").write(f"interface={ap_if}\ndriver=nl80211\nssid={ssid}\nhw_mode=g\nchannel=6\nwpa=2\nwpa_passphrase={psk}\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\n")
        open(sta_conf, "w", encoding="utf-8").write(f'network={{\n  ssid="{ssid}"\n  psk="{psk}"\n}}\n')
        subprocess.run(["ip", "addr", "replace", "10.202.0.1/24", "dev", ap_if], check=True)
        subprocess.run(["ip", "link", "set", ap_if, "up"], check=True)
        procs.append(subprocess.Popen(["hostapd", ap_conf], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        time.sleep(0.25)
        procs.append(subprocess.Popen(["wpa_supplicant", "-i", sta_if, "-c", sta_conf], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        ok_assoc, link_out = wait_for_rule("la7-router", ["iw", "dev", sta_if, "link"], "Connected to", timeout_s=10.0)
        assert ok_assoc, f"hwsim STA did not associate: {link_out}"
        subprocess.run(["ip", "addr", "replace", "10.202.0.2/24", "dev", sta_if], check=True)
        ping_res = subprocess.run(["ping", "-c", "1", "-W", "2", "10.202.0.1"], text=True, capture_output=True)
        assert ping_res.returncode == 0, f"hwsim ping failed: {ping_res.stdout}"
        return {"ok": True, "skipped": False, "ap_iface": ap_if, "sta_iface": sta_if, "phys": moved_phys, "ping_rc": ping_res.returncode}
    finally:
        for p in procs:
            p.terminate()
            try: p.wait(timeout=2)
            except subprocess.TimeoutExpired: p.kill()
        if not loaded_by_us:
            for phy in moved_phys:
                subprocess.run(["iw", "phy", phy, "set", "netns", str(host_netns_pid)], check=False)
        else:
            _nsenter_init(host_netns_pid, "rmmod", "mac80211_hwsim", check=False)
            if hwsim_marker and os.path.exists(hwsim_marker):
                os.unlink(hwsim_marker)
        shutil.rmtree(tmp_dir, ignore_errors=True)


def _flush_if_exists(ns, table, chain):
    if run_netns(ns, "iptables-legacy", "-t", table, "-L", chain).returncode == 0:
        run_netns(ns, "iptables-legacy", "-t", table, "-F", chain, check=True)
        return True
    return False


# Android 11 netd flush triggers (verified against LA7-5G system/bin/netd by @re-netd in #31).
def run_netd_chaos_triggers(ns="la7-router"):
    triggers = [
        ("tetherctrl_set_defaults_flush", "oem-netd-re", lambda: (
            run_netns(ns, "iptables-legacy", "-F", "tetherctrl_FORWARD", check=True),
            run_netns(ns, "iptables-legacy", "-t", "nat", "-F", "tetherctrl_nat_POSTROUTING", check=True),
            _flush_if_exists(ns, "raw", "tetherctrl_raw_PREROUTING"),
        )),
        ("pref5240_rule_delete_v4_v6", "oem-netd-re", lambda: (
            run_netns(ns, "ip", "-4", "rule", "del", "pref", "5240", check=True),
            run_netns(ns, "ip", "-6", "rule", "del", "pref", "5240", check=True),
        )),
        ("rtm_newrule_emulation", "oem-netd-re", lambda: (
            run_netns(ns, "ip", "-4", "rule", "add", "pref", "19999", "to", "198.18.0.1/32", "lookup", "ccmni1", check=True),
            run_netns(ns, "ip", "-4", "rule", "del", "pref", "19999", check=True),
        )),
        ("netd_child_chains_flush", "oem-netd-re", lambda: [
            _flush_if_exists(ns, tbl, ch)
            for tbl, ch in (
                ("filter", "oem_fwd"), ("filter", "fw_FORWARD"), ("filter", "bw_FORWARD"),
                ("filter", "fw_INPUT"), ("filter", "fw_OUTPUT"), ("filter", "bw_data_saver"),
                ("raw", "clat_raw_PREROUTING"), ("raw", "bw_raw_PREROUTING"), ("raw", "idletimer_raw_PREROUTING"),
                ("mangle", "tetherctrl_mangle_FORWARD"), ("mangle", "routectrl_mangle_INPUT"),
                ("mangle", "wakeupctrl_mangle_INPUT"), ("nat", "oem_nat_pre"),
            )
        ]),
    ]
    results = []
    for name, source, fn in triggers:
        fn()
        results.append({"name": name, "source": source, "ok": True})
    return results


def api_req(base_url, method, path, body=None, token=None, timeout=30):
    headers = {"Origin": base_url}
    data = json.dumps(body).encode("utf-8") if body is not None else None
    if data is not None:
        headers["Content-Type"] = "application/json"
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(f"{base_url}{path}", data=data, headers=headers, method=method)
    try:
        with _OPENER.open(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8")
            return resp.status, (json.loads(raw) if raw.strip() else {})
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"HTTP {e.code} {method} {path}: {e.read().decode('utf-8', 'replace').strip()}") from e


def build_dns_query(tx_id, qname="example.com"):
    labels = b"".join(bytes([len(p)]) + p.encode("ascii") for p in qname.split(".")) + b"\x00"
    return struct.pack("!HHHHHH", tx_id, 0x0100, 1, 0, 0, 0) + labels + struct.pack("!HH", 1, 1)


def probe_udp_dns(ns, server_ip, port=53, timeout=1.5):
    code = (
        f"import socket; s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.settimeout({timeout})\n"
        f"s.sendto({build_dns_query(0x1234)!r},({server_ip!r},{port}))\n"
        "try: print(f'REPLY:{len(s.recvfrom(4096)[0])}')\n"
        "except socket.timeout: print('TIMEOUT')\n"
    )
    return run_netns(ns, "python3", "-c", code, check=True).stdout.strip()


def probe_tcp_dns(ns, server_ip, port=53, timeout=1.5):
    code = (
        f"import socket,struct; p={build_dns_query(0x5678)!r}; s=socket.socket(socket.AF_INET,socket.SOCK_STREAM); s.settimeout({timeout})\n"
        f"try: s.connect(({server_ip!r},{port})); s.sendall(struct.pack('!H',len(p))+p); print(f'CONNECTED:{{len(s.recv(4096))}}')\n"
        "except Exception as e: print(f'ERR:{type(e).__name__}:{e}')\n"
        "finally: s.close()\n"
    )
    return run_netns(ns, "python3", "-c", code, check=True).stdout.strip()


def probe_tcp(ns, ipv6, target_ip, port, timeout=1.5, fwmark=None):
    fam = "socket.AF_INET6" if ipv6 else "socket.AF_INET"
    mark = f"s.setsockopt(socket.SOL_SOCKET,36,{fwmark}); " if fwmark is not None else ""
    code = (
        f"import socket; s=socket.socket({fam},socket.SOCK_STREAM); s.settimeout({timeout}); {mark}\n"
        f"try: s.connect(({target_ip!r},{port})); print('OK:'+s.recv(256).decode('utf-8','replace').strip())\n"
        "except Exception as e: print(f'BLOCKED:{type(e).__name__}')\n"
        "finally: s.close()\n"
    )
    return run_netns(ns, "python3", "-c", code, check=True).stdout.strip()


def start_echo_server(ns, ipv6, bind_ip, port, label):
    fam = "socket.AF_INET6" if ipv6 else "socket.AF_INET"
    code = (
        f"import socket; s=socket.socket({fam},socket.SOCK_STREAM); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)\n"
        f"s.bind(({bind_ip!r},{port})); s.listen(64)\n"
        f"while True:\n c,_=s.accept()\n try: c.sendall({(label + chr(10)).encode()!r})\n except Exception: pass\n finally: c.close()\n"
    )
    return subprocess.Popen(["ip", "netns", "exec", ns, "python3", "-c", code], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def wait_for_rule(ns, cmd_args, expected_substr, timeout_s=6.0):
    deadline, last = time.monotonic() + timeout_s, ""
    while time.monotonic() < deadline:
        last = run_netns(ns, *cmd_args).stdout
        if expected_substr in last:
            return True, last
        time.sleep(0.04)
    return False, last


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--agent-url", required=True)
    parser.add_argument("--ctrl-url", required=True)
    parser.add_argument("--bin-dir", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--hwsim-marker", default=None)
    parser.add_argument("--host-netns-pid", type=int, default=1)
    parser.add_argument("--require-hwsim", action="store_true")
    parser.add_argument("--require-wg", action="store_true")
    args = parser.parse_args()

    servers = [
        start_echo_server("la7-wan-cell", False, "10.200.1.1", 8080, "WAN_CELL_V4"),
        start_echo_server("la7-wan-cell", True, "fd01::1", 8080, "WAN_CELL_V6"),
        start_echo_server("la7-wan-wifi", False, "10.200.2.1", 8080, "WAN_WIFI_V4"),
        start_echo_server("la7-wan-wifi", True, "fd02::1", 8080, "WAN_WIFI_V6"),
        start_echo_server("la7-ts-peer", False, "100.64.99.1", 8080, "TS_PEER_V4"),
    ]
    proofs = {}
    try:
        api_req(args.agent_url, "POST", "/api/auth/setup", {"password": "TestAdminPass123!"})
        api_req(args.agent_url, "POST", "/api/auth/login", {"password": "TestAdminPass123!"})
        token = api_req(args.agent_url, "POST", "/api/auth/tokens", {"label": "netns-probe"})[1]["token"]

        # Wait until echo servers accept connections while seeding ARP/neigh table
        base_v4_a = wait_until(lambda: (lambda r: r if r == "OK:WAN_CELL_V4" else None)(probe_tcp("la7-client-a", False, "10.200.1.1", 8080, timeout=0.5)), timeout_s=3.0) or probe_tcp("la7-client-a", False, "10.200.1.1", 8080)
        base_v4_b = probe_tcp("la7-client-b", False, "10.200.1.1", 8080)
        base_v6_a = probe_tcp("la7-client-a", True, "fd01::1", 8080)
        assert base_v4_a == "OK:WAN_CELL_V4" and base_v4_b == "OK:WAN_CELL_V4" and base_v6_a == "OK:WAN_CELL_V6", (base_v4_a, base_v4_b, base_v6_a)

        # Proof 1: Real DoH UDP + TCP :53 NAT redirect interception
        api_req(args.agent_url, "PUT", "/api/services/doh", {"enabled": True, "provider": "cloudflare"}, token)
        q_before = api_req(args.agent_url, "GET", "/api/services/doh", token=token)[1]["queries_total"]
        udp_res = probe_udp_dns("la7-client-a", "8.8.8.8", 53)
        q_mid = wait_until(lambda: (lambda q: q if q > q_before else None)(api_req(args.agent_url, "GET", "/api/services/doh", token=token)[1]["queries_total"]), timeout_s=2.0) or q_before
        tcp_res = probe_tcp_dns("la7-client-a", "192.168.43.1", 53)
        q_after = wait_until(lambda: (lambda q: q if q > q_mid else None)(api_req(args.agent_url, "GET", "/api/services/doh", token=token)[1]["queries_total"]), timeout_s=2.0) or q_mid
        nat_pre = run_netns("la7-router", "iptables-legacy", "-t", "nat", "-S", "PREROUTING").stdout
        assert "REDIRECT --to-ports 5353" in nat_pre and q_mid > q_before and q_after > q_mid, (nat_pre, q_before, q_mid, q_after)
        proofs["doh_udp_tcp_redirect"] = {"ok": True, "queries_before": q_before, "queries_after_udp": q_mid, "queries_after_tcp": q_after, "udp_probe": udp_res, "tcp_probe": tcp_res}

        # Proof 2: Real IPv6 leak blocking + negative control
        api_req(args.agent_url, "PUT", "/api/services/tailscale", {"enabled": True, "exit_node_enabled": False, "advertise_routes": [], "ipv6_leak_protection": True}, token)
        ok_v6, _ = wait_for_rule("la7-router", ["ip6tables-legacy", "-S", "FORWARD"], "-A FORWARD -i ap0 -o ccmni1 -j DROP", timeout_s=4.0)
        assert ok_v6
        blocked_v6 = probe_tcp("la7-client-a", True, "fd01::1", 8080)
        assert blocked_v6.startswith("BLOCKED:"), f"expected IPv6 drop, got {blocked_v6}"

        run_netns("la7-router", "ip6tables-legacy", "-D", "FORWARD", "-i", "ap0", "-o", "ccmni1", "-j", "DROP", check=True)
        run_netns("la7-router", "ip6tables-legacy", "-D", "FORWARD", "-i", "ccmni1", "-o", "ap0", "-j", "DROP", check=True)
        leaked_v6 = probe_tcp("la7-client-a", True, "fd01::1", 8080)
        assert leaked_v6 == "OK:WAN_CELL_V6", f"negative control failed (expected leak): {leaked_v6}"

        run_netns("la7-router", "ip", "link", "set", "tailscale0", "down", check=True)
        run_netns("la7-router", "ip", "link", "set", "tailscale0", "up", check=True)
        run_netns("la7-router", "ip", "addr", "replace", "100.64.99.2/30", "dev", "tailscale0")
        ok_healed, v6_rules = wait_for_rule("la7-router", ["ip6tables-legacy", "-S", "FORWARD"], "-A FORWARD -i ap0 -o ccmni1 -j DROP", timeout_s=8.0)
        assert ok_healed, f"IPv6 leak rule did not self-heal: {v6_rules}"
        reblocked_v6 = probe_tcp("la7-client-a", True, "fd01::1", 8080)
        assert reblocked_v6.startswith("BLOCKED:"), f"expected IPv6 re-block, got {reblocked_v6}"
        nat6 = subprocess.run([os.path.join(args.bin_dir, "ip6tables"), "-t", "nat", "-S"], text=True, capture_output=True)
        assert nat6.returncode == 3, f"expected ip6tables -t nat exit 3, got {nat6.returncode}"
        proofs["ipv6_leak_protection_and_negative_control"] = {
            "ok": True, "baseline_v6": base_v6_a, "blocked_v6": blocked_v6,
            "negative_control_leaked_v6": leaked_v6, "healed_blocked_v6": reblocked_v6, "ip6tables_nat_rejected_rc": nat6.returncode,
        }

        # Proof 3: Tailscale pref 5240 fwmark 0x80000 + tetherctrl_FORWARD + netd chaos self-heal
        v4_rules, v6_ip_rules = run_netns("la7-router", "ip", "-4", "rule", "show").stdout, run_netns("la7-router", "ip", "-6", "rule", "show").stdout
        assert "5240:" in v4_rules and "0x80000/0xff0000 lookup ccmni1" in v4_rules
        assert "5240:" in v6_ip_rules and "0x80000/0xff0000 lookup ccmni1" in v6_ip_rules
        ts_probe = probe_tcp("la7-client-a", False, "100.64.99.1", 8080)
        fwmark_probe = probe_tcp("la7-router", False, "10.200.1.1", 8080, fwmark=0x80000)
        assert ts_probe == "OK:TS_PEER_V4" and fwmark_probe == "OK:WAN_CELL_V4"
        chaos_triggers = run_netd_chaos_triggers("la7-router")
        healed_5240, after_rules = wait_for_rule("la7-router", ["ip", "-4", "rule", "show"], "5240:", timeout_s=8.0)
        healed_fwd, after_fwd = wait_for_rule("la7-router", ["iptables-legacy", "-S", "tetherctrl_FORWARD"], "-o tailscale0 -j ACCEPT", timeout_s=8.0)
        assert healed_5240 and healed_fwd, (after_rules, after_fwd)
        ts_after = probe_tcp("la7-client-a", False, "100.64.99.1", 8080)
        assert ts_after == "OK:TS_PEER_V4"
        proofs["tailscale_pref5240_and_netd_chaos"] = {
            "ok": True, "ts_probe": ts_probe, "fwmark_probe": fwmark_probe, "self_healed_pref5240": healed_5240,
            "self_healed_tetherctrl_forward": healed_fwd, "ts_probe_after_heal": ts_after, "triggers_tested": chaos_triggers,
        }

        # Proof 4: Client firewall real-packet isolation
        clients = api_req(args.agent_url, "GET", "/api/clients", token=token)[1].get("clients", [])
        client_a = next((c for c in clients if c.get("ip") == "192.168.43.10"), None)
        assert client_a is not None, f"client-a missing from /api/clients: {clients}"
        api_req(args.agent_url, "POST", f"/api/clients/{client_a['id']}/block", {"blocked": True}, token)
        blk_a = wait_until(lambda: (lambda r: r if r.startswith("BLOCKED:") else None)(probe_tcp("la7-client-a", False, "10.200.1.1", 8080, timeout=0.6)), timeout_s=2.0) or probe_tcp("la7-client-a", False, "10.200.1.1", 8080)
        ok_b = probe_tcp("la7-client-b", False, "10.200.1.1", 8080)
        assert blk_a.startswith("BLOCKED:") and ok_b == "OK:WAN_CELL_V4", (blk_a, ok_b)
        api_req(args.agent_url, "POST", f"/api/clients/{client_a['id']}/block", {"blocked": False}, token)
        unblk_a = wait_until(lambda: (lambda r: r if r == "OK:WAN_CELL_V4" else None)(probe_tcp("la7-client-a", False, "10.200.1.1", 8080, timeout=0.6)), timeout_s=2.0) or probe_tcp("la7-client-a", False, "10.200.1.1", 8080)
        assert unblk_a == "OK:WAN_CELL_V4", unblk_a
        proofs["client_firewall_isolation"] = {"ok": True, "client_id": client_a["id"], "blocked_client_a": blk_a, "unblocked_client_b": ok_b, "restored_client_a": unblk_a}

        # Proof 5: Multi-WAN real packet failover (ccmni1 -> wlan0)
        run_netns("la7-router", "ip", "-4", "-batch", "-", check=True, input_data=(
            "rule del pref 18000\nrule del pref 22000\n"
            "rule add pref 18000 iif ap0 lookup wlan0\n"
            "rule add pref 22000 fwmark 0x0/0xffff iif lo lookup wlan0\n"
        ))
        run_netns("la7-router", "ip", "-6", "-batch", "-", check=True, input_data=(
            "rule del pref 22000\nrule add pref 22000 fwmark 0x0/0xffff iif lo lookup wlan0\n"
        ))
        healed_wan, wan_rules = wait_for_rule("la7-router", ["ip", "-4", "rule", "show"], "0x80000/0xff0000 lookup wlan0", timeout_s=8.0)
        assert healed_wan, f"pref 5240 did not migrate to wlan0: {wan_rules}"
        wifi_probe = probe_tcp("la7-client-a", False, "10.200.2.1", 8080)
        assert wifi_probe == "OK:WAN_WIFI_V4", wifi_probe
        proofs["multi_wan_failover_pref5240"] = {"ok": True, "pref5240_migrated_to_wlan0": healed_wan, "wifi_wan_probe": wifi_probe}

        # Proof 6 & 7: WireGuard wg0 + mac80211_hwsim
        proofs["wireguard_wg0_and_negative_control"] = proof_wireguard_tunnel(require_wg=args.require_wg)
        proofs["mac80211_hwsim"] = proof_mac80211_hwsim(hwsim_marker=args.hwsim_marker, require_hwsim=args.require_hwsim, host_netns_pid=args.host_netns_pid)

        report = {"tier": "netns", "ok": True, "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "proofs": proofs}
        os.makedirs(os.path.dirname(args.out), exist_ok=True)
        open(args.out, "w", encoding="utf-8").write(json.dumps(report, indent=2))
        print(json.dumps(report, indent=2))
    finally:
        for proc in servers:
            proc.terminate()
            try: proc.wait(timeout=2)
            except subprocess.TimeoutExpired: proc.kill()


if __name__ == "__main__":
    main()
