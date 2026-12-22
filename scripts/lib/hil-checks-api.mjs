// Suites 1-4 and 7 of the Tailscale HIL suite: pre-flight, security, read-only GETs + redaction audit, SSE + leak check, zero drift.
import {
  AGENT_RSS_CEILING_BYTES, LCD_PSS_CEILING_KB, agentPortFromUrl,
  assertNotBannedHttp, redact, captureDeviceBaseline, diffBaselines,
} from "./hil-adb.mjs";
import { allNumbersFinite, responseSchema, validateSchema } from "./hil-http.mjs";

export class Report {
  constructor() { this.suites = []; this.cur = null; this.notes = []; }
  begin(name) { this.cur = { name, checks: [] }; this.suites.push(this.cur); console.log(`\n=== ${name} ===`); }
  async check(name, fn, { warnOnly = false } = {}) {
    const t0 = Date.now();
    let status = "pass", detail = "";
    try {
      const r = await fn();
      if (typeof r === "string") detail = r;
      else if (r?.warn) { status = "warn"; detail = r.warn; }
    } catch (e) { status = warnOnly ? "warn" : "fail"; detail = e.message; }
    detail = String(redact(detail)).slice(0, 300);
    this.cur.checks.push({ name, status, detail, ms: Date.now() - t0 });
    console.log(`[${status.toUpperCase()}] ${name}${detail ? ` -- ${detail}` : ""}`);
    return status !== "fail";
  }
  skip(name, why) { this.cur.checks.push({ name, status: "skip", detail: why, ms: 0 }); console.log(`[SKIP] ${name} -- ${why}`); }
  note(msg) { this.notes.push(redact(msg)); console.log(`[NOTE] ${redact(msg)}`); }
  counts() { return this.suites.map((s) => ({ suite: s.name, ...Object.fromEntries(["pass", "fail", "warn", "skip"].map((k) => [k, s.checks.filter((c) => c.status === k).length])) })); }
  get failed() { return this.suites.some((s) => s.checks.some((c) => c.status === "fail")); }
  toJSON() { return { suites: this.suites, counts: this.counts(), notes: this.notes }; }
}

export const must = (cond, msg) => { if (!cond) throw new Error(msg); };
export const expectStatus = (res, code = 200) => must(res.status === code, `status: expected ${code}, got ${res.status}${res.json?.message ? `: ${String(res.json.message).slice(0, 160)}` : ""}`);
export const eq = (a, b, label) => must(a === b, `${label}: expected ${JSON.stringify(b)}, got ${JSON.stringify(a)}`);
const TS_IP = /^100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}$/;

export async function suitePreflight(ctx) {
  const { adb, report: r, client, dataDir, before } = ctx;
  r.begin("Suite 1: Pre-flight & Hardware Hygiene");
  const prop = (k) => adb.shell(`getprop ${k}`).trim();
  await r.check("ro.product.model == LA7-5G", () => eq(prop("ro.product.model"), "LA7-5G", "model"));
  await r.check("persist.sys.usb.config contains adb (read-only)", () => must(prop("persist.sys.usb.config").includes("adb"), "usb config lacks adb"));
  await r.check("adbd running", () => eq(prop("init.svc.adbd"), "running", "adbd"));
  await r.check("service.adb.tcp.port == 5555", () => eq(prop("service.adb.tcp.port"), "5555", "adb tcp port"));
  await r.check("state/dev_adb_tailscale present", () => eq(before.dev_adb_tailscale, "present", "dev_adb_tailscale"));
  await r.check("boot-stub sharedUserId android.uid.system", () => must(/android\.uid\.system/.test(adb.shell("dumpsys package com.openlinklan.bootstub | grep -i shareduser", { soft: true })), "bootstub not system uid"));
  await r.check("apps/lcd running + private memory <= 32 MB", () => {
    must(before.lcd_pid, "com.openlinklan.lcd not running");
    must(before.lcd_private_kb !== null && before.lcd_private_kb <= 32 * 1024, `private mem ${before.lcd_private_kb} KB > 32 MB`);
    return `pid ok, private=${before.lcd_private_kb} KB`;
  });
  await r.check(`apps/lcd PSS <= ${LCD_PSS_CEILING_KB} KB ceiling (hil-smoke)`, () => {
    if (before.lcd_pss_kb > LCD_PSS_CEILING_KB) return { warn: `PSS ${before.lcd_pss_kb} KB > ${LCD_PSS_CEILING_KB} KB; shared framework pages dominate (see private check)` };
    return `PSS ${before.lcd_pss_kb} KB`;
  });
  await r.check("tailscaled running", () => must(adb.shell("pidof tailscaled", { soft: true }).trim(), "tailscaled not running"));
  await r.check("ip -4 rule: tailscale policy rule at priority < 10000", () => {
    const hit = before.ip4_rule.split("\n").find((l) => /lookup (52|tailscale)\b/.test(l));
    must(hit, "no tailscale lookup rule");
    must(parseInt(hit, 10) < 10000, `tailscale rule priority ${parseInt(hit, 10)} >= 10000`);
  });
  await r.check("port 5555 firewalled: lo + tailscale0 ACCEPT then DROP", () => {
    const rules = before.iptables.split("\n").filter((l) => /--dport 5555\b/.test(l));
    const idx = (re) => rules.findIndex((l) => re.test(l));
    const [lo, ts, drop] = [idx(/-i lo .*ACCEPT/), idx(/-i tailscale0 .*ACCEPT/), idx(/-j DROP/)];
    must(lo >= 0 && ts >= 0 && drop >= 0 && lo < drop && ts < drop, `rules=${rules.length} lo=${lo} ts=${ts} drop=${drop}`);
  });
  await r.check("tether_offload_disabled == 1", () => eq(before.tether_offload_disabled, "1", "tether_offload_disabled"));
  await r.check("GET /api/health ok, rild_connected, rss <= 24 MiB, no panic", async () => {
    const h = (await client.get("/api/health")).json;
    must(["ok", "degraded"].includes(h?.status) && h.status === "ok", `status=${h?.status}`);
    eq(h.rild_connected, true, "rild_connected");
    must(h.rss_bytes <= AGENT_RSS_CEILING_BYTES, `rss_bytes=${h.rss_bytes}`);
    eq(h.last_panic_summary, null, "last_panic_summary");
    ctx.health0 = h;
    return `rss=${h.rss_bytes} fd=${h.fd_count} slot=${h.active_slot} v=${h.version}`;
  });
}

export async function suiteSecurity(ctx) {
  const { adb, report: r, client, dataDir } = ctx;
  const port = agentPortFromUrl(ctx.url);
  r.begin("Suite 2: Auth, Host Allowlist & AT Denylist Security");
  await r.check("unauthenticated GET /api/status -> 401", async () => eq((await client.get("/api/status", { auth: "none" })).status, 401, "status"));
  await r.check("invalid bearer -> 401", async () => eq((await client.get("/api/status", { auth: "llk_hil_invalid" })).status, 401, "status"));
  await r.check("loopback lcd.token used remotely -> 401 (status + events)", async () => {
    const lcd = adb.su(`cat ${dataDir}/lcd.token`).trim();
    must(lcd.length >= 16, "lcd.token unreadable");
    eq((await client.get("/api/status", { auth: lcd })).status, 401, "status via lcd.token");
    eq((await client.get("/api/events", { auth: lcd, timeoutMs: 5000 })).status, 401, "events via lcd.token");
    ctx.secrets.push(lcd);
  });
  await r.check(`bad Host evil.example.com:${port} -> 421`, async () => eq((await client.get("/api/health", { host: `evil.example.com:${port}` })).status, 421, "status"));
  await r.check("Host 127.0.0.1 spoof over tailnet still requires auth", async () => eq((await client.get("/api/status", { host: `127.0.0.1:${port}`, auth: "none" })).status, 401, "status"));
  await r.check("Host = tailscale IP -> 200", async () => eq((await client.get("/api/health", { host: `${ctx.ip}:${port}` })).status, 200, "status"));
  await r.check("Host = MagicDNS name -> 200", async () => eq((await client.get("/api/health", { host: `${ctx.magicHost}:${port}` })).status, 200, "status"));
  for (const cmd of ["AT", "AT+CSQ", "AT+ECSQ"]) {
    await r.check(`POST /api/modem/at ${cmd} -> 200 ok`, async () => {
      const res = await client.post("/api/modem/at", { command: cmd }, { timeoutMs: 25000 });
      eq(res.status, 200, "status");
      must(res.json?.blocked_by_denylist === false, "unexpectedly denylisted");
      must(res.json?.ok === true, `ok=${res.json?.ok} cme=${res.json?.cme_error}`);
    });
  }
  await r.check('AT+EGMR=1,7,"0" (IMEI write) rejected by server denylist', async () => {
    const res = await client.post("/api/modem/at", { command: 'AT+EGMR=1,7,"0"' }, { timeoutMs: 15000 });
    must([400, 403].includes(res.status), `status=${res.status} (must be 400/403)`);
    return `status=${res.status}`;
  });
  await r.check("AT+CFUN=1,1 / AT+CPIN / AT+CGLA refused by client ban-list (never sent live)", () => {
    for (const c of ["AT+CFUN=1,1", 'AT+CPIN="0000"', 'AT+CGLA=1,10,"80E2910000"']) {
      let threw = false;
      try { assertNotBannedHttp("POST", "/api/modem/at", { command: c }); } catch (e) { threw = /BAN-LIST/.test(e.message); }
      must(threw, `${c} was not blocked client-side`);
    }
  });
  r.note("HEAD's server AT denylist (is_user_at_denylisted in modem/denylist.rs) blocks AT+CFUN=1,1, AT+CPIN=, and AT+CGLA=; the client-side guard stays active so older deployed firmware is never sent these commands.");
}

const CGNAT_OK = (ip) => TS_IP.test(String(ip));
const sane = {
  "/api/status": (j) => { must(j.rsrp >= -140 && j.rsrp <= -40, `rsrp ${j.rsrp}`); must(j.sinr >= -30 && j.sinr <= 50, `sinr ${j.sinr}`); must(CGNAT_OK(j.tailscale_ip), "tailscale_ip not 100.64/10"); must(j.tailscale_connected === true, "tailscale not connected"); },
  "/api/power/thermals": (j) => { must(j.zones.length > 0, "no zones"); for (const z of j.zones) must(z.temp_c > -100 && z.temp_c < 150, `zone ${z.key} temp ${z.temp_c} (sentinel leak?)`); must(j.highest_temp_c > -100 && j.highest_temp_c < 150, "highest_temp_c"); },
  "/api/power/charging": (j) => { must(j.voltage_mv >= 3000 && j.voltage_mv <= 4600, `voltage ${j.voltage_mv}`); must(j.temp_c > -10 && j.temp_c < 70, `temp ${j.temp_c}`); must(j.battery_pct >= 0 && j.battery_pct <= 100, "battery_pct"); },
  "/api/modem/bands": (j) => { must(j.lte_bands.length > 0 && j.lte_bands.some((b) => b.enabled), "no enabled LTE bands"); },
  "/api/modem/apns": (j) => { must(j.apns.length > 0, "empty APN list"); },
  "/api/services/tailscale": (j) => { must(CGNAT_OK(j.tailnet_ip), "tailnet_ip not 100.64/10"); must(j.running === true, "not running"); },
  "/api/power/leds": (j) => { must(Array.isArray(j.leds), `leds=${typeof j.leds}`); },
  "/api/telemetry/history": (j) => { must(Array.isArray(j.samples), "samples"); },
};
export const GET_ENDPOINTS = ["/api/health", "/api/status", "/api/telemetry/history", "/api/diagnostics/bundle", "/api/auth/tokens", "/api/modem/sim-slot", "/api/modem/bands",
  "/api/modem/cell-lock", "/api/modem/apns", "/api/esim/euicc", "/api/esim/notifications", "/api/sms", "/api/services/sms-forwarding", "/api/services/sms-forwarding/queue",
  "/api/clients", "/api/wifi/softap", "/api/services/tailscale", "/api/services/doh", "/api/traffic", "/api/services/scheduler", "/api/power/charging", "/api/power/leds",
  "/api/power/thermals", "/api/system/debloat", "/api/ota/status", "/api/lcd/settings", "/api/settings/observability"];

export async function suiteReadOnly(ctx) {
  const { report: r, client, spec } = ctx;
  r.begin("Suite 3: 27 Read-Only GETs + OTA Check + Redaction Audit");
  ctx.cache = {};
  for (const p of GET_ENDPOINTS) {
    await r.check(`GET ${p}`, async () => {
      const res = await client.get(p, { timeoutMs: 30000 });
      expectStatus(res);
      must(res.json && typeof res.json === "object", "non-JSON body");
      ctx.cache[p] = res.json;
      const bad = allNumbersFinite(res.json);
      must(bad.length === 0, `non-finite numbers at ${bad.slice(0, 3)}`);
      const errs = validateSchema(spec, responseSchema(spec, "GET", p), res.json);
      must(errs.length === 0, `schema: ${errs.slice(0, 3).join("; ")}`);
      sane[p]?.(res.json);
      return `${res.ms}ms`;
    });
  }
  await r.check("POST /api/ota/check -> 200 + OtaCheckResponse schema", async () => {
    const res = await client.post("/api/ota/check", {}, { timeoutMs: 30000 });
    expectStatus(res);
    const errs = validateSchema(spec, responseSchema(spec, "POST", "/api/ota/check"), res.json);
    must(errs.length === 0, `schema: ${errs.slice(0, 3).join("; ")}`);
    return `update_available=${res.json.update_available}`;
  });
  const softap = ctx.cache["/api/wifi/softap"];
  if (softap?.passphrase) r.note("SECURITY: GET /api/wifi/softap returns the cleartext `passphrase` field alongside passphrase_masked (authenticated bearer only).");
  await r.check("diagnostics/bundle redacted===true and zero leaked secrets", async () => {
    const res = await client.get("/api/diagnostics/bundle", { timeoutMs: 30000 });
    eq(res.json?.redacted, true, "redacted");
    const euicc = ctx.cache["/api/esim/euicc"] ?? {};
    const needles = [ctx.token, ...ctx.secrets, euicc.eid, euicc.active_iccid, ...(euicc.profiles ?? []).map((p) => p.iccid), softap?.passphrase].filter((s) => typeof s === "string" && s.length >= 8);
    const hits = needles.filter((n) => res.text.includes(n)).length;
    must(hits === 0, `${hits} known secret value(s) present in bundle`);
    const pat = [[/(?<!\d)\d{15}(?!\d)/, "15-digit (IMEI/IMSI-like)"], [/(?<![0-9a-f:])(?:[0-9a-f]{2}:){5}[0-9a-f]{2}(?![0-9a-f:])/i, "MAC"], [/llk_[a-z]*_?[0-9a-f]{16,}/i, "token"], [/Bearer\s+[A-Za-z0-9._-]{12,}/, "bearer"]];
    for (const [re, label] of pat) must(!re.test(res.text), `bundle matches ${label} pattern`);
    return `checked ${needles.length} known values + ${pat.length} patterns`;
  });
  await r.check("auth/tokens list never exposes raw token or hash", () => {
    const body = JSON.stringify(ctx.cache["/api/auth/tokens"]);
    must(!body.includes(ctx.token), "raw token in list");
    must(!/[0-9a-f]{64}/.test(body), "64-hex hash in list");
    must(body.includes("hil-ephemeral"), "ephemeral HIL token not listed");
  });
}

export async function suiteSse(ctx) {
  const { report: r, client, spec } = ctx;
  r.begin("Suite 4: Live SSE /api/events & Leak Check");
  const h0 = (await client.get("/api/health")).json;
  const { status, frames } = await client.sse(6500);
  await r.check("SSE 200 over Tailscale with data/ping frames < 5s", () => {
    eq(status, 200, "status");
    const first = frames.find((f) => f.comment?.includes("ping") || f.event === "Telemetry");
    must(first && first.at < 5000, `first Telemetry/ping at ${first?.at ?? "never"} ms`);
    return `${frames.length} frames, first useful at ${first.at}ms, events=${[...new Set(frames.map((f) => f.event).filter(Boolean))]}`;
  });
  await r.check("SSE Telemetry frame present and SseEvent JSON shape valid", () => {
    const tel = frames.filter((f) => f.event === "Telemetry");
    must(tel.length > 0, "no Telemetry frame in 6.5s");
    for (const f of frames.filter((x) => x.data)) {
      const errs = validateSchema(spec, { $ref: "#/components/schemas/SseEvent" }, f.data);
      must(errs.length === 0, `frame ${f.event}: ${errs.slice(0, 2).join("; ")}`);
    }
    const t = tel[0].data;
    must(Number.isFinite(t.rsrp ?? t.data?.rsrp ?? 0), "telemetry rsrp not finite");
    return `${tel.length} Telemetry frames`;
  });
  await new Promise((res) => setTimeout(res, 1000));
  await r.check("after disconnect: fd_count <= baseline+2 and rss <= 24 MiB", async () => {
    const h = (await client.get("/api/health")).json;
    must(h.fd_count <= h0.fd_count + 2, `fd_count ${h.fd_count} > ${h0.fd_count}+2`);
    must(h.rss_bytes <= AGENT_RSS_CEILING_BYTES, `rss ${h.rss_bytes}`);
    return `fd ${h0.fd_count}->${h.fd_count}, rss ${h.rss_bytes}`;
  });
}

export async function suiteDrift(ctx) {
  const { adb, report: r, dataDir, before } = ctx;
  r.begin("Suite 7: Post-Run Zero-Drift Baseline Assertion");
  const after = captureDeviceBaseline(adb, dataDir);
  ctx.after = after;
  await r.check("linklan-agent PID unchanged (no restart)", () => eq(after.agent_pid, before.agent_pid, "agent_pid"));
  await r.check("tokens.json restored (state_files identical)", () => eq(after.state_files, before.state_files, "state_files"));
  await r.check("zero unexpected drift (rules, props, sysfs, packages, config, slot, PIDs)", () => {
    const drift = diffBaselines(before, after);
    ctx.drift = drift;
    must(drift.length === 0, `drift in: ${drift.map((d) => (d.added ? `${d.key}(+${d.added.join("|")} -${d.removed.join("|")})` : `${d.key}(${String(d.before).slice(0, 30)} -> ${String(d.after).slice(0, 30)})`)).join(", ")}`);
  });
}
