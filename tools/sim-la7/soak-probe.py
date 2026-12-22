#!/usr/bin/env python3
"""Soak & leak probe executed against a running linklan-agent + sim-la7."""
import argparse
import concurrent.futures
import http.client
import json
import os
import time
import urllib.parse


def read_proc_stats(pid):
    rss_kb = None
    fd_count = None
    try:
        with open(f"/proc/{pid}/status", "r", encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    rss_kb = int(line.split()[1])
                    break
    except OSError:
        pass
    try:
        fd_count = len(os.listdir(f"/proc/{pid}/fd"))
    except OSError:
        pass
    return {"rss_kb": rss_kb, "fd_count": fd_count}


class KeepAliveSession:
    def __init__(self, base_url):
        self.base_url = base_url.rstrip("/")
        parsed = urllib.parse.urlsplit(self.base_url)
        self.host = parsed.hostname or "127.0.0.1"
        self.port = parsed.port or (443 if parsed.scheme == "https" else 80)
        self.conn = None
        self.cookies = {}

    def _connect(self):
        if self.conn is None:
            self.conn = http.client.HTTPConnection(self.host, self.port, timeout=10)

    def close(self):
        if self.conn is not None:
            try:
                self.conn.close()
            except Exception:
                pass
            self.conn = None

    def _save_cookies(self, resp):
        for raw in resp.headers.get_all("Set-Cookie") or []:
            pair = raw.split(";", 1)[0].strip()
            if "=" in pair:
                k, v = pair.split("=", 1)
                self.cookies[k] = v

    def request(self, method, path, body=None, token=None):
        headers = {"Origin": self.base_url, "Connection": "keep-alive"}
        if self.cookies:
            headers["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.cookies.items())
        data = None
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        if token:
            headers["Authorization"] = f"Bearer {token}"
        for attempt in range(2):
            try:
                self._connect()
                self.conn.request(method, path, body=data, headers=headers)
                resp = self.conn.getresponse()
                raw = resp.read().decode("utf-8", errors="replace")
                self._save_cookies(resp)
                return resp.status, (json.loads(raw) if raw.strip().startswith(("{", "[")) else {})
            except (http.client.HTTPException, OSError):
                self.close()
                if attempt == 1:
                    raise


def run_sse_cycle(base_url, token, max_lines=6):
    parsed = urllib.parse.urlsplit(base_url)
    host = parsed.hostname or "127.0.0.1"
    port = parsed.port or 80
    conn = http.client.HTTPConnection(host, port, timeout=3.0)
    seen = 0
    try:
        conn.request("GET", "/api/events", headers={"Authorization": f"Bearer {token}"})
        resp = conn.getresponse()
        lines = 0
        while lines < max_lines:
            line = resp.readline()
            if not line:
                break
            lines += 1
            if line.startswith(b"event:"):
                seen += 1
                break
    except (TimeoutError, OSError, http.client.HTTPException):
        pass
    finally:
        try:
            conn.close()
        except Exception:
            pass
    return seen


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--label", required=True)
    parser.add_argument("--agent-url", required=True)
    parser.add_argument("--ctrl-url", required=True)
    parser.add_argument("--agent-pid", type=int, required=True)
    parser.add_argument("--sse-cycles", type=int, default=50)
    parser.add_argument("--api-polls", type=int, default=200)
    parser.add_argument("--concurrency", type=int, default=1)
    parser.add_argument("--max-rss-kb", type=int, default=0, help="0 skips RSS cap (e.g. QEMU overhead)")
    parser.add_argument("--max-fd-drift", type=int, default=2)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()

    api = KeepAliveSession(args.agent_url)
    ctrl = KeepAliveSession(args.ctrl_url)
    api.request("POST", "/api/auth/setup", {"password": "TestAdminPass123!"})
    api.request("POST", "/api/auth/login", {"password": "TestAdminPass123!"})
    _, tok = api.request("POST", "/api/auth/tokens", {"label": f"soak-{args.label}"})
    token = tok["token"]

    # Warm up connection pools, caches, and one SSE cycle before taking baseline
    endpoints = ["/api/health", "/api/status", "/api/power/charging", "/api/power/thermals", "/api/modem/bands"]
    for p in endpoints:
        api.request("GET", p, token=token)
    run_sse_cycle(args.agent_url, token)
    time.sleep(0.15)
    baseline = read_proc_stats(args.agent_pid)

    t0 = time.monotonic()
    sse_events = 0
    conc = max(1, args.concurrency)
    if conc == 1:
        for i in range(args.sse_cycles):
            sse_events += run_sse_cycle(args.agent_url, token)
            if i == args.sse_cycles // 3:
                ctrl.request("POST", "/_sim/scenario", {"action": "signal_loss"})
            elif i == (2 * args.sse_cycles) // 3:
                ctrl.request("POST", "/_sim/scenario", {"action": "signal_restore"})
    else:
        loss_at = args.sse_cycles // 3
        restore_at = (2 * args.sse_cycles) // 3
        with concurrent.futures.ThreadPoolExecutor(max_workers=conc) as pool:
            futs = []
            for i in range(args.sse_cycles):
                futs.append(pool.submit(run_sse_cycle, args.agent_url, token))
                if i == loss_at:
                    ctrl.request("POST", "/_sim/scenario", {"action": "signal_loss"})
                elif i == restore_at:
                    ctrl.request("POST", "/_sim/scenario", {"action": "signal_restore"})
            for fut in concurrent.futures.as_completed(futs):
                sse_events += fut.result()

    errors_5xx = 0
    for i in range(args.api_polls):
        ep = endpoints[i % len(endpoints)]
        code, _ = api.request("GET", ep, token=token)
        if code >= 500:
            errors_5xx += 1

    api.close()
    ctrl.close()

    # Poll FD count until flat (max 0.5s) instead of sleeping blindly
    deadline = time.monotonic() + 0.5
    after = read_proc_stats(args.agent_pid)
    while time.monotonic() < deadline:
        if baseline["fd_count"] is not None and after["fd_count"] is not None and after["fd_count"] - baseline["fd_count"] <= args.max_fd_drift:
            break
        time.sleep(0.05)
        after = read_proc_stats(args.agent_pid)
    elapsed_s = round(time.monotonic() - t0, 2)

    fd_drift = None
    if baseline["fd_count"] is not None and after["fd_count"] is not None:
        fd_drift = after["fd_count"] - baseline["fd_count"]

    checks = {
        "zero_5xx": errors_5xx == 0,
        "sse_received_events": sse_events >= max(1, args.sse_cycles // 2),
        "fd_flat": fd_drift is not None and fd_drift <= args.max_fd_drift,
    }
    if args.max_rss_kb > 0:
        checks["rss_within_cap"] = after["rss_kb"] is not None and after["rss_kb"] <= args.max_rss_kb

    report = {
        "label": args.label,
        "ok": all(checks.values()),
        "elapsed_s": elapsed_s,
        "concurrency": conc,
        "sse_cycles": args.sse_cycles,
        "sse_events": sse_events,
        "api_polls": args.api_polls,
        "errors_5xx": errors_5xx,
        "baseline": baseline,
        "after": after,
        "fd_drift": fd_drift,
        "max_fd_drift": args.max_fd_drift,
        "max_rss_kb": args.max_rss_kb,
        "checks": checks,
    }
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
    print(json.dumps(report, indent=2))
    if not report["ok"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
