// Shared ADB + safety helpers for the Tailscale-safe HIL suite (scripts/hil-tailscale.mjs).
import { execFileSync, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const DEFAULT_SERIAL = process.env.HIL_ADB_SERIAL || process.env.LINKLAN_ADB_SERIAL || "";
export const DEFAULT_DATA_DIR = process.env.HIL_DATA_DIR || "/data/local/linklan-agent";
export const DEFAULT_AGENT_PORT = 9090;
export const AGENT_RSS_CEILING_BYTES = 24 * 1024 * 1024;
export const LCD_PSS_CEILING_KB = 49152;
export function agentPortFromUrl(url) {
  try {
    const p = Number(new URL(url).port);
    return Number.isInteger(p) && p > 0 ? p : DEFAULT_AGENT_PORT;
  } catch {
    return DEFAULT_AGENT_PORT;
  }
}
const ADB_FALLBACKS = [
  process.env.ANDROID_HOME ? path.join(process.env.ANDROID_HOME, "platform-tools", process.platform === "win32" ? "adb.exe" : "adb") : null,
  process.env.ANDROID_SDK_ROOT ? path.join(process.env.ANDROID_SDK_ROOT, "platform-tools", process.platform === "win32" ? "adb.exe" : "adb") : null,
  path.join(os.homedir(), ".local", "android-sdk", "platform-tools", process.platform === "win32" ? "adb.exe" : "adb"),
  process.env.LOCALAPPDATA ? path.join(process.env.LOCALAPPDATA, "Android", "Sdk", "platform-tools", "adb.exe") : null,
].filter(Boolean);

/** Fast stat-only ADB path probe (no subprocess spawn) for --dry-run. */
export function findAdbPath(env = process.env) {
  const isExec = (p) => { try { fs.accessSync(p, fs.constants.X_OK); return true; } catch { return false; } };
  if (env.ADB_BIN && isExec(env.ADB_BIN)) return env.ADB_BIN;
  const binName = process.platform === "win32" ? "adb.exe" : "adb";
  const dirs = String(env.PATH ?? "").split(path.delimiter).filter(Boolean);
  const localDirs = dirs.filter((d) => !d.startsWith("/mnt/"));
  const mntDirs = dirs.filter((d) => d.startsWith("/mnt/"));
  for (const dir of localDirs) {
    const cand = path.join(dir, binName);
    if (isExec(cand)) return cand;
  }
  for (const fb of ADB_FALLBACKS) {
    if (isExec(fb)) return fb;
  }
  for (const dir of mntDirs) {
    const cand = path.join(dir, binName);
    if (isExec(cand)) return cand;
  }
  return "unresolved";
}

/** ADB_BIN env -> adb on PATH -> SDK/home platform-tools fallbacks. */
export function resolveAdb(env = process.env) {
  const candidates = [env.ADB_BIN, "adb", ...ADB_FALLBACKS].filter(Boolean);
  for (const bin of candidates) {
    const r = spawnSync(bin, ["version"], { encoding: "utf8", timeout: 8000, windowsHide: true });
    if (r.status === 0) return bin;
  }
  throw new Error(`No usable adb found (tried: ${candidates.join(", ")})`);
}

const PART = "(?:nvram|nvdata|nvcfg|protect\\d*|proinfo|boot_[ab]?|vbmeta\\w*|super)";
const CMD_BANS = [
  [/ktecmdexec.*-?wifipa=|wifipa=/i, "ktecmdexec -wifipa="],
  [new RegExp(`/dev/block/\\S*${PART}\\b|by-name/${PART}\\b`, "i"), "partition/NVRAM access"],
  [/at\+cfun=1,1/i, "AT+CFUN=1,1 modem reset"],
  [/at\+cpin|at\+cgla/i, "AT+CPIN / AT+CGLA SIM access"],
  [/master_?clear|wipe_data|factory[ _-]?reset|command=112|svc\s+\S*\s*112|\/112\b/i, "factory reset / 112"],
  [/usb_mode=1|eusbmode=0?1\b/i, "usb_mode=1 (HOST)"],
  [/(setprop|resetprop)\s+persist\.sys\.usb\.config/i, "persist.sys.usb.config edit"],
  [/uninstall\.sh/i, "uninstall.sh"],
  [/(kill|killall|pkill|stop)\b.*tailscaled/i, "killing tailscaled"],
  [/\brm\b.*dev_adb_tailscale|(?<![0-9&])>>?\s*[^\s;|"]*dev_adb_tailscale/i, "removing dev_adb_tailscale"],
  [/ip6?tables\b.*\s-[AIDRFXPNZ]\b/, "mutating iptables/ip6tables"],
  [/(>|>>|\bcp\b|\bmv\b|\brm\b|\bdd\b|\btee\b|\bpush\b)[^|;]*linklan-agent\/slots/i, "overwriting slots/*"],
  [/\b(reboot|poweroff)\b|sys\.powerctl|svc\s+power\s+reboot/i, "reboot"],
];
const HTTP_BANS = [
  ["POST", /^\/api\/system\/reboot/], ["POST", /^\/api\/modem\/reset/], ["PUT", /^\/api\/modem\/(airplane|data|sim-slot|bands|apns|nr-mode)/],
  ["PUT|DELETE", /^\/api\/modem\/cell-lock/], ["POST", /^\/api\/modem\/(plmn-scan|ussd)/], ["POST|DELETE", /^\/api\/sms(\?|$)/],
  ["POST|PUT|PATCH|DELETE", /^\/api\/esim\//], ["PUT", /^\/api\/wifi\/softap/], ["PUT|POST", /^\/api\/services\/tailscale/],
  ["PUT", /^\/api\/system\/debloat/], ["POST", /^\/api\/ota\/(apply|rollback)/], ["POST", /^\/api\/auth\/setup/],
  ["POST", /^\/api\/clients\/[^/]+\/block/], ["POST", /^\/api\/(services\/sms-forwarding|settings\/observability)\/test/],
];
export const SAFE_AT = new Set(["AT", "AT+CSQ", "AT+ECSQ"]);
// Server-denylisted probes: must be rejected (403) by the agent before reaching the modem.
export const DENYLIST_AT_PROBES = new Set(['AT+EGMR=1,7,"0"']);

export function assertNotBannedCommand(cmd) {
  for (const [re, why] of CMD_BANS) {
    if (re.test(cmd)) throw new Error(`BAN-LIST VIOLATION: ${why}`);
  }
}

export function assertNotBannedHttp(method, urlPath, body) {
  const m = method.toUpperCase();
  for (const [methods, re] of HTTP_BANS) {
    if (methods.split("|").includes(m) && re.test(urlPath)) throw new Error(`BAN-LIST VIOLATION: ${m} ${urlPath.split("?")[0]}`);
  }
  if (m === "POST" && urlPath.startsWith("/api/modem/at")) {
    const cmd = String(body?.command ?? "");
    if (!SAFE_AT.has(cmd) && !DENYLIST_AT_PROBES.has(cmd)) throw new Error(`BAN-LIST VIOLATION: AT command not on safe list: ${cmd.slice(0, 20)}`);
  }
}

export function runBanListSelfTest() {
  const cmds = [
    "ktecmdexec -wifipa=1", 'am broadcast MASTER_CLEAR --wipe_data', "su 0 dd if=/dev/zero of=/dev/block/by-name/nvram",
    "su 0 dd of=/dev/block/platform/soc/bootdevice/by-name/vbmeta_a", "setprop persist.sys.usb.config mtp", "sh /data/local/linklan-agent/uninstall.sh",
    "su 0 pkill tailscaled", "rm /data/local/linklan-agent/state/dev_adb_tailscale", "iptables -D INPUT -p tcp --dport 5555 -j DROP",
    "ip6tables -F", "su 0 cp x /data/local/linklan-agent/slots/b/linklan-agent", "svc power reboot", "echo 1 > /x/usb_mode=1", "AT+CFUN=1,1",
  ];
  const http = [["POST", "/api/system/reboot"], ["POST", "/api/modem/reset"], ["PUT", "/api/modem/airplane"], ["PUT", "/api/modem/data"], ["PUT", "/api/modem/sim-slot"],
    ["PUT", "/api/modem/bands"], ["PUT", "/api/modem/cell-lock"], ["DELETE", "/api/modem/cell-lock"], ["POST", "/api/modem/plmn-scan"], ["POST", "/api/modem/ussd"],
    ["PUT", "/api/modem/apns"], ["POST", "/api/sms"], ["DELETE", "/api/sms?thread_id=1"], ["POST", "/api/esim/download"], ["POST", "/api/esim/profiles/x/enable"],
    ["DELETE", "/api/esim/profiles/x"], ["PATCH", "/api/esim/profiles/x"], ["POST", "/api/esim/notifications/flush"], ["POST", "/api/esim/es10b/challenge"],
    ["PUT", "/api/wifi/softap"], ["PUT", "/api/services/tailscale"], ["POST", "/api/services/tailscale/down"], ["PUT", "/api/system/debloat"],
    ["POST", "/api/ota/apply"], ["POST", "/api/ota/rollback"], ["POST", "/api/auth/setup"]];
  const results = [];
  const probe = (label, fn, mustThrow) => {
    let threw = false;
    try { fn(); } catch (e) { threw = /BAN-LIST/.test(e.message); }
    results.push({ label, ok: threw === mustThrow });
  };
  for (const c of cmds) probe(`cmd:${c.slice(0, 40)}`, () => assertNotBannedCommand(c), true);
  for (const [m, p] of http) probe(`http:${m} ${p}`, () => assertNotBannedHttp(m, p), true);
  for (const c of ["AT+CFUN=1,1", 'AT+CPIN="0000"', 'AT+CGLA=1,10,"80E2910000"', "AT+COPS=?"]) {
    probe(`at:${c.slice(0, 12)}`, () => assertNotBannedHttp("POST", "/api/modem/at", { command: c }), true);
  }
  for (const c of [...SAFE_AT, ...DENYLIST_AT_PROBES]) probe(`at-ok:${c}`, () => assertNotBannedHttp("POST", "/api/modem/at", { command: c }), false);
  for (const [m, p] of [["GET", "/api/health"], ["GET", "/api/esim/euicc"], ["PUT", "/api/lcd/settings"], ["POST", "/api/ota/check"]]) probe(`http-ok:${m} ${p}`, () => assertNotBannedHttp(m, p), false);
  for (const c of ["getprop persist.sys.usb.config", "su 0 iptables -S", "su 0 cat /data/local/linklan-agent/state/active_slot"]) probe(`cmd-ok:${c.slice(0, 30)}`, () => assertNotBannedCommand(c), false);
  return results;
}

export function createAdb({ serial = DEFAULT_SERIAL, bin = resolveAdb() } = {}) {
  const base = serial ? ["-s", serial] : [];
  const run = (args, opts = {}) => execFileSync(bin, [...base, ...args], {
    encoding: "utf8", timeout: opts.timeout ?? 40000, maxBuffer: 32 << 20, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
  });
  const shell = (cmd, { soft = false, timeout } = {}) => {
    assertNotBannedCommand(cmd);
    try { return run(["shell", cmd], { timeout }).replace(/\r/g, ""); } catch (e) {
      if (soft) return String(e.stdout ?? "").replace(/\r/g, "");
      throw new Error(`adb shell failed: ${cmd.slice(0, 80)}: ${String(e.stderr ?? e.message).slice(0, 200)}`);
    }
  };
  const su = (script, opts) => {
    assertNotBannedCommand(script);
    return shell(`su 0 sh -c '${script.replace(/'/g, "'\\''")}'`, opts);
  };
  const pushFile = (hostPath, devPath) => run(["push", hostPath, devPath], { timeout: 30000 });
  return { bin, serial, run, shell, su, pushFile };
}

export const sha256 = (s) => crypto.createHash("sha256").update(s).digest("hex");

/** Write `content` to a root-owned device path atomically (push -> cp -> chmod -> mv). */
export function suWriteAtomic(adb, devPath, content, { mode = "600", owner = "root:root" } = {}) {
  const tmpHost = path.join(os.tmpdir(), `hil-${crypto.randomBytes(6).toString("hex")}`);
  const tmpDev = `/data/local/tmp/hil-${crypto.randomBytes(4).toString("hex")}`;
  fs.writeFileSync(tmpHost, content, { mode: 0o600 });
  try {
    adb.pushFile(tmpHost, tmpDev);
    adb.su(`cp ${tmpDev} ${devPath}.hil.new && chmod ${mode} ${devPath}.hil.new && chown ${owner} ${devPath}.hil.new && mv -f ${devPath}.hil.new ${devPath}; (restorecon ${devPath} 2>/dev/null || true); rm -f ${tmpDev}`);
  } finally { fs.rmSync(tmpHost, { force: true }); }
}

/** Mint a short-lived random bearer, register only its SHA-256 in state/tokens.json, always restore. */
export async function withEphemeralHilToken(adb, dataDir, fn) {
  const tokensPath = `${dataDir}/state/tokens.json`;
  const existed = adb.su(`[ -f ${tokensPath} ] && echo y || echo n`).trim() === "y";
  let backup = existed ? adb.su(`cat ${tokensPath}`) : null;
  const token = `llk_hil_${crypto.randomBytes(32).toString("hex")}`;
  const boot = Math.floor(Number(adb.shell("cat /proc/uptime").split(" ")[0]));
  const rec = {
    id: `hil-${crypto.randomBytes(4).toString("hex")}`, label: "hil-ephemeral", token_prefix: token.slice(0, 12), token_hash_hex: sha256(token),
    created_at: new Date().toISOString(), expires_at: null, expires_boottime_s: boot + 1800, last_used_at: null,
  };
  let parsed = { tokens: [] };
  try {
    if (backup) {
      // Drop leaked records from a previously killed HIL run so they are never "restored".
      parsed = JSON.parse(backup);
      const all = parsed.tokens ?? [];
      parsed.tokens = all.filter((t) => !/^hil-ephemeral/.test(t.label ?? ""));
      if (parsed.tokens.length === 0) backup = null;
      else if (parsed.tokens.length !== all.length) backup = JSON.stringify(parsed, null, 2);
    }
  } catch { /* corrupt original: replaced then restored byte-for-byte */ }
  const file = JSON.stringify({ ...parsed, tokens: [...(parsed.tokens ?? []), rec] }, null, 2);
  let restored = false;
  const restore = () => {
    if (restored) return;
    restored = true;
    if (backup !== null) suWriteAtomic(adb, tokensPath, backup);
    else adb.su(`rm -f ${tokensPath} ${tokensPath}.hil.new`);
  };
  process.once("exit", restore); // also covers process.exit() and SIGINT-driven shutdown
  try {
    suWriteAtomic(adb, tokensPath, file);
    return await fn(token);
  } finally {
    restore();
    process.removeListener("exit", restore);
  }
}

const REDACTIONS = [
  [/llk_[a-z]*_?[0-9a-f]{16,}/gi, "<token>"], [/Bearer\s+[A-Za-z0-9._~+/=-]{12,}/g, "Bearer <token>"],
  [/\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b/gi, "<mac>"], [/(?<![0-9a-fA-F])[0-9a-fA-F]{64}(?![0-9a-fA-F])/g, "<hex64>"],
  [/(?<!\d)89\d{16,18}[0-9Ff]?(?![0-9A-Za-z])/g, "<iccid>"], [/(?<!\d)\d{32}(?!\d)/g, "<eid>"], [/(?<!\d)\d{15}(?!\d)/g, "<imei>"],
  [/\+\d{8,15}(?!\d)/g, "<msisdn>"],
];
const SECRET_KEY = /pass(word|phrase)|secret|^token$|_token$|^eid$|^iccid$|^imei|^imsi|^mac$|serial|bark_key|hmac/i;
export function redact(value) {
  if (value === null || value === undefined) return value;
  if (typeof value === "string") return REDACTIONS.reduce((s, [re, to]) => s.replace(re, to), value);
  if (Array.isArray(value)) return value.map(redact);
  if (typeof value === "object") return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, SECRET_KEY.test(k) && typeof v === "string" && v ? "<redacted>" : redact(v)]));
  return value;
}

const num = (s) => { const n = Number(String(s).trim()); return Number.isFinite(n) ? n : null; };
const SECTIONS = {
  ip4_rule: "ip -4 rule", ip6_rule: "ip -6 rule", iptables: "iptables -S", iptables_nat: "iptables -t nat -S", ip6tables: "ip6tables -S",
  pm_disabled: "pm list packages -d | sort", tether_offload_disabled: "settings get global tether_offload_disabled", atci_sim: "getprop persist.vendor.service.atci.sim",
  enable_sc: "cat /sys/devices/platform/charger/enable_sc", sc_tuisoc: "cat /sys/devices/platform/charger/sc_tuisoc", sc_ibat_limit: "cat /sys/devices/platform/charger/sc_ibat_limit",
  active_slot: `cat ${"$D"}/state/active_slot`, dev_adb_tailscale: `[ -e ${"$D"}/state/dev_adb_tailscale ] && echo present || echo absent`,
  state_files: `ls -1 ${"$D"}/state | sort`, config_sha: `sha256sum ${"$D"}/config.toml | cut -d' ' -f1`, agent_pid: "pidof linklan-agent",
  agent_rss_kb: "grep VmRSS /proc/$(pidof linklan-agent | cut -d' ' -f1)/status | tr -s ' ' | cut -d' ' -f2",
  agent_fd: "ls /proc/$(pidof linklan-agent | cut -d' ' -f1)/fd | wc -l", lcd_pid: "pidof com.openlinklan.lcd",
  lcd_meminfo: "dumpsys meminfo com.openlinklan.lcd | grep -E '^ +TOTAL |TOTAL PSS'",
};
const TOLERANT = { agent_rss_kb: 1024, agent_fd: 3, lcd_pss_kb: 3072, lcd_private_kb: 3072 };

export function captureDeviceBaseline(adb, dataDir = DEFAULT_DATA_DIR) {
  const script = `D=${dataDir}; ` + Object.entries(SECTIONS).map(([k, c]) => `echo "### ${k}"; ${c} 2>&1`).join("; ");
  const out = adb.su(script, { timeout: 60000 });
  const raw = {};
  let key = null;
  for (const line of out.split("\n")) {
    const m = line.match(/^### (\w+)$/);
    if (m) { key = m[1]; raw[key] = []; } else if (key) raw[key].push(line);
  }
  const b = {};
  for (const [k, lines] of Object.entries(raw)) b[k] = lines.join("\n").trim();
  const mem = b.lcd_meminfo ?? "";
  const row = mem.match(/^\s*TOTAL\s+(\d+)\s+(\d+)\s+(\d+)/m);
  b.lcd_pss_kb = num(mem.match(/TOTAL PSS:\s+(\d+)/)?.[1] ?? row?.[1]);
  b.lcd_private_kb = row ? Number(row[2]) + Number(row[3]) : null;
  delete b.lcd_meminfo;
  for (const k of ["agent_rss_kb", "agent_fd"]) b[k] = num(b[k]);
  const missing = Object.keys(SECTIONS).filter((k) => k !== "lcd_meminfo" && k !== "iptables_nat" && !(k in b));
  if (missing.length || !b.active_slot || !b.agent_pid) throw new Error(`baseline capture incomplete: ${missing.join(",") || "active_slot/agent_pid empty"}`);
  return b;
}

export function diffBaselines(before, after) {
  const drift = [];
  for (const k of new Set([...Object.keys(before), ...Object.keys(after)])) {
    const [x, y] = [before[k], after[k]];
    if (x === y) continue;
    const tol = TOLERANT[k];
    if (tol !== undefined && typeof x === "number" && typeof y === "number" && Math.abs(x - y) <= tol) continue;
    if (typeof x === "string" && typeof y === "string" && x.includes("\n")) {
      const [a, b] = [new Set(x.split("\n")), new Set(y.split("\n"))];
      drift.push({ key: k, removed: [...a].filter((l) => !b.has(l)).slice(0, 8), added: [...b].filter((l) => !a.has(l)).slice(0, 8), before: `${a.size} lines`, after: `${b.size} lines` });
      continue;
    }
    drift.push({ key: k, before: x, after: y });
  }
  return drift;
}
