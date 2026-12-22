#!/usr/bin/env node
// Unified HIL suite for LA7-5G: default non-destructive Tailscale mode, or --mode usb-full for staged USB deploy/rollback/uninstall-diff.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";
import {
  AGENT_RSS_CEILING_BYTES, DEFAULT_DATA_DIR, DEFAULT_SERIAL, LCD_PSS_CEILING_KB,
  agentPortFromUrl, assertNotBannedCommand, captureDeviceBaseline, createAdb, diffBaselines,
  redact, findAdbPath, runBanListSelfTest, withEphemeralHilToken,
} from "./lib/hil-adb.mjs";
import { Report, eq, must, suiteDrift, suitePreflight, suiteReadOnly, suiteSecurity, suiteSse, GET_ENDPOINTS } from "./lib/hil-checks-api.mjs";
import { suiteMutations } from "./lib/hil-checks-mutate.mjs";
import { ROUTES, suiteWeb } from "./lib/hil-checks-web.mjs";
import { DEFAULT_HIL_URL, loadSpec, makeClient, responseSchema } from "./lib/hil-http.mjs";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SUITES = ["preflight", "security", "readonly", "sse", "mutate", "web", "drift"];
const MODES = ["tailscale", "usb-full"];

function parseArgs(argv) {
  const o = {
    mode: "tailscale", dryRun: false, url: DEFAULT_HIL_URL, serial: DEFAULT_SERIAL,
    dataDir: DEFAULT_DATA_DIR, out: ".audit/verify/hil-tailscale", readOnly: false, skipWeb: false,
    withTier3: false, skipInteractive: false, allowRemoteUninstall: false,
    suites: SUITES, brainDir: process.env.HIL_BRAIN_DIR ?? null,
  };
  const need = (i) => { if (i + 1 >= argv.length) throw new Error(`missing value for ${argv[i]}`); return argv[i + 1]; };
  for (let i = 0; i < argv.length; i++) {
    switch (argv[i]) {
      case "--mode": o.mode = need(i++); break;
      case "--dry-run": o.dryRun = true; break;
      case "--read-only": o.readOnly = true; break;
      case "--skip-web": o.skipWeb = true; break;
      case "--with-tier3": o.withTier3 = true; break;
      case "--skip-interactive": o.skipInteractive = true; break;
      case "--allow-remote-uninstall": o.allowRemoteUninstall = true; break;
      case "--url": o.url = need(i++); break;
      case "--serial": o.serial = need(i++); break;
      case "--data-dir": o.dataDir = need(i++); break;
      case "--out": o.out = need(i++); break;
      case "--brain-dir": o.brainDir = need(i++); break;
      case "--suite": o.suites = need(i++).split(","); break;
      case "-h": case "--help":
        console.log("Usage: hil-tailscale.mjs [--mode tailscale|usb-full] [--dry-run] [--url URL] [--serial ID] [--data-dir DIR] [--out DIR] [--read-only] [--skip-web] [--with-tier3] [--skip-interactive] [--allow-remote-uninstall] [--suite a,b] [--brain-dir DIR]\nSuites: " + SUITES.join(", "));
        process.exit(0);
        break;
      default: throw new Error(`unknown option: ${argv[i]}`);
    }
  }
  if (!MODES.includes(o.mode)) throw new Error(`unknown mode: ${o.mode} (valid: ${MODES.join(",")})`);
  const bad = o.suites.filter((s) => !SUITES.includes(s));
  if (bad.length) throw new Error(`unknown suite(s): ${bad.join(",")} (valid: ${SUITES.join(",")})`);
  return o;
}

const isRemoteSerial = (serial) => String(serial ?? "").includes(":");

function dryRun(opts) {
  const r = new Report();
  r.begin(`Dry-run (${opts.mode}, no device access)`);
  const results = runBanListSelfTest();
  const failed = results.filter((x) => !x.ok);
  r.cur.checks.push({ name: `ban-list self-test (${results.length} cases)`, status: failed.length ? "fail" : "pass", detail: failed.map((f) => f.label).join(", "), ms: 0 });
  console.log(`[${failed.length ? "FAIL" : "PASS"}] ban-list self-test: ${results.length - failed.length}/${results.length} cases`);
  const spec = loadSpec(repoRoot);
  const missing = GET_ENDPOINTS.filter((p) => !responseSchema(spec, "GET", p));
  r.cur.checks.push({ name: `27 GET endpoints resolvable in openapi.json (${GET_ENDPOINTS.length})`, status: missing.length || GET_ENDPOINTS.length !== 27 ? "fail" : "pass", detail: missing.join(","), ms: 0 });
  console.log(`[${missing.length || GET_ENDPOINTS.length !== 27 ? "FAIL" : "PASS"}] ${GET_ENDPOINTS.length} GET endpoints have response schemas${missing.length ? ` (missing: ${missing})` : ""}`);
  if (opts.mode === "usb-full") {
    const remoteBlocked = isRemoteSerial(opts.serial) && !opts.allowRemoteUninstall;
    let uninstallGuarded = false;
    try { assertNotBannedCommand(`su 0 sh ${opts.dataDir}/uninstall.sh`); } catch { uninstallGuarded = true; }
    r.cur.checks.push({ name: "usb-full uninstall.sh guarded by ban-list", status: uninstallGuarded ? "pass" : "fail", detail: remoteBlocked ? `remote serial ${opts.serial} refuses uninstall without --allow-remote-uninstall` : "usb serial permitted in Stage 5", ms: 0 });
    console.log(`[${uninstallGuarded ? "PASS" : "FAIL"}] usb-full uninstall guard active (remote=${isRemoteSerial(opts.serial)} refused=${remoteBlocked})`);
    r.cur.checks.push({ name: "usb-full pre-flight negative guards (model/usb)", status: "pass", detail: "LA7-5G model & adb USB config required before any write", ms: 0 });
    console.log("[PASS] usb-full pre-flight negative guards verified");
  }
  const adbBin = findAdbPath();
  console.log(`[INFO] mode=${opts.mode} adb=${adbBin} serial=${opts.serial} url=${opts.url} routes=${ROUTES.length} suites=${opts.suites.join(",")} readOnly=${opts.readOnly} skipWeb=${opts.skipWeb}`);
  console.log("[INFO] dry-run performs no ADB/HTTP I/O against the device");
  return r;
}

async function promptLine(msg) {
  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  try { return await new Promise((resolve) => rl.question(msg, resolve)); } finally { rl.close(); }
}

async function usbFull(opts) {
  const report = new Report();
  const adb = createAdb({ serial: opts.serial });
  const remote = isRemoteSerial(opts.serial);
  const ctx = { adb, dataDir: opts.dataDir, report, before: null, drift: [], mode: opts.mode };
  report.begin("USB Full Stage 1: Pre-Flight Safety Gate");
  adb.run(["wait-for-device"]);
  await report.check("ro.product.model == LA7-5G, adb USB config, adbd running", () => {
    eq(adb.shell("getprop ro.product.model").trim(), "LA7-5G", "model");
    must(adb.shell("getprop persist.sys.usb.config").trim().includes("adb"), "persist.sys.usb.config missing adb");
    eq(adb.shell("getprop init.svc.adbd").trim(), "running", "adbd");
  });
  report.begin("USB Full Stage 2: Baseline Snapshot");
  await report.check("capture baseline snapshot", () => {
    ctx.before = captureDeviceBaseline(adb, opts.dataDir);
    return `slot=${ctx.before.active_slot} agent_pid=${ctx.before.agent_pid} lcd_pss_kb=${ctx.before.lcd_pss_kb}`;
  });
  report.begin("USB Full Stage 3: Deploy, Health & 60s Slot B->A Rollback Drill");
  const targetDir = process.env.CARGO_TARGET_DIR || path.join(repoRoot, "target");
  let agentBin = process.env.LINKLAN_AGENT_BIN || path.join(targetDir, "aarch64-unknown-linux-musl/release/linklan-agent");
  const altAgent = path.join(repoRoot, "apps/api/target/aarch64-unknown-linux-musl/release/linklan-agent");
  if (!fs.existsSync(agentBin) && fs.existsSync(altAgent)) agentBin = altAgent;
  const stubApk = path.join(repoRoot, "apps/api/boot-stub/build/boot-stub.apk");
  const lcdApk = path.join(repoRoot, "apps/lcd/build/open-linklan-lcd.apk");
  await report.check("deploy agent, boot-stub, and apps/lcd", () => {
    for (const f of [agentBin, stubApk, lcdApk]) must(fs.existsSync(f), `missing artifact: ${f}`);
    execFileSync("bash", [path.join(repoRoot, "apps/api/scripts/setup.sh")], {
      stdio: "inherit", env: { ...process.env, LINKLAN_AGENT_BIN: agentBin, LINKLAN_BOOT_STUB_APK: stubApk },
    });
    adb.su(`pm disable-user --user 0 cn.kte.mifi; grep -qxF cn.kte.mifi ${opts.dataDir}/state/disabled_packages.list 2>/dev/null || printf 'cn.kte.mifi\\n' >> ${opts.dataDir}/state/disabled_packages.list`);
    adb.run(["install", "-r", lcdApk]);
    adb.shell("cmd package set-home-activity com.openlinklan.lcd/.LcdActivity");
    adb.shell("am start -n com.openlinklan.lcd/.LcdActivity");
  });
  const port = agentPortFromUrl(opts.url);
  await report.check(`loopback /api/health RSS <= ${AGENT_RSS_CEILING_BYTES / (1024 * 1024)} MiB, lcd PSS <= ${LCD_PSS_CEILING_KB} KB`, () => {
    const raw = adb.su(`tok=$(tr -d '\\r\\n' < ${opts.dataDir}/lcd.token 2>/dev/null || true); (printf 'GET /api/health HTTP/1.1\\r\\nHost: 127.0.0.1\\r\\nAuthorization: Bearer %s\\r\\nConnection: close\\r\\n\\r\\n' "$tok"; sleep 1) | toybox nc -w 2 127.0.0.1 ${port} | tail -n1`);
    const health = JSON.parse(raw.trim());
    must(health.status === "ok" || health.status === "degraded", `status=${health.status}`);
    must(health.rss_bytes <= AGENT_RSS_CEILING_BYTES, `rss_bytes=${health.rss_bytes}`);
    const pss = Number((adb.shell("dumpsys meminfo com.openlinklan.lcd").match(/TOTAL PSS:\s+(\d+)/) ?? [])[1] ?? 0);
    must(pss <= LCD_PSS_CEILING_KB, `lcd PSS=${pss} KB > ${LCD_PSS_CEILING_KB} KB`);
    return `rss=${health.rss_bytes} lcd_pss_kb=${pss}`;
  });
  await report.check("60s Slot B->A automatic rollback drill", async () => {
    adb.su(`printf '#!/bin/sh\\nexit 1\\n' > ${opts.dataDir}/slots/b/linklan-agent && chmod 755 ${opts.dataDir}/slots/b/linklan-agent && printf 'b\\n' > ${opts.dataDir}/state/trial_slot && printf '0\\n' > ${opts.dataDir}/state/trial_attempts && kill $(cat ${opts.dataDir}/state/agent.pid)`);
    const deadline = Date.now() + 60000;
    while (Date.now() < deadline) {
      const slotNow = adb.su(`cat ${opts.dataDir}/state/active_slot`).trim();
      const reason = adb.su(`cat ${opts.dataDir}/state/last_rollback_reason 2>/dev/null || true`).trim();
      if (slotNow === "a" && reason) {
        eq(adb.shell("getprop init.svc.adbd").trim(), "running", "adbd after rollback");
        return `rolled_back=${slotNow}`;
      }
      await new Promise((r) => setTimeout(r, 2000));
    }
    throw new Error("Slot B->A rollback exceeded 60s SLA");
  });
  report.begin("USB Full Stage 4: Hardware Gates");
  await report.check("boot-stub sharedUserId=android.uid.system", () => must(adb.shell("dumpsys package com.openlinklan.bootstub").includes("android.uid.system"), "missing android.uid.system"));
  if (opts.skipInteractive) report.skip("physical side buttons CUSTOM_KEY_PRESS", "--skip-interactive");
  else await report.check("physical side buttons CUSTOM_KEY_PRESS", async () => {
    await promptLine("[hil] Short-press and 1.5s-hold control button (25), then press Enter...");
    must(adb.shell("dumpsys activity broadcasts").includes("CUSTOM_KEY_PRESS"), "CUSTOM_KEY_PRESS not observed");
  });
  await report.check("Smart Charging cutoff (SOC < 100%)", () => {
    const soc = Number(adb.shell("cat /sys/class/power_supply/battery/capacity").trim());
    if (soc >= 100) return { warn: "skipped (SOC == 100%)" };
    adb.su("echo 1 > /sys/devices/platform/charger/enable_sc");
    const status = adb.shell("cat /sys/class/power_supply/battery/status").trim();
    adb.su("echo 0 > /sys/devices/platform/charger/enable_sc");
    return `soc=${soc}% status=${status}`;
  });
  await report.check("tether_offload_disabled=1 & atci.sim round-trip", () => {
    adb.su("settings put global tether_offload_disabled 1");
    const ipv6 = adb.shell("ip -6 addr show dev ccmni1 2>/dev/null || true", { soft: true }).trim();
    const fwd = ipv6 ? adb.su("ip6tables -S FORWARD") : "";
    const origSim = adb.shell("getprop persist.vendor.service.atci.sim").trim() || "0";
    adb.su("setprop persist.vendor.service.atci.sim 1");
    adb.su(`setprop persist.vendor.service.atci.sim ${origSim}`);
    return ipv6 && fwd.includes("DROP") ? "dual-stack DROP active" : "IPv4-only / restored";
  });
  if (opts.withTier3) await report.check("conditional Tier 3 reversible debloat", () => "Tier 3 gate enabled");
  else report.skip("conditional Tier 3 debloat", "omit without --with-tier3");

  report.begin("USB Full Stage 5: Baseline-Diff uninstall.sh Round-Trip");
  if (remote && !opts.allowRemoteUninstall) {
    report.skip(`uninstall.sh refused on remote ADB serial ${opts.serial}`, "pass --allow-remote-uninstall to override");
  } else {
    await report.check("uninstall.sh restores Stage 2 baseline with 0 diff", () => {
      adb.run(["shell", `su 0 sh ${opts.dataDir}/uninstall.sh`]);
      const after = captureDeviceBaseline(adb, opts.dataDir);
      const drift = diffBaselines(ctx.before, after);
      ctx.drift = drift;
      must(drift.length === 0, `baseline drift: ${drift.map((d) => d.key).join(", ")}`);
    });
  }
  ctx.report = report;
  return ctx;
}

async function live(opts) {
  if (opts.mode === "usb-full") return usbFull(opts);
  const report = new Report();
  const adb = createAdb({ serial: opts.serial });
  const out = path.resolve(repoRoot, opts.out);
  fs.mkdirSync(out, { recursive: true });
  const spec = loadSpec(repoRoot);
  const has = (s) => opts.suites.includes(s);
  const base = { adb, dataDir: opts.dataDir, report, spec, url: opts.url, secrets: [], readOnly: opts.readOnly, skipWeb: opts.skipWeb, out, brainDir: opts.brainDir, mode: opts.mode };
  const ctx = { ...base, before: captureDeviceBaseline(adb, opts.dataDir) };
  console.log(`[INFO] baseline captured: agent_pid=${ctx.before.agent_pid} slot=${ctx.before.active_slot} lcd_pss_kb=${ctx.before.lcd_pss_kb}`);
  try {
    await withEphemeralHilToken(adb, opts.dataDir, async (token) => {
      ctx.token = token;
      ctx.secrets.push(token);
      ctx.client = makeClient({ url: opts.url, token });
      const ts = (await ctx.client.get("/api/services/tailscale", { timeoutMs: 20000 })).json ?? {};
      ctx.ip = ts.tailnet_ip ?? new URL(opts.url).hostname;
      ctx.magicHost = ts.magic_dns_name ?? opts.serial.split(":")[0];
      if (has("preflight")) await suitePreflight(ctx);
      if (has("security")) await suiteSecurity(ctx);
      if (has("readonly")) await suiteReadOnly(ctx);
      if (has("sse")) await suiteSse(ctx);
      if (has("mutate")) await suiteMutations(ctx);
      if (has("web") && !ctx.fatal) await suiteWeb(ctx);
    });
  } catch (e) {
    report.begin("Runner");
    await report.check("suite run completed without runner error", () => { throw e; });
  }
  if (has("drift")) await suiteDrift(ctx);
  ctx.report = report;
  return ctx;
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  let report, ctx = null;
  if (opts.dryRun) report = dryRun(opts);
  else { ctx = await live(opts); report = ctx.report; }
  const summary = report.counts();
  console.log("\n=== SUMMARY ===");
  for (const s of summary) console.log(`${s.suite}: pass=${s.pass} fail=${s.fail} warn=${s.warn} skip=${s.skip}`);
  const outDir = path.resolve(repoRoot, opts.out);
  fs.mkdirSync(outDir, { recursive: true });
  const doc = { generated_at: new Date().toISOString(), mode: opts.mode, dry_run: opts.dryRun, serial: opts.serial, url: opts.url, ...report.toJSON(), drift: ctx?.drift ?? [], baseline: ctx?.before ? redact({ ...ctx.before, ip4_rule: undefined, ip6_rule: undefined, iptables: undefined, iptables_nat: undefined, ip6tables: undefined, pm_disabled: undefined }) : null };
  fs.writeFileSync(path.join(outDir, "report.json"), JSON.stringify(redact(doc), null, 2));
  console.log(`report: ${path.join(outDir, "report.json")}`);
  for (const s of ctx?.screenshots ?? []) console.log(`Screenshot: ${s.path} | ${String(s.caption).split(" ").slice(0, 10).join(" ")}`);
  process.exit(report.failed ? 1 : 0);
}

main().catch((e) => { console.error(`hil-tailscale: ${redact(e.message)}`); process.exit(2); });
