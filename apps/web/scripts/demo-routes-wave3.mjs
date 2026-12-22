import { badReq, clamp, clampInt, cleanStrings, dispatch, notFound, nowIso, sendOk, slugify, str } from "./demo-helpers.mjs";

const RAW_ICCID_OR_EID_RE = /^\d{15,}$/;
const ALL_ALERT_KINDS = new Set(["wan_failover", "sim_auto_switch", "quota_warn", "quota_cap", "thermal_throttle", "low_battery", "captive_portal", "unknown_client"]);
const ALL_SINKS = new Set(["bark", "ntfy", "webhook", "smtp", "sms_to_sms", "apns", "web_push"]);

function buildDemoHistoryBuckets(windowName) {
  const is7d = windowName === "7d";
  const count = is7d ? 48 : 36;
  const bucketSeconds = is7d ? 3600 : 300;
  const now = Date.now();
  const markers = new Map([[Math.floor(count * 0.25), "WAN failover -> 5G"], [Math.floor(count * 0.6), "CA shift n78+n41"], [Math.floor(count * 0.85), "Profile: Hotel"]]);
  const buckets = Array.from({ length: count }, (_, i) => {
    const wave = Math.sin((i / count) * Math.PI * 3);
    return {
      timestamp: new Date(now - (count - 1 - i) * bucketSeconds * 1000).toISOString(),
      bucket_seconds: bucketSeconds, sample_count: is7d ? 120 : 15,
      rsrp: Number((-87 + wave * 6).toFixed(1)), sinr: Number((17.5 + wave * 4.2).toFixed(1)),
      rf_score: clampInt(82 + wave * 11, 35, 99, 82), ca_bandwidth_mhz: i % 5 === 0 ? 100 : 160,
      rtt_ms: Number((22 + Math.abs(wave) * 18).toFixed(1)),
      loss_pct: i === Math.floor(count * 0.25) ? 4.5 : Number((Math.max(0, wave) * 1.2).toFixed(1)),
      dl_mbps: Number((145 + wave * 35).toFixed(1)), ul_mbps: Number((38 + wave * 9).toFixed(1)),
      event_marker: markers.get(i) ?? null,
    };
  });
  return { capacity: is7d ? 168 : 288, samples: [], window: windowName, buckets };
}

export function initWave3State(state) {
  const srcDefaults = { cellular: [28, 0.0], wifi: [19, 0.5], ethernet: [null, 0.0] };
  for (const [k, [rtt, loss]] of Object.entries(srcDefaults)) {
    const s = state.wan?.sources?.[k];
    if (s) { s.rolling_rtt_ms ??= rtt; s.probe_loss_pct ??= loss; s.quality_degraded ??= false; }
  }
  if (state.wan?.probe) {
    state.wan.probe.max_rtt_ms ??= 300;
    state.wan.probe.max_loss_pct ??= 15;
    state.wan.probe.quality_degrade_enabled ??= true;
  }
  for (const p of state.wanWifiProfiles?.profiles ?? []) {
    if (typeof p.auto_randomize_mac !== "boolean") p.auto_randomize_mac = false;
  }
  if (state.scheduler && !Array.isArray(state.scheduler.rules)) {
    state.scheduler.rules = [{
      id: "rule_demo_night_cap", name: "Night Battery Cap", enabled: true, days_of_week: [0, 1, 2, 3, 4, 5, 6],
      hour: 23, minute: 30, action: "desk_cap", enabled_state: null, desk_cap_soc: 60, last_run_at: null,
    }];
  }
  state.pushVapidKey ??= { public_key: "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8", subject: "mailto:openlinklan@localhost", subscription_count: 1 };
  state.pushSubscriptions ??= { vapid_public_key: state.pushVapidKey.public_key, subscriptions: [] };
  if (state.smsForwarding?.sinks) {
    state.smsForwarding.sinks.web_push = {
      enabled: Boolean(state.smsForwarding.sinks.web_push?.enabled),
      subscription_count: state.pushSubscriptions.subscriptions.length,
    };
  }
}

const WAVE3_ROUTES = {
  "GET /api/esim/auto-policy": ({ state }) => state.esimAutoPolicy,
  "PUT /api/esim/auto-policy": ({ body, state }) => {
    const p = state.esimAutoPolicy.config;
    state.esimAutoPolicy.config = {
      enabled: Boolean(body.enabled), failover_on_dead_wan: Boolean(body.failover_on_dead_wan),
      failover_on_quota_pct: body.failover_on_quota_pct == null ? null : clampInt(body.failover_on_quota_pct, 50, 100, 95),
      failover_on_poor_rf: Boolean(body.failover_on_poor_rf),
      poor_rf_rsrp_dbm: clamp(body.poor_rf_rsrp_dbm, -135, -95, p.poor_rf_rsrp_dbm),
      poor_rf_sinr_db: clamp(body.poor_rf_sinr_db, -15, 5, p.poor_rf_sinr_db),
      poor_rf_dwell_s: clampInt(body.poor_rf_dwell_s, 60, 3600, p.poor_rf_dwell_s),
      country_mcc_auto_switch: Boolean(body.country_mcc_auto_switch),
      country_mcc_dwell_s: clampInt(body.country_mcc_dwell_s, 600, 1800, p.country_mcc_dwell_s),
      roaming_guard_enabled: Boolean(body.roaming_guard_enabled),
      dwell_s: clampInt(body.dwell_s, 300, 7200, p.dwell_s),
      max_switches_per_hour: clampInt(body.max_switches_per_hour, 1, 2, p.max_switches_per_hour),
    };
    return state.esimAutoPolicy;
  },
  "GET /api/esim/metadata": ({ state }) => state.esimMetadata,
  "POST /api/wan/wifi/clone-client-mac": ({ body, state, nf }) => {
    const clientId = str(body.client_id);
    const client = (state.clients?.clients ?? []).find((c) => c.id === clientId);
    if (!client) { nf(`Connected client '${clientId}' not found`); return; }
    const suffix = Math.abs(Array.from(client.id).reduce((acc, ch) => (acc * 31 + ch.charCodeAt(0)) & 0xff, 0x2a)).toString(16).padStart(2, "0");
    state.wan.wifi.mac_clone = `02:00:00:00:00:${suffix}`;
    state.wan.updated_at = nowIso();
    return state.wan;
  },
  "GET /api/config/profiles": ({ state }) => state.configProfiles,
  "POST /api/config/profiles": ({ body, state, bad }) => {
    const name = str(body.name);
    if (!name || name.length > 48) { bad("profile name must be 1..=48 characters"); return; }
    const id = slugify(name.replace(/_/g, "-"), "profile");
    const now = nowIso();
    const snapshot = body.snapshot ?? {
      device_name: state.status?.device_name ?? "LA7-5G", wan_mode: state.wan?.mode ?? "auto_failover",
      wan_priority: state.wan?.priority ?? ["cellular", "ethernet", "wifi"], ethernet_role: state.wan?.ethernet?.role ?? "wan",
      quiet_ap_on_rndis: Boolean(state.wan?.ethernet?.quiet_ap), auto_join_saved_wifi: Boolean(state.wan?.wifi?.auto_join_saved),
      doh_enabled: Boolean(state.doh?.enabled), doh_provider: state.doh?.provider ?? "cloudflare",
      adblock_enabled: Boolean(state.adblock?.enabled), tailscale_enabled: Boolean(state.tailscale?.enabled),
      power_profile: state.thermalGovernor?.configured_profile ?? "auto", enable_sc: Boolean(state.charging?.enable_sc),
      sc_tuisoc: state.charging?.sc_tuisoc ?? 80, sc_ibat_limit: state.charging?.sc_ibat_limit ?? 2000,
      desk_preset: state.charging?.desk_preset ?? "daily_80", lcd_otp_overlay: Boolean(state.lcd?.otp_overlay_enabled),
      lcd_stealth: Boolean(state.lcd?.stealth), lcd_brightness: state.lcd?.brightness ?? 102,
      lcd_screen_timeout_s: state.lcd?.screen_timeout_s ?? 60, nightly_reboot_enabled: Boolean(state.scheduler?.nightly_reboot_enabled),
      nightly_reboot_time: state.scheduler?.nightly_reboot_time ?? "04:00", timezone: state.scheduler?.timezone ?? "UTC",
      alerts: state.routerAlerts?.config ?? null,
    };
    const existing = (state.configProfiles.profiles ?? []).find((p) => p.id === id);
    const saved = { id, name, created_at: existing?.created_at ?? now, updated_at: now, snapshot };
    state.configProfiles.profiles = existing ? state.configProfiles.profiles.map((p) => (p.id === id ? saved : p)) : [...(state.configProfiles.profiles ?? []), saved];
    return saved;
  },
  "GET /api/config/backup": ({ state }) => ({
    schema_version: 1, exported_at: nowIso(), device_name: state.status?.device_name ?? "LA7-5G",
    snapshot: state.configProfiles.profiles?.[0]?.snapshot ?? {}, profiles: state.configProfiles.profiles ?? [],
  }),
  "POST /api/config/restore": ({ body, state, bad }) => {
    const backup = body.backup;
    if (!backup || backup.schema_version !== 1) { bad("unsupported backup schema_version"); return; }
    let importedProfiles = 0;
    if (body.import_profiles !== false && Array.isArray(backup.profiles)) {
      for (const p of backup.profiles) {
        if (!p?.id || !p?.name) continue;
        const exists = state.configProfiles.profiles.some((e) => e.id === p.id);
        state.configProfiles.profiles = exists ? state.configProfiles.profiles.map((e) => (e.id === p.id ? p : e)) : [...state.configProfiles.profiles, p];
        importedProfiles += 1;
      }
    }
    const applied = [];
    if (body.restore_settings !== false && backup.snapshot) { applied.push("device_config"); state.configProfiles.last_restored_at = nowIso(); }
    return { ok: true, profile_id: null, applied_sections: applied, imported_profiles: importedProfiles, state: state.configProfiles };
  },
  "GET /api/services/alerts": ({ state }) => state.routerAlerts,
  "PUT /api/services/alerts": ({ body, state }) => {
    const prev = state.routerAlerts.config;
    state.routerAlerts.config = {
      enabled: Boolean(body.enabled),
      cooldown_s: clampInt(body.cooldown_s, 10, 86400, 300),
      low_battery_pct: clampInt(body.low_battery_pct, 5, 50, 15),
      quota_warn_pct: clampInt(body.quota_warn_pct, 50, 99, 80),
      enabled_events: Array.isArray(body.enabled_events) ? [...new Set(body.enabled_events.filter((k) => ALL_ALERT_KINDS.has(k)))] : prev.enabled_events,
      sinks: Array.isArray(body.sinks) ? [...new Set(body.sinks.filter((s) => ALL_SINKS.has(s)))] : prev.sinks,
    };
    return state.routerAlerts;
  },
  "POST /api/services/alerts/test": ({ body, state }) => {
    const kind = ALL_ALERT_KINDS.has(body.kind) ? body.kind : "wan_failover";
    const sinks = body.sink && ALL_SINKS.has(body.sink) ? [body.sink] : state.routerAlerts.config.sinks.length > 0 ? [...state.routerAlerts.config.sinks] : ["ntfy"];
    const ev = { id: `alert-test-${Date.now()}`, kind, severity: "info", title: `Test Alert (${kind})`, message: "Synthetic router alert dispatched in demo mode.", timestamp: nowIso(), dispatched_sinks: sinks, queued_retries: 0 };
    state.routerAlerts.recent_alerts = [ev, ...(state.routerAlerts.recent_alerts ?? [])].slice(0, 20);
    return { ok: true, kind, dispatched_sinks: sinks, message: `Dispatched test alert to ${sinks.join(", ")}.` };
  },
  "GET /api/services/push/vapid-key": ({ state }) => ({ ...state.pushVapidKey, subscription_count: state.pushSubscriptions?.subscriptions?.length ?? 0 }),
  "GET /api/services/push/subscriptions": ({ state }) => state.pushSubscriptions,
  "POST /api/services/push/subscriptions": ({ body, state, bad }) => {
    const endpoint = str(body.endpoint);
    if (!endpoint || !str(body.keys?.p256dh) || !str(body.keys?.auth)) { bad("endpoint and keys (p256dh, auth) are required"); return; }
    let endpointHost = "";
    try { endpointHost = new URL(endpoint).host; } catch { bad("endpoint must be a valid URL"); return; }
    const summary = { id: `wp_${Date.now().toString(36)}`, label: str(body.label) || "Browser Subscription", endpoint_host: endpointHost, created_at: nowIso(), last_success_at: null, last_error: null };
    state.pushSubscriptions.subscriptions = [summary, ...(state.pushSubscriptions.subscriptions ?? []).filter((s) => s.id !== summary.id)];
    if (state.smsForwarding?.sinks?.web_push) state.smsForwarding.sinks.web_push.subscription_count = state.pushSubscriptions.subscriptions.length;
    return summary;
  },
  "PUT /api/services/sms-forwarding": ({ body, state }) => {
    const cfg = state.smsForwarding;
    const setBool = (obj, k, bk) => { if (typeof body[bk] === "boolean") obj[k] = body[bk]; };
    const setProp = (obj, k, bk) => { if (bk in body) obj[k] = body[bk]; };
    const setSecret = (obj, k, bk) => { if (typeof body[bk] === "string" && body[bk].trim()) obj[k] = true; };
    setBool(cfg, "enabled", "enabled"); setBool(cfg, "extract_otp", "extract_otp");
    setBool(cfg.sinks.bark, "enabled", "bark_enabled"); setProp(cfg.sinks.bark, "server_url", "bark_url");
    setSecret(cfg.sinks.bark, "e2e_configured", "bark_key"); setBool(cfg.sinks.bark, "time_sensitive", "bark_time_sensitive");
    setBool(cfg.sinks.ntfy, "enabled", "ntfy_enabled"); setProp(cfg.sinks.ntfy, "topic_url", "ntfy_topic_url");
    setSecret(cfg.sinks.ntfy, "auth_configured", "ntfy_token");
    setBool(cfg.sinks.webhook, "enabled", "webhook_enabled"); setProp(cfg.sinks.webhook, "url", "webhook_url");
    setSecret(cfg.sinks.webhook, "hmac_configured", "webhook_hmac_secret");
    setBool(cfg.sinks.smtp, "enabled", "smtp_enabled"); setProp(cfg.sinks.smtp, "host", "smtp_host");
    setProp(cfg.sinks.smtp, "port", "smtp_port"); setProp(cfg.sinks.smtp, "recipient", "smtp_recipient");
    setSecret(cfg.sinks.smtp, "auth_configured", "smtp_password");
    setBool(cfg.sinks.sms_to_sms, "enabled", "sms_to_sms_enabled");
    const allow = cleanStrings(body.sms_to_sms_allowlist);
    if (allow !== null) cfg.sinks.sms_to_sms.allowlist = allow;
    setBool(cfg.sinks.apns, "enabled", "apns_enabled"); setBool(cfg.sinks.apns, "paid_team_opted_in", "apns_paid_team_opted_in");
    if (typeof body.web_push_enabled === "boolean") {
      cfg.sinks.web_push = { enabled: body.web_push_enabled, subscription_count: state.pushSubscriptions?.subscriptions?.length ?? 0 };
    }
    return cfg;
  },
  "POST /api/diagnostics/speedtest": ({ body, state }) => ({
    ...state.speedtest,
    target: typeof body.target_url === "string" && body.target_url.trim() ? body.target_url.trim() : state.speedtest.target,
    duration_ms: Math.round(clamp(body.duration_s ?? 6, 3, 15, 6) * 350),
    timestamp: nowIso(),
  }),
};

export function handleWave3DemoRoute(method, urlPath, parsedUrl, body, state, res, sendJson) {
  if (method === "GET" && urlPath === "/api/telemetry/history") {
    const win = parsedUrl.searchParams.get("window");
    if (win === "24h" || win === "7d") return sendOk(sendJson, res, buildDemoHistoryBuckets(win));
    return false;
  }
  const ctx = {
    body, state,
    ok: (p, s = 200) => sendOk(sendJson, res, p, s),
    bad: (m) => badReq(sendJson, res, m),
    nf: (m) => notFound(sendJson, res, m),
  };
  if (dispatch(WAVE3_ROUTES, method, urlPath, ctx)) return true;

  const metaMatch = urlPath.match(/^\/api\/esim\/metadata\/([^/]+)$/);
  if (metaMatch) {
    const profileKey = decodeURIComponent(metaMatch[1]).trim();
    if (!profileKey || profileKey.length > 64 || RAW_ICCID_OR_EID_RE.test(profileKey)) {
      return badReq(sendJson, res, "profile_key must be an opaque non-ICCID identifier");
    }
    if (method === "PUT") {
      const label = str(body.label);
      if (!label) return badReq(sendJson, res, "label is required");
      const ex = (state.esimMetadata.profiles ?? []).find((p) => p.profile_key === profileKey);
      const next = {
        profile_key: profileKey, label, carrier: str(body.carrier) || null, country_mcc: str(body.country_mcc) || null,
        roaming_allowed: Boolean(body.roaming_allowed ?? ex?.roaming_allowed ?? false),
        monthly_quota_mb: typeof body.monthly_quota_mb === "number" && body.monthly_quota_mb > 0 ? Math.round(body.monthly_quota_mb) : null,
        billing_day: typeof body.billing_day === "number" ? clampInt(body.billing_day, 1, 28, 1) : null,
        expires_at: str(body.expires_at) || null, priority: clampInt(body.priority ?? ex?.priority ?? 100, 1, 1000, 100),
        bound_apn: str(body.bound_apn) || null, slot: body.slot === 0 ? 0 : 1,
        used_mb: Math.max(0, Math.round(Number(body.used_mb ?? ex?.used_mb ?? 0) || 0)), updated_at: nowIso(),
      };
      state.esimMetadata.profiles = ex ? state.esimMetadata.profiles.map((p) => (p.profile_key === profileKey ? next : p)) : [...(state.esimMetadata.profiles ?? []), next];
      return sendOk(sendJson, res, next);
    }
    if (method === "DELETE") {
      state.esimMetadata.profiles = (state.esimMetadata.profiles ?? []).filter((p) => p.profile_key !== profileKey);
      return sendOk(sendJson, res, state.esimMetadata);
    }
  }
  const profRestore = method === "POST" && urlPath.match(/^\/api\/config\/profiles\/([^/]+)\/restore$/);
  if (profRestore) {
    const id = decodeURIComponent(profRestore[1]).toLowerCase();
    const profile = (state.configProfiles.profiles ?? []).find((p) => p.id === id);
    if (!profile) return notFound(sendJson, res, `Profile '${id}' not found`);
    const s = profile.snapshot ?? {};
    const applied = [];
    if (s.wan_mode) { state.wan.mode = s.wan_mode; applied.push("wan_policy"); }
    if (typeof s.adblock_enabled === "boolean" && state.adblock) { state.adblock.enabled = s.adblock_enabled; applied.push("adblock"); }
    if (s.power_profile && state.thermalGovernor) {
      state.thermalGovernor.configured_profile = s.power_profile;
      state.thermalGovernor.effective_profile = s.power_profile === "auto" ? "performance" : s.power_profile;
      applied.push("power_profile");
    }
    if (typeof s.sc_tuisoc === "number" && state.charging) {
      state.charging.sc_tuisoc = s.sc_tuisoc;
      if (typeof s.enable_sc === "boolean") state.charging.enable_sc = s.enable_sc;
      applied.push("charging");
    }
    if (typeof s.lcd_stealth === "boolean" && state.lcd) { state.lcd.stealth = s.lcd_stealth; applied.push("lcd"); }
    Object.assign(state.configProfiles, { active_profile_id: profile.id, last_restored_at: nowIso() });
    return sendOk(sendJson, res, { ok: true, profile_id: profile.id, applied_sections: applied, imported_profiles: 0, state: state.configProfiles });
  }
  const profDel = method === "DELETE" && urlPath.match(/^\/api\/config\/profiles\/([^/]+)$/);
  if (profDel) {
    const id = decodeURIComponent(profDel[1]).toLowerCase();
    const prev = state.configProfiles.profiles ?? [];
    const next = prev.filter((p) => p.id !== id);
    if (next.length === prev.length) return notFound(sendJson, res, `Profile '${id}' not found`);
    state.configProfiles.profiles = next;
    if (state.configProfiles.active_profile_id === id) state.configProfiles.active_profile_id = null;
    return sendOk(sendJson, res, state.configProfiles);
  }
  const pushDel = method === "DELETE" && urlPath.match(/^\/api\/services\/push\/subscriptions\/([^/]+)$/);
  if (pushDel) {
    const id = decodeURIComponent(pushDel[1]);
    const prev = state.pushSubscriptions.subscriptions ?? [];
    const next = prev.filter((s) => s.id !== id);
    if (next.length === prev.length) return notFound(sendJson, res, `Push subscription '${id}' not found`);
    state.pushSubscriptions.subscriptions = next;
    if (state.smsForwarding?.sinks?.web_push) state.smsForwarding.sinks.web_push.subscription_count = next.length;
    return sendOk(sendJson, res, { deleted: true, remaining: next.length });
  }
  return false;
}
