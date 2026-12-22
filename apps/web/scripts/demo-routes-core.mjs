import fs from "node:fs";
import path from "node:path";
import { badReq, clampInt, dispatch, notFound, nowIso, sendErr, sendOk, str } from "./demo-helpers.mjs";
import { buildDemoRfTelemetryPatch } from "./demo-routes-rf.mjs";

const AT_DENYLIST = [
  "AT+EGMR=1", "AT+EMACW", "AT+EIMEI", "AT+EUSBMODE=1", "AT+CLCK", "AT+CPWD", "AT+CCHO",
  "AT+EBOOT", "AT+EPIN", "AT+ESUO", "AT^NVWR", "AT+QNVW", "AT+QPRTPARA", "AT+EMMCHLCK=",
];
const GSM7_BASIC = new Set(
  "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà",
);
const GSM7_EXT = new Set("\f^{}\\[~]|€");
const EMPTY_CELL_LOCK = { locked: false, rat: null, arfcn: null, pci: null, lock_mode: null, gsm1900: false };

function estimateSmsEncoding(text) {
  let u = 0;
  let gsm = true;
  for (const ch of text) {
    if (GSM7_BASIC.has(ch)) u += 1;
    else if (GSM7_EXT.has(ch)) u += 2;
    else gsm = false;
  }
  if (gsm) return { encoding: "gsm7", segments: u <= 160 ? 1 : Math.ceil(u / 153) };
  return { encoding: "ucs2", segments: text.length <= 70 ? 1 : Math.ceil(text.length / 67) };
}

function resetSupportedBands(bands) {
  for (const key of ["lte_bands", "nr_bands"]) {
    bands[key] = (bands[key] ?? []).map((b) => ({ ...b, enabled: Boolean(b.supported) }));
  }
}

const GET_ROUTES = {
  "/api/status": "status", "/api/telemetry/history": "history", "/api/clients": "clients",
  "/api/power/charging": "charging", "/api/power/thermals": "thermals", "/api/power/leds": "leds",
  "/api/health": "health", "/api/ota/status": "ota", "/api/lcd/settings": "lcd",
  "/api/esim/euicc": "euicc", "/api/esim/notifications": "esimNotifications", "/api/modem/sim-slot": "simSlot",
  "/api/modem/bands": "modemBands", "/api/modem/apns": "apns", "/api/sms": "smsThreads",
  "/api/services/sms-forwarding": "smsForwarding", "/api/wifi/softap": "softAp",
  "/api/services/tailscale": "tailscale", "/api/services/doh": "doh", "/api/traffic": "traffic",
  "/api/wan": "wan", "/api/wan/wifi/scan": "wanWifiScan", "/api/wan/wifi/profiles": "wanWifiProfiles",
  "/api/system/debloat": "debloat", "/api/services/scheduler": "scheduler",
  "/api/diagnostics/bundle": "diagnostics", "/api/settings/observability": "observability",
  "/api/auth/tokens": "authTokens",
};

function ensureDemoNetState(state) {
  state.netConfig ??= { ipv6_tether_enabled: true, custom_dns_servers: ["1.1.1.1"] };
  state.userFirewall ??= {
    firewall_enabled: true,
    ip_blocklist: [],
    port_forwards: [
      { id: "pf_demo_ssh", name: "Demo SSH", proto: "tcp", external_port: 2222, internal_ip: "192.168.43.20", internal_port: 22, enabled: false },
    ],
    dmz_host: null,
  };
}

export function handleCoreGetDemoRoute(method, urlPath, state, req, res, fixturesDir, sendJson) {
  if (method !== "GET") return false;
  if (GET_ROUTES[urlPath]) return sendOk(sendJson, res, state[GET_ROUTES[urlPath]]);
  if (urlPath === "/api/net/config" || urlPath === "/api/net/firewall") {
    ensureDemoNetState(state);
    return sendOk(sendJson, res, urlPath.endsWith("config") ? state.netConfig : state.userFirewall);
  }
  if (urlPath === "/api/modem/cell-lock") return sendOk(sendJson, res, state.modemBands.cell_lock);
  if (urlPath === "/api/services/sms-forwarding/queue") return sendOk(sendJson, res, state.smsForwarding.retry_queue);
  if (urlPath !== "/api/events") return false;

  res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" });
  const sseText = fs.readFileSync(path.join(fixturesDir, "sse/telemetry-and-heartbeat.txt"), "utf8");
  res.write(sseText.endsWith("\n\n") ? sseText : `${sseText}\n`);
  const telemetryLine = sseText.split(/\r?\n/).find((l) => l.startsWith('data: {"type":"Telemetry"'));
  const baseTelemetry = telemetryLine ? JSON.parse(telemetryLine.slice(6)) : null;
  let nextId = 5;
  let tick = 0;
  const telemetryTimer = setInterval(() => {
    if (res.writableEnded || !baseTelemetry) return;
    const patch = buildDemoRfTelemetryPatch(state, ++tick);
    const data = { ...baseTelemetry.data, timestamp: nowIso(), event_marker: null };
    for (const k of ["rsrp", "rf_score", "ca_bandwidth_mhz", "lte_rsrp", "nr_rsrp"]) {
      if (patch[k] !== undefined) data[k] = patch[k];
    }
    res.write(`id: ${nextId++}\nevent: Telemetry\ndata: ${JSON.stringify({ type: "Telemetry", data })}\n\n`);
  }, 1500);
  const pingTimer = setInterval(() => { if (!res.writableEnded) res.write(": ping\n\n"); }, 10_000);
  req.on("close", () => { clearInterval(telemetryTimer); clearInterval(pingTimer); });
  return true;
}

const CORE_MUTATIONS = {
  "POST /api/auth/setup": () => ({ setup_complete: true, user: "admin" }),
  "POST /api/auth/login": ({ body }) => ({
    authenticated: true,
    expires_at: new Date(Date.now() + (body.remember_me ? 30 : 1) * 86_400_000).toISOString(),
  }),
  "POST /api/auth/logout": () => ({ authenticated: false, expires_at: null }),
  "PUT /api/auth/password": ({ body, bad }) => {
    if (!String(body.current_password ?? "") || String(body.new_password ?? "").length < 8) {
      bad("current_password is required and new_password must be at least 8 characters");
      return;
    }
    return { ok: true };
  },
  "POST /api/diagnostics/ping": ({ body, bad }) => {
    const target = str(body.target);
    if (!target) { bad("target is required"); return; }
    const count = clampInt(body.count ?? 4, 1, 20, 4);
    return {
      ok: true, target, transmitted: count, received: count, packet_loss_pct: 0, avg_rtt_ms: 24.6, duration_ms: 210,
      output: `PING ${target} (${target}): 56 data bytes\n64 bytes from ${target}: seq=0 ttl=57 time=24.1 ms\n${count} packets transmitted, ${count} packets received, 0% packet loss\nround-trip min/avg/max = 22.4/24.6/27.8 ms`,
    };
  },
  "POST /api/diagnostics/traceroute": ({ body, bad }) => {
    const target = str(body.target);
    if (!target) { bad("target is required"); return; }
    const hops = [
      { hop: 1, address: "192.0.2.1", rtt_ms: 1.8, timed_out: false },
      { hop: 2, address: "198.51.100.1", rtt_ms: 16.4, timed_out: false },
      { hop: 3, address: target, rtt_ms: 24.2, timed_out: false },
    ];
    return { ok: true, target, hops, output: hops.map((h) => ` ${h.hop}  ${h.address}  ${h.rtt_ms} ms`).join("\n"), duration_ms: 340 };
  },
  "POST /api/diagnostics/dns": ({ body, bad }) => {
    const hostname = str(body.hostname);
    if (!hostname) { bad("hostname is required"); return; }
    const recordType = String(body.record_type ?? "A");
    const server = str(body.server, "1.1.1.1") || "1.1.1.1";
    const records = recordType === "AAAA" ? ["2001:db8::1"] : recordType === "TXT" ? ['"v=spf1 -all"'] : ["198.51.100.10"];
    return { ok: true, hostname, record_type: recordType, server, records, duration_ms: 32, error: null };
  },
  "PUT /api/traffic/quota": ({ body, state, bad }) => {
    const q = state.traffic.cellular_quota;
    if ("daily_limit_bytes" in body) q.daily_limit_bytes = body.daily_limit_bytes ?? null;
    if ("monthly_limit_bytes" in body) q.monthly_limit_bytes = body.monthly_limit_bytes ?? null;
    if (typeof body.billing_day === "number") {
      if (body.billing_day < 1 || body.billing_day > 28) { bad("billing_day must be between 1 and 28"); return; }
      q.billing_day = Math.round(body.billing_day);
    }
    if (typeof body.enforce_cap === "boolean") q.enforce_cap = body.enforce_cap;
    const over = (q.daily_limit_bytes !== null && q.daily_used_bytes >= q.daily_limit_bytes) ||
      (q.monthly_limit_bytes !== null && q.monthly_used_bytes >= q.monthly_limit_bytes);
    q.cap_enforced_active = Boolean(q.enforce_cap && over);
    state.traffic.updated_at = nowIso();
    return state.traffic;
  },
  "POST /api/traffic/reset": ({ body, state, bad }) => {
    const scope = String(body.scope ?? "");
    if (!["daily", "monthly", "all"].includes(scope)) { bad("scope must be daily, monthly, or all"); return; }
    const q = state.traffic.cellular_quota;
    if (scope !== "monthly") q.daily_used_bytes = 0;
    if (scope !== "daily") q.monthly_used_bytes = 0;
    q.cap_enforced_active = false;
    state.traffic.updated_at = nowIso();
    return state.traffic;
  },
  "POST /api/auth/tokens": ({ body, state }) => {
    const days = typeof body.expires_in_days === "number" ? body.expires_in_days : null;
    const created = {
      id: `tok_${Date.now()}`, label: String(body.label ?? "Companion"),
      token: "llk_demo_example_token_not_real_0123456789abcdef",
      qr_payload: "openlinklan://pair?host=192.168.43.1:9090&token=llk_demo_example_token",
      created_at: nowIso(),
      expires_at: days ? new Date(Date.now() + days * 86_400_000).toISOString() : null,
    };
    state.authTokens.tokens = [
      { id: created.id, label: created.label, token_prefix: created.token.slice(0, 12), created_at: created.created_at, expires_at: created.expires_at },
      ...(state.authTokens.tokens ?? []),
    ];
    return created;
  },
  "PUT /api/modem/sim-slot": ({ body, state }) => {
    const slot = body.slot === 0 ? 0 : 1;
    state.simSlot = { slot, active_slot_label: slot === 1 ? "euicc_1" : "physical_sim_0", physical_sim_present: false, euicc_present: true, telephony_sub_id: slot === 1 ? 5 : -1 };
    return state.simSlot;
  },
  "POST /api/esim/download": ({ body, ok }) => {
    const code = str(body.activation_code);
    const needsCc = code.toUpperCase().startsWith("LPA:1$") && code.slice(6).split("$")[3]?.trim() === "1" && !body.confirmation_code;
    ok({ session_id: "esim_demo_01", phase: needsCc ? "cc_required" : "installing", iccid_masked: "8901...5678", ppr_required: !body.ppr_confirmed, confirmation_code_required: needsCc }, 202);
  },
  "POST /api/esim/notifications/flush": ({ state }) => {
    state.esimNotifications.notifications = [];
    return { flushed: 1, remaining: 0, failed: 0 };
  },
  "POST /api/esim/download/cancel": () => ({ cancelled: true, message: "Demo eSIM download cancelled." }),
  "POST /api/esim/es10b/cancel": () => ({ cancel_session_response: "BF3503800100", channel_closed: true }),
  "PUT /api/modem/nr-mode": ({ body, state }) => {
    const nrMap = { sa_nsa: 7, sa_only: 3, nsa_only: 5, lte_only: 1, lte_umts: 1, umts_only: 1 };
    const mode = String(body.nr_mode ?? "sa_nsa");
    state.status.nr_mode = mode;
    return { nr_mode: mode, e5gopt_value: nrMap[mode] ?? 7 };
  },
  "PUT /api/modem/airplane": ({ body, state }) => {
    const enabled = Boolean(body.enabled);
    state.status.airplane_mode = enabled;
    return { enabled, cfun_value: enabled ? 4 : 1 };
  },
  "PUT /api/modem/data": ({ body, state }) => {
    state.status.mobile_data_enabled = Boolean(body.mobile_data_enabled);
    state.status.data_roaming_enabled = Boolean(body.data_roaming_enabled);
    return body;
  },
  "PUT /api/modem/bands": ({ body, state }) => {
    const lte = Array.isArray(body.lte_bands) ? body.lte_bands : [];
    const nr = Array.isArray(body.nr_bands) ? body.nr_bands : [];
    state.modemBands.lte_bands = state.modemBands.lte_bands.map((b) => ({ ...b, enabled: lte.includes(b.band) }));
    state.modemBands.nr_bands = state.modemBands.nr_bands.map((b) => ({ ...b, enabled: nr.includes(b.band) }));
    return state.modemBands;
  },
  "POST /api/modem/bands/reset": ({ state }) => { resetSupportedBands(state.modemBands); return state.modemBands; },
  "POST /api/modem/reset-defaults": ({ state }) => {
    Object.assign(state.status, { airplane_mode: false, mobile_data_enabled: true, nr_mode: "sa_nsa" });
    state.modemBands.cell_lock = { ...EMPTY_CELL_LOCK };
    resetSupportedBands(state.modemBands);
    return { ok: true, airplane_mode: false, mobile_data_enabled: true, nr_mode: "sa_nsa", cell_lock: state.modemBands.cell_lock, bands: state.modemBands };
  },
  "PUT /api/modem/cell-lock": ({ body, state, bad }) => {
    const lockMode = body.lock_mode === 3 ? 3 : 0;
    const hasPci = typeof body.pci === "number" && Number.isFinite(body.pci);
    if (lockMode === 3 && (!hasPci || body.pci < 0 || body.pci > 1007)) { bad("pci (0..=1007) is required for lock_mode 3"); return; }
    if (hasPci && (body.pci < 0 || body.pci > 1007)) { bad("pci must be between 0 and 1007"); return; }
    state.modemBands.cell_lock = { locked: true, rat: body.rat ?? "NR", arfcn: body.arfcn ?? 0, pci: hasPci ? body.pci : null, lock_mode: lockMode, gsm1900: Boolean(body.gsm1900) };
    return state.modemBands.cell_lock;
  },
  "DELETE /api/modem/cell-lock": ({ state }) => {
    state.modemBands.cell_lock = { ...EMPTY_CELL_LOCK };
    return state.modemBands.cell_lock;
  },
  "POST /api/modem/plmn-scan": ({ state }) => state.plmnScan,
  "POST /api/modem/plmn-select": ({ body, state, bad, sendJson, res }) => {
    if (body.mode !== "manual") {
      const auto = (state.plmnScan.networks ?? []).find((n) => n.status === "current")?.operator_long ?? state.status.carrier_name;
      return { ok: true, mode: "auto", operator: auto, mcc_mnc: null };
    }
    const mccMnc = str(body.mcc_mnc);
    if (!/^\d{5,6}$/.test(mccMnc)) { bad("mcc_mnc must be 5 to 6 digits for manual selection"); return; }
    const match = (state.plmnScan.networks ?? []).find((n) => n.mcc_mnc === mccMnc);
    if (match?.status === "forbidden") { sendErr(sendJson, res, 400, "forbidden_plmn", "Cannot select a forbidden carrier."); return; }
    state.plmnScan.networks = (state.plmnScan.networks ?? []).map((n) => ({
      ...n, status: n.mcc_mnc === mccMnc ? "current" : n.status === "current" ? "available" : n.status,
    }));
    const operator = match?.operator_long ?? mccMnc;
    state.status.carrier_name = operator;
    return { ok: true, mode: "manual", operator, mcc_mnc: mccMnc };
  },
  "POST /api/modem/ussd": ({ body }) => ({ status: 0, response: `Simulated USSD reply for ${String(body.code ?? "")}: Balance 18.4 GB`, dcs: 15 }),
  "PUT /api/modem/apns": ({ body, state }) => {
    const apns = state.apns.apns;
    const idx = apns.findIndex((a) => a.id === body.id);
    const hasPassword = typeof body.password === "string" && body.password.length > 0 ? true : idx >= 0 ? Boolean(apns[idx].has_password) : false;
    if (idx >= 0) {
      const existing = apns[idx];
      const { password: _pw, ...rest } = body;
      apns[idx] = {
        ...existing, ...rest, mcc: rest.mcc ?? existing.mcc, mnc: rest.mnc ?? existing.mnc,
        mtu: rest.mtu !== undefined ? rest.mtu : existing.mtu,
        user: rest.user !== undefined ? rest.user : (existing.user ?? null),
        has_password: hasPassword, auth_type: rest.auth_type !== undefined ? rest.auth_type : (existing.auth_type ?? 0),
        proxy: rest.proxy !== undefined ? rest.proxy : (existing.proxy ?? null),
        port: rest.port !== undefined ? rest.port : (existing.port ?? null),
      };
    } else {
      const mcc = body.mcc ?? "001";
      const mnc = body.mnc ?? "01";
      apns.push({
        id: apns.reduce((m, a) => Math.max(m, Number(a.id) || 0), 0) + 1,
        name: body.name, apn: body.apn, numeric: `${mcc}${mnc}`, mcc, mnc,
        protocol: body.protocol ?? "IPV4V6", roaming_protocol: body.roaming_protocol ?? "IPV4V6",
        type: body.type ?? "default,supl", mtu: body.mtu ?? 1420, carrier_enabled: true,
        active: apns.length === 0, ipv6_dotted_raw: null, user: body.user ?? null, has_password: hasPassword,
        auth_type: body.auth_type ?? 0, proxy: body.proxy ?? null, port: body.port ?? null,
      });
    }
    return state.apns;
  },
  "POST /api/modem/at": ({ body, sendJson, res }) => {
    const command = str(body.command);
    const upper = command.toUpperCase();
    if (AT_DENYLIST.some((p) => upper.startsWith(p)) || upper.includes("WIFIPA=")) {
      sendErr(sendJson, res, 403, "blocked_by_denylist", "blocked_by_denylist: AT command rejected by rild-atci NVRAM/IMEI denylist");
      return;
    }
    return { command, response: upper === "AT+CGMI" ? "LA7-5G\r\nOK" : "+E5GOPT: 7\r\nOK", ok: true, cme_error: null, blocked_by_denylist: false, duration_ms: 14 };
  },
  "POST /api/modem/reset": () => ({ ok: true, delay_s: 3, message: "Demo modem reset triggered." }),
  "POST /api/sms": ({ body, state }) => {
    const text = String(body.body ?? "");
    const recipient = String(body.recipient ?? "");
    const enc = estimateSmsEncoding(text);
    const msg = {
      id: `sms_${Date.now()}`, thread_id: `thr_${recipient.replace(/\W+/g, "")}`, address: recipient,
      body: text, direction: "outbound", slot: body.slot ?? 1, subscription_id: body.slot === 0 ? 1 : 5,
      timestamp: nowIso(), unread: false, is_flash: false, otp_code: null, delivery_status: "sent", ...enc,
    };
    const existing = state.smsThreads.threads.find((t) => t.address === recipient || t.thread_id === msg.thread_id);
    if (existing) { existing.last_message_at = msg.timestamp; existing.messages.push(msg); }
    else state.smsThreads.threads.unshift({ thread_id: msg.thread_id, address: recipient, last_message_at: msg.timestamp, unread_count: 0, latest_otp_code: null, messages: [msg] });
    return msg;
  },
  "POST /api/sms/read": ({ body, state, bad }) => {
    const tid = typeof body.thread_id === "string" ? body.thread_id.trim() : "";
    const mid = typeof body.message_id === "string" ? body.message_id.trim() : "";
    if (!tid && !mid) { bad("thread_id or message_id is required"); return; }
    for (const t of state.smsThreads.threads) {
      for (const m of t.messages ?? []) if ((mid && m.id === mid) || (!mid && tid && t.thread_id === tid)) m.unread = false;
      t.unread_count = (t.messages ?? []).filter((m) => m.unread).length;
    }
    state.smsThreads.total_unread = state.smsThreads.threads.reduce((s, t) => s + Number(t.unread_count ?? 0), 0);
    return state.smsThreads;
  },
  "DELETE /api/sms": ({ parsedUrl, state }) => {
    const threadId = parsedUrl.searchParams.get("thread_id");
    const msgId = parsedUrl.searchParams.get("message_id");
    let deleted = 0;
    state.smsThreads.threads = state.smsThreads.threads
      .filter((t) => {
        if (threadId && t.thread_id === threadId) { deleted += Array.isArray(t.messages) ? t.messages.length : 1; return false; }
        return true;
      })
      .map((t) => {
        if (!msgId || !Array.isArray(t.messages)) return t;
        const next = t.messages.filter((m) => m.id !== msgId);
        deleted += t.messages.length - next.length;
        return { ...t, messages: next };
      })
      .filter((t) => Array.isArray(t.messages) && t.messages.length > 0);
    return { deleted_count: Math.max(1, deleted) };
  },
  "POST /api/services/sms-forwarding/test": ({ body }) => ({ ok: true, sink: body.sink ?? "bark", status_code: 200, message: "Demo forwarding test delivered." }),
  "PUT /api/wifi/softap": ({ body, state }) => {
    const ex = state.softAp ?? {};
    const sec = body.security_type ?? ex.security_type ?? "wpa2";
    const rawPass = typeof body.passphrase === "string" ? body.passphrase : "";
    const pass = sec === "open" ? "" : rawPass.length > 0 ? rawPass : String(ex.passphrase ?? "");
    const masked = pass.length >= 6 ? `${pass.slice(0, 3)}••••••••${pass.slice(-2)}` : "••••••••";
    const txSup = Boolean(ex.tx_power_supported);
    const txPower = txSup ? (body.tx_power ?? ex.tx_power ?? "normal") : (ex.tx_power ?? "normal");
    const dbmMap = { low: 15, normal: 18, max: 20 };
    state.softAp = {
      enabled: body.enabled ?? true, ssid: String(body.ssid ?? ex.ssid ?? ""), passphrase: pass,
      passphrase_masked: sec === "open" || !pass ? "" : rawPass ? masked : (ex.passphrase_masked ?? masked),
      band: body.band ?? ex.band ?? "5ghz", channel: body.channel ?? ex.channel ?? 149,
      hidden: Boolean(body.hidden), max_clients: body.max_clients ?? ex.max_clients ?? 16,
      security_type: sec, ap_isolate: body.ap_isolate ?? ex.ap_isolate ?? false,
      auto_shutdown_minutes: body.auto_shutdown_minutes ?? ex.auto_shutdown_minutes ?? 0,
      tx_power: txPower, tx_power_supported: txSup,
      tx_power_dbm: txSup ? (dbmMap[txPower] ?? ex.tx_power_dbm ?? null) : (ex.tx_power_dbm ?? null),
      channel_width: body.channel_width ?? ex.channel_width ?? "auto",
      hw_mode: body.hw_mode ?? ex.hw_mode ?? "auto",
      country_code: typeof body.country_code === "string" ? body.country_code.trim() || null : (ex.country_code ?? null),
      bandwidth_80mhz: typeof body.bandwidth_80mhz === "boolean" ? body.bandwidth_80mhz : (ex.bandwidth_80mhz ?? null),
      auto_country: typeof body.auto_country === "boolean" ? body.auto_country : (ex.auto_country ?? null),
    };
    return state.softAp;
  },
};

export function handleCoreMutationDemoRoute(method, urlPath, parsedUrl, body, state, res, sendJson) {
  const ctx = {
    body, state, parsedUrl, res, sendJson,
    ok: (p, s = 200) => sendOk(sendJson, res, p, s),
    bad: (m) => badReq(sendJson, res, m),
  };
  if (dispatch(CORE_MUTATIONS, method, urlPath, ctx)) return true;

  const delTok = method === "DELETE" && urlPath.match(/^\/api\/auth\/tokens\/([^/]+)$/);
  if (delTok) {
    const id = decodeURIComponent(delTok[1]);
    const prev = state.authTokens.tokens ?? [];
    const next = prev.filter((t) => t.id !== id);
    if (next.length === prev.length) return notFound(sendJson, res, "Token not found");
    state.authTokens.tokens = next;
    return sendOk(sendJson, res, { id, revoked: true });
  }
  const esimAction = method === "POST" && urlPath.match(/^\/api\/esim\/profiles\/([^/]+)\/(enable|disable)$/);
  if (esimAction) {
    const iccid = decodeURIComponent(esimAction[1]);
    if (esimAction[2] === "enable") {
      state.euicc.active_iccid = iccid;
      state.euicc.profiles = state.euicc.profiles.map((p) => ({ ...p, state: p.iccid === iccid ? "enabled" : "disabled" }));
      return sendOk(sendJson, res, { ok: true, iccid, refresh_required: true, message: "Profile enabled on Slot 1." });
    }
    const target = state.euicc.profiles.find((p) => p.iccid === iccid);
    if (!target) return notFound(sendJson, res, "Profile not found");
    target.state = "disabled";
    if (state.euicc.active_iccid === iccid) state.euicc.active_iccid = null;
    return sendOk(sendJson, res, { ok: true, iccid, refresh_required: true, message: "Profile disabled on Slot 1." });
  }
  const esimProf = urlPath.match(/^\/api\/esim\/profiles\/([^/]+)$/);
  if (esimProf) {
    const iccid = decodeURIComponent(esimProf[1]);
    if (method === "DELETE") {
      state.euicc.profiles = state.euicc.profiles.filter((p) => p.iccid !== iccid);
      return sendOk(sendJson, res, { ok: true, iccid, refresh_required: true, message: "Profile deleted from Slot 1." });
    }
    if (method === "PATCH") {
      const target = state.euicc.profiles.find((p) => p.iccid === iccid);
      if (!target) return notFound(sendJson, res, "Profile not found");
      target.nickname = body.nickname || null;
      return sendOk(sendJson, res, target);
    }
  }
  const apnDel = method === "DELETE" && urlPath.match(/^\/api\/modem\/apns\/(\d+)$/);
  if (apnDel) {
    const id = Number.parseInt(apnDel[1], 10);
    const prev = state.apns.apns;
    const removed = prev.find((a) => a.id === id);
    if (!removed) return notFound(sendJson, res, "APN profile not found");
    state.apns.apns = prev.filter((a) => a.id !== id);
    if (removed.active && state.apns.apns.length > 0) state.apns.apns[0] = { ...state.apns.apns[0], active: true };
    return sendOk(sendJson, res, state.apns);
  }
  const blockMatch = method === "POST" && urlPath.match(/^\/api\/clients\/([^/]+)\/block$/);
  if (blockMatch) {
    const id = decodeURIComponent(blockMatch[1]);
    const target = state.clients.clients.find((c) => c.id === id) ?? state.clients.clients[0];
    target.blocked = Boolean(body.blocked);
    state.clients.blocked_count = state.clients.clients.filter((c) => c.blocked).length;
    return sendOk(sendJson, res, target);
  }
  const clientPatch = method === "PATCH" && urlPath.match(/^\/api\/clients\/([^/]+)$/);
  if (clientPatch) {
    const id = decodeURIComponent(clientPatch[1]);
    const target = state.clients.clients.find((c) => c.id === id);
    if (!target) return notFound(sendJson, res, "Client not found");
    if (body.reset) {
      target.name = target.hostname ?? target.name;
      target.custom_name = false;
      target.rate_limit_mbps = null;
    } else {
      if (typeof body.name === "string" && body.name.trim()) { target.name = body.name.trim(); target.custom_name = true; }
      if (typeof body.category === "string") target.category = body.category;
      if (typeof body.icon === "string") target.icon = body.icon;
      if ("rate_limit_mbps" in body) {
        const l = body.rate_limit_mbps;
        target.rate_limit_mbps = typeof l === "number" && l >= 1 && l <= 1000 ? Math.round(l) : null;
      }
    }
    return sendOk(sendJson, res, target);
  }
  return false;
}
