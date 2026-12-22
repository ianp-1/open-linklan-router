// Suite 5: reversible hardware mutation round-trips. Every step restores via the API first, then verifies sysfs/kernel/API state.
import { must, eq, expectStatus } from "./hil-checks-api.mjs";
import { suWriteAtomic } from "./hil-adb.mjs";

const CHG = "/sys/devices/platform/charger";
const SOFTAP_XML = "/data/misc/apexdata/com.android.wifi/WifiConfigStoreSoftAp.xml";
const TAILSCALE_SKIP_REASON = "skipped in tailscale mode (would drop remote link)";
const rd = (adb, p) => adb.su(`cat ${p}`).trim();
const exists = (adb, p) => adb.su(`[ -e ${p} ] && echo y || echo n`).trim() === "y";
const body = (res, code = 200) => { expectStatus(res, code); return res.json; };
const same = (a, b, label) => must(JSON.stringify(a) === JSON.stringify(b), `${label}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
const pick = (o, keys) => Object.fromEntries(keys.map((k) => [k, o[k]]));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const restoreFail = (msg) => new Error(`RESTORE: ${msg}`);

/** Run `test` then ALWAYS `restore`+`verify`; restore verification failures are fatal ("RESTORE:" prefix). */
async function roundTrip({ test, restore, verify }) {
  let err = null;
  try { await test(); } catch (e) { err = e; }
  try { await restore(); } catch (e) { err ??= e; }
  try { await verify(); } catch (e) { throw /^(RESTORE|BUG):/.test(e.message) ? e : restoreFail(e.message); }
  if (err) throw err;
}

async function stepCharging({ adb, client }) {
  const orig = body(await client.get("/api/power/charging"));
  const base = { enable_sc: rd(adb, `${CHG}/enable_sc`), sc_tuisoc: rd(adb, `${CHG}/sc_tuisoc`), sc_ibat_limit: rd(adb, `${CHG}/sc_ibat_limit`) };
  const newT = orig.sc_tuisoc >= 100 ? orig.sc_tuisoc - 5 : orig.sc_tuisoc + 5;
  await roundTrip({
    async test() {
      const target = !orig.enable_sc;
      const res = body(await client.put("/api/power/charging", { enable_sc: target, sc_tuisoc: newT }));
      eq(res.enable_sc, target, "api enable_sc");
      eq(rd(adb, `${CHG}/enable_sc`), target ? "1" : "0", "sysfs enable_sc");
      eq(rd(adb, `${CHG}/sc_tuisoc`), String(newT), "sysfs sc_tuisoc");
      eq((await client.put("/api/power/charging", { sc_tuisoc: 73 })).status, 400, "invalid sc_tuisoc=73");
      eq(rd(adb, `${CHG}/sc_tuisoc`), String(newT), "sc_tuisoc after rejected write");
    },
    restore: async () => { await client.put("/api/power/charging", { enable_sc: orig.enable_sc, sc_tuisoc: orig.sc_tuisoc }); },
    async verify() {
      const now = { enable_sc: rd(adb, `${CHG}/enable_sc`), sc_tuisoc: rd(adb, `${CHG}/sc_tuisoc`), sc_ibat_limit: rd(adb, `${CHG}/sc_ibat_limit`) };
      if (JSON.stringify(now) !== JSON.stringify(base)) {
        adb.su(`echo ${base.enable_sc} > ${CHG}/enable_sc; echo ${base.sc_tuisoc} > ${CHG}/sc_tuisoc`);
        throw restoreFail(`charger sysfs ${JSON.stringify(now)} != baseline ${JSON.stringify(base)}`);
      }
    },
  });
  return `enable_sc=${base.enable_sc} sc_tuisoc=${base.sc_tuisoc} restored`;
}

async function stepLcd({ adb, client, dataDir }) {
  const file = `${dataDir}/state/lcd_settings.json`;
  const hadFile = exists(adb, file);
  const orig = body(await client.get("/api/lcd/settings"));
  const pid0 = adb.shell("pidof com.openlinklan.lcd", { soft: true }).trim();
  const target = orig.screen_timeout_s === 60 ? 45 : 60;
  await roundTrip({
    async test() {
      body(await client.put("/api/lcd/settings", { screen_timeout_s: target }));
      eq(body(await client.get("/api/lcd/settings")).screen_timeout_s, target, "GET screen_timeout_s");
      eq(adb.shell("pidof com.openlinklan.lcd", { soft: true }).trim(), pid0, "com.openlinklan.lcd pid after PUT");
      const bad = await client.put("/api/lcd/settings", { screen_timeout_s: 5 });
      must([400, 422].includes(bad.status), `screen_timeout_s=5 -> ${bad.status} (expected 400)`);
    },
    restore: async () => { await client.put("/api/lcd/settings", orig); },
    async verify() {
      same(body(await client.get("/api/lcd/settings")), orig, "lcd settings");
      eq(adb.shell("pidof com.openlinklan.lcd", { soft: true }).trim(), pid0, "lcd pid after restore");
      if (!hadFile) adb.su(`rm -f ${file}`);
    },
  });
  return "lcd settings + pid unchanged";
}

async function stepScheduler({ client }) {
  const orig = body(await client.get("/api/services/scheduler"));
  const keys = ["nightly_reboot_enabled", "nightly_reboot_time", "timezone"];
  await roundTrip({
    async test() {
      const t = orig.nightly_reboot_time === "04:00" ? "05:30" : "04:00";
      body(await client.put("/api/services/scheduler", { nightly_reboot_enabled: false, nightly_reboot_time: t, timezone: orig.timezone }));
      const now = body(await client.get("/api/services/scheduler"));
      same(pick(now, keys), { nightly_reboot_enabled: false, nightly_reboot_time: t, timezone: orig.timezone }, "scheduler after PUT");
    },
    restore: async () => { await client.put("/api/services/scheduler", pick(orig, keys)); },
    async verify() { same(body(await client.get("/api/services/scheduler")), orig, "scheduler"); },
  });
  return "scheduler restored (reboot never armed)";
}

async function stepSmsForwarding({ adb, client, dataDir }) {
  const hadFile = exists(adb, `${dataDir}/state/sms_forwarding.json`);
  const orig = body(await client.get("/api/services/sms-forwarding"));
  const view = (c) => ({ enabled: c.enabled, extract_otp: c.extract_otp, sinks: c.sinks });
  await roundTrip({
    async test() {
      body(await client.put("/api/services/sms-forwarding", { enabled: orig.enabled, extract_otp: !orig.extract_otp }));
      const now = body(await client.get("/api/services/sms-forwarding"));
      eq(now.extract_otp, !orig.extract_otp, "extract_otp");
      same(now.sinks, orig.sinks, "sinks untouched by partial PUT");
    },
    restore: async () => { await client.put("/api/services/sms-forwarding", { enabled: orig.enabled, extract_otp: orig.extract_otp }); },
    async verify() {
      same(view(body(await client.get("/api/services/sms-forwarding"))), view(orig), "sms-forwarding");
      if (!hadFile) adb.su(`rm -f ${dataDir}/state/sms_forwarding.json`);
    },
  });
  return "sms-forwarding restored (no sink touched, no test send)";
}

function parsePort(listenAddr) {
  const m = String(listenAddr ?? "").match(/:(\d+)$/);
  const p = m ? Number(m[1]) : 0;
  must(Number.isInteger(p) && p >= 1 && p <= 65535, `invalid DoH listen_addr: ${listenAddr}`);
  return p;
}

function dnsQuery(adb, port) {
  const hex = adb.su(`printf '\\276\\357\\001\\000\\000\\001\\000\\000\\000\\000\\000\\000\\007example\\003com\\000\\000\\001\\000\\001' | nc -u -w 3 -q 1 127.0.0.1 ${port} | xxd -p | tr -d '\\n'`).trim();
  must(hex.length >= 24, `empty DNS reply (${hex.length} hex chars)`);
  const b = Buffer.from(hex, "hex");
  must(b.readUInt16BE(0) === 0xbeef && (b[2] & 0x80) !== 0 && (b[3] & 0x0f) === 0 && b.readUInt16BE(6) >= 1, "invalid DNS response header");
  return b.readUInt16BE(6);
}

async function stepDoh({ adb, client, dataDir }) {
  const portFile = `${dataDir}/state/doh_port`;
  const hadPort = exists(adb, portFile);
  const snap = () => ({ nat: adb.su("iptables -t nat -S"), ip6: adb.su("ip6tables -S"), ip4: adb.su("iptables -S") });
  const s0 = snap();
  const orig = body(await client.get("/api/services/doh"));
  let activePort = parsePort(orig.listen_addr);
  const req = (enabled) => ({ enabled, provider: orig.provider, custom_url: orig.custom_url, nextdns_profile_id: orig.nextdns_profile_id });
  const verifyState = async (enabled, port) => {
    const natRe = new RegExp(`-A PREROUTING .*REDIRECT --to-ports ${port}\\b`);
    for (let i = 0; i < 10; i++) {
      const s = snap();
      const nat = natRe.test(s.nat);
      const ip6 = /-A FORWARD .*--dport 53\b.*-j DROP/.test(s.ip6);
      if (enabled ? nat && ip6 : JSON.stringify(s) === JSON.stringify(s0)) return;
      await sleep(1000);
    }
    must(false, `iptables state not as expected for enabled=${enabled} port=${port}`);
  };
  await roundTrip({
    async test() {
      const target = !orig.enabled;
      const updated = body(await client.put("/api/services/doh", req(target)));
      eq(updated.enabled, target, "api enabled");
      activePort = parsePort(updated.listen_addr);
      await verifyState(target, activePort);
      if (target) {
        const before = body(await client.get("/api/services/doh"));
        let answers = 0;
        for (let i = 0; i < 6 && !answers; i++) { try { answers = dnsQuery(adb, activePort); } catch { await sleep(1500); } }
        must(answers > 0, `no valid DNS answer from DoH listener on port ${activePort}`);
        dnsQuery(adb, activePort); // second identical query must be a cache hit
        const after = body(await client.get("/api/services/doh"));
        must(after.queries_total >= before.queries_total + 2, `queries_total ${before.queries_total} -> ${after.queries_total}`);
        must(after.cache_hits >= before.cache_hits + 1, `cache_hits ${before.cache_hits} -> ${after.cache_hits} (no cache hit on 2nd query)`);
      }
    },
    restore: async () => { await client.put("/api/services/doh", req(orig.enabled)); },
    async verify() {
      await verifyState(orig.enabled, parsePort(orig.listen_addr)).catch((e) => { throw restoreFail(e.message); });
      const now = body(await client.get("/api/services/doh"));
      same(pick(now, ["enabled", "provider", "custom_url", "nextdns_profile_id"]), pick(orig, ["enabled", "provider", "custom_url", "nextdns_profile_id"]), "doh config");
      if (!hadPort) adb.su(`rm -f ${portFile}`);
    },
  });
  return `DoH ${orig.enabled ? "on->off->on" : "off->on->off"} (port ${activePort}), DNS answer + cache hit, iptables/ip6tables identical to baseline`;
}

async function stepTokens({ client, token }) {
  const created = body(await client.post("/api/auth/tokens", { label: "hil-ephemeral-check", expires_in_days: 1 }), 201);
  must(typeof created.token === "string" && created.token.length >= 16, "created token missing");
  eq((await client.get("/api/health", { auth: created.token })).status, 200, "new token authenticates /api/health");
  const list = body(await client.get("/api/auth/tokens"));
  must(list.tokens.some((t) => t.label === "hil-ephemeral-check"), "created token not listed");
  must(!JSON.stringify(list).includes(created.token), "raw token exposed in list");
  eq((await client.get("/api/health", { auth: token })).status, 200, "HIL bearer still valid");
  return "minted 1-day token authenticates + listed; tokens.json restored at run end";
}

async function stepObservability({ client }) {
  const orig = body(await client.get("/api/settings/observability"));
  const stable = (o) => pick(o, ["enabled", "endpoint", "service_name", "traces_enabled", "logs_enabled", "metrics_enabled", "log_level", "metrics_interval_s"]);
  const put = { enabled: true, endpoint: "not a url", traces_enabled: orig.traces_enabled, logs_enabled: orig.logs_enabled, metrics_enabled: orig.metrics_enabled, log_level: orig.log_level, metrics_interval_s: orig.metrics_interval_s };
  await roundTrip({
    async test() {
      const bad = await client.put("/api/settings/observability", put);
      must([400, 422].includes(bad.status), `invalid endpoint -> ${bad.status} (expected 400)`);
      same(stable(body(await client.get("/api/settings/observability"))), stable(orig), "observability unchanged after rejected PUT");
    },
    restore: async () => {
      if (JSON.stringify(stable(body(await client.get("/api/settings/observability")))) !== JSON.stringify(stable(orig))) {
        await client.put("/api/settings/observability", { ...stable(orig), service_name: orig.service_name });
      }
    },
    async verify() { same(stable(body(await client.get("/api/settings/observability"))), stable(orig), "observability"); },
  });
  return "invalid endpoint rejected; no export enabled";
}

function parseSoftApXml(xml) {
  const pickNum = (tag, name) => {
    const m = xml.match(new RegExp(`<${tag} name="${name}" value="(-?\\d+)"`));
    return m ? Number(m[1]) : null;
  };
  const pickBool = (name) => {
    const m = xml.match(new RegExp(`<boolean name="${name}" value="(true|false)"`));
    return m ? m[1] === "true" : null;
  };
  return {
    SecurityType: pickNum("int", "SecurityType"),
    Channel: pickNum("int", "Channel"),
    HiddenSSID: pickBool("HiddenSSID"),
    AutoShutdownEnabled: pickBool("AutoShutdownEnabled"),
    ShutdownTimeoutMillis: pickNum("long", "ShutdownTimeoutMillis") ?? pickNum("int", "ShutdownTimeoutMillis"),
  };
}

function readHostapdStatus(adb) {
  const out = adb.su("hostapd_cli -p /data/vendor/wifi/hostapd/ctrl status 2>/dev/null || hostapd_cli status", { soft: true }).trim();
  must(out.includes("state="), `hostapd_cli status missing state=: ${out.slice(0, 120)}`);
  return out;
}

function readDefaultDataSubId(adb) {
  const out = adb.shell("dumpsys isub", { soft: true });
  const m = out.match(/\bdefaultDataSubId\s*=\s*(-?\d+)/i)
    ?? out.match(/\bmDefaultDataSubId\s*=\s*(-?\d+)/i);
  return m ? Number(m[1]) : null;
}

async function waitSoftApXml(adb, expected, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  let last = null;
  while (Date.now() < deadline) {
    last = parseSoftApXml(adb.su(`cat ${SOFTAP_XML}`));
    if (
      last.AutoShutdownEnabled === expected.AutoShutdownEnabled &&
      last.ShutdownTimeoutMillis === expected.ShutdownTimeoutMillis &&
      last.SecurityType === expected.SecurityType &&
      last.Channel === expected.Channel
    ) {
      return last;
    }
    await sleep(500);
  }
  throw new Error(`SoftAP XML mismatch: got ${JSON.stringify(last)}, expected ${JSON.stringify(expected)}`);
}

async function stepSoftApUsb({ adb, client }) {
  const orig = body(await client.get("/api/wifi/softap"));
  const xml0 = parseSoftApXml(adb.su(`cat ${SOFTAP_XML}`));
  must(xml0.SecurityType !== null && xml0.Channel !== null, `SoftAP XML missing SecurityType/Channel: ${JSON.stringify(xml0)}`);
  const targetMins = orig.auto_shutdown_minutes === 0 ? 10 : 0;
  const expectedTarget = {
    AutoShutdownEnabled: targetMins > 0,
    ShutdownTimeoutMillis: targetMins * 60000,
    SecurityType: xml0.SecurityType,
    Channel: xml0.Channel,
  };
  const expectedOrig = {
    AutoShutdownEnabled: xml0.AutoShutdownEnabled,
    ShutdownTimeoutMillis: xml0.ShutdownTimeoutMillis,
    SecurityType: xml0.SecurityType,
    Channel: xml0.Channel,
  };
  let hostapdLine = "";
  await roundTrip({
    async test() {
      const updated = body(await client.put("/api/wifi/softap", { auto_shutdown_minutes: targetMins }));
      eq(updated.auto_shutdown_minutes, targetMins, "api auto_shutdown_minutes");
      await waitSoftApXml(adb, expectedTarget);
      const st = readHostapdStatus(adb);
      hostapdLine = st.split("\n").find((l) => l.startsWith("state=")) ?? "";
    },
    restore: async () => {
      await client.put("/api/wifi/softap", { auto_shutdown_minutes: orig.auto_shutdown_minutes });
    },
    async verify() {
      await waitSoftApXml(adb, expectedOrig);
      eq(body(await client.get("/api/wifi/softap")).auto_shutdown_minutes, orig.auto_shutdown_minutes, "restored auto_shutdown_minutes");
    },
  });
  return `auto_shutdown_minutes ${orig.auto_shutdown_minutes}->${targetMins}->${orig.auto_shutdown_minutes}, XML + hostapd_cli (${hostapdLine}) verified`;
}

async function stepSimSlotUsb({ adb, client }, orig, sub0, prop0) {
  const target = orig.slot === 0 ? 1 : 0;
  await roundTrip({
    async test() {
      const updated = body(await client.put("/api/modem/sim-slot", { slot: target }));
      eq(updated.slot, target, "api sim slot");
      const deadline = Date.now() + 10000;
      let propNow = "", subNow = null;
      while (Date.now() < deadline) {
        propNow = adb.shell("getprop persist.vendor.service.atci.sim").trim();
        subNow = readDefaultDataSubId(adb);
        const subOk = sub0 === null || subNow !== sub0 || (updated.telephony_sub_id >= 0 && subNow === updated.telephony_sub_id);
        if (propNow === String(target) && subOk) return;
        await sleep(500);
      }
      must(false, `sim-slot flip did not settle: atci.sim=${propNow} (expected ${target}), defaultDataSubId=${subNow} (was ${sub0})`);
    },
    restore: async () => {
      await client.put("/api/modem/sim-slot", { slot: orig.slot });
    },
    async verify() {
      const deadline = Date.now() + 10000;
      let propNow = "", subNow = null;
      while (Date.now() < deadline) {
        propNow = adb.shell("getprop persist.vendor.service.atci.sim").trim();
        subNow = readDefaultDataSubId(adb);
        if (propNow === prop0 && (sub0 === null || subNow === sub0)) return;
        await sleep(500);
      }
      throw restoreFail(`sim-slot restore mismatch: atci.sim=${propNow} (expected ${prop0}), defaultDataSubId=${subNow} (expected ${sub0})`);
    },
  });
  return `slot ${orig.slot}->${target}->${orig.slot}, atci.sim=${prop0} and defaultDataSubId=${sub0} restored`;
}

export async function suiteMutations(ctx) {
  const { report: r, adb, dataDir, before } = ctx;
  r.begin("Suite 5: Reversible Hardware Mutation Round-Trips");
  if (ctx.readOnly) { r.skip("all round-trips", "--read-only"); return; }
  const cfgPath = `${dataDir}/config.toml`;
  const cfg0 = adb.su(`cat ${cfgPath}`);
  const steps = [["PUT /api/power/charging round-trip + invalid 73 -> 400", stepCharging],
    ["PUT /api/lcd/settings round-trip + invalid 5 -> 400", stepLcd], ["PUT /api/services/scheduler (reboot disarmed) round-trip", stepScheduler],
    ["PUT /api/services/sms-forwarding partial round-trip", stepSmsForwarding], ["PUT /api/services/doh round-trip + real DNS + cache hit", stepDoh],
    ["POST+GET /api/auth/tokens mint/list/authenticate", stepTokens], ["PUT /api/settings/observability invalid endpoint -> 400", stepObservability]];
  for (const [name, fn] of steps) {
    const ok = await r.check(name, () => fn(ctx));
    const last = r.cur.checks[r.cur.checks.length - 1];
    if (!ok && last.detail.startsWith("RESTORE:")) {
      ctx.fatal = last.detail;
      r.note(`FATAL: ${last.detail}; aborting remaining mutations`);
      break;
    }
  }
  const softApName = "PUT /api/wifi/softap round-trip + XML/hostapd_cli verify (usb-full only)";
  const simSlotName = "PUT /api/modem/sim-slot round-trip + atci.sim/isub verify (usb-full only)";
  if (ctx.mode !== "usb-full") {
    r.skip(softApName, TAILSCALE_SKIP_REASON);
    r.skip(simSlotName, TAILSCALE_SKIP_REASON);
  } else {
    if (!ctx.fatal) {
      const ok = await r.check(softApName, () => stepSoftApUsb(ctx));
      const last = r.cur.checks[r.cur.checks.length - 1];
      if (!ok && last.detail.startsWith("RESTORE:")) {
        ctx.fatal = last.detail;
        r.note(`FATAL: ${last.detail}; aborting remaining mutations`);
      }
    }
    if (!ctx.fatal) {
      let pre = null;
      try {
        const orig = body(await ctx.client.get("/api/modem/sim-slot"));
        const sub0 = readDefaultDataSubId(adb);
        const prop0 = adb.shell("getprop persist.vendor.service.atci.sim").trim();
        pre = { orig, sub0, prop0 };
      } catch (e) {
        await r.check(simSlotName, () => { throw e; });
      }
      if (pre && !(pre.orig.physical_sim_present && pre.orig.euicc_present)) {
        r.skip(simSlotName, `single-SIM device (physical_sim_present=${pre.orig.physical_sim_present}, euicc_present=${pre.orig.euicc_present}, defaultDataSubId=${pre.sub0})`);
      } else if (pre) {
        const ok = await r.check(simSlotName, () => stepSimSlotUsb(ctx, pre.orig, pre.sub0, pre.prop0));
        const last = r.cur.checks[r.cur.checks.length - 1];
        if (!ok && last.detail.startsWith("RESTORE:")) {
          ctx.fatal = last.detail;
          r.note(`FATAL: ${last.detail}; aborting remaining mutations`);
        }
      }
    }
  }
  await r.check("transient state files removed (lcd_settings/doh_port/sms_forwarding)", () => {
    const gone = [];
    for (const f of ["lcd_settings.json", "doh_port", "sms_forwarding.json"]) {
      if (!before.state_files.split("\n").includes(f) && exists(adb, `${dataDir}/state/${f}`)) { adb.su(`rm -f ${dataDir}/state/${f}`); gone.push(f); }
    }
    return gone.length ? { warn: `removed leaked transient state: ${gone.join(",")}` } : "none leaked";
  });
  await r.check("config.toml byte-identical after API restores (else restored)", () => {
    const sha = adb.su(`sha256sum ${cfgPath} | cut -d' ' -f1`).trim();
    if (sha === before.config_sha) return;
    const keys = (t) => new Set(t.split("\n").map((l) => l.split("=")[0].trim()).filter((k) => k && !k.startsWith("#")));
    const cfg1 = adb.su(`cat ${cfgPath}`);
    const added = [...keys(cfg1)].filter((k) => !keys(cfg0).has(k));
    suWriteAtomic(adb, cfgPath, cfg0, { owner: "root:system" });
    return { warn: `config.toml drifted after API round-trips (new keys: ${added.join(",") || "formatting only"}); original bytes restored` };
  });
}
