import { badReq, clampInt, cleanStrings, conflict, dispatch, notFound, nowIso, sendOk, str } from "./demo-helpers.mjs";
import { applyDeskPresetToCharging } from "./demo-routes-wave2.mjs";

export function syncStatusWithWan(state) {
  const wan = state.wan;
  Object.assign(state.status, {
    active_wan: wan.active_wan,
    wan_failover_active: wan.failover_active,
    captive_portal_active: wan.captive_portal.state !== "clear",
    ethernet_role: wan.ethernet.role,
    wifi_wan_ssid: wan.wifi.connected_ssid,
    wan_ip: wan.active_wan === "none" ? null : (wan.sources[wan.active_wan]?.ip ?? state.status.wan_ip),
  });
}

function parseStrictIpv4(raw) {
  const parts = String(raw).split(".");
  if (parts.length !== 4) return null;
  const nums = [];
  for (const p of parts) {
    if (!/^\d{1,3}$/.test(p) || (p.length > 1 && p.startsWith("0"))) return null;
    const n = Number(p);
    if (!Number.isInteger(n) || n < 0 || n > 255) return null;
    nums.push(n);
  }
  const [a, b, c, d] = nums;
  if (a === 0 || a === 127 || (a >= 224 && a <= 239) || (a === 255 && b === 255 && c === 255 && d === 255)) return null;
  return (((a << 24) >>> 0) + (b << 16) + (c << 8) + d) >>> 0;
}

function validateDemoProbe(probe) {
  if (!probe || typeof probe !== "object") return { ok: false, message: "probe must be an object" };
  const targets = Array.isArray(probe.targets) ? probe.targets.map((t) => String(t).trim()) : [];
  if (targets.length < 1 || targets.length > 5) return { ok: false, message: "probe.targets must contain 1..=5 IPv4 ip:port entries" };
  for (const t of targets) {
    const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3}):(\d{1,5})$/.exec(t);
    if (!m) return { ok: false, message: `invalid IPv4 probe target '${t}'; expected ip:port` };
    for (let i = 1; i <= 4; i += 1) {
      if ((m[i].length > 1 && m[i].startsWith("0")) || Number(m[i]) > 255) return { ok: false, message: `invalid IPv4 probe target '${t}'` };
    }
    const port = Number(m[5]);
    if ((m[5].length > 1 && m[5].startsWith("0")) || port < 1 || port > 65535) return { ok: false, message: `probe target '${t}' must specify a valid port (1..=65535)` };
  }
  const maxRtt = probe.max_rtt_ms ?? 300;
  const maxLoss = probe.max_loss_pct ?? 15;
  const checks = [
    ["interval_s", probe.interval_s, 5, 300], ["timeout_ms", probe.timeout_ms, 500, 10000],
    ["fail_threshold", probe.fail_threshold, 1, 10], ["recover_threshold", probe.recover_threshold, 1, 10],
    ["max_rtt_ms", maxRtt, 50, 5000], ["max_loss_pct", maxLoss, 1, 100],
  ];
  for (const [k, v, min, max] of checks) {
    if (!Number.isInteger(v) || v < min || v > max) return { ok: false, message: `probe.${k} must be ${min}..=${max}` };
  }
  return {
    ok: true,
    value: {
      targets, interval_s: probe.interval_s, timeout_ms: probe.timeout_ms,
      fail_threshold: probe.fail_threshold, recover_threshold: probe.recover_threshold,
      max_rtt_ms: maxRtt, max_loss_pct: maxLoss, quality_degrade_enabled: Boolean(probe.quality_degrade_enabled ?? true),
    },
  };
}

function validateDemoEthIp(body) {
  const mode = body?.mode === "static" ? "static" : body?.mode === "dhcp" ? "dhcp" : null;
  if (!mode) return { ok: false, message: "mode must be dhcp or static" };
  if (mode === "dhcp") return { ok: true, value: { mode: "dhcp", ipv4_cidr: null, gateway: null, dns_servers: [], domains: null } };
  const [ipStr = "", prefStr = ""] = str(body.ipv4_cidr).split("/");
  const ipInt = parseStrictIpv4(ipStr.trim());
  const prefix = Number(prefStr.trim());
  if (!ipStr || !prefStr || ipInt === null || !Number.isInteger(prefix) || prefix < 1 || prefix > 30) {
    return { ok: false, message: "invalid unicast IPv4 CIDR (prefix 1..=30)" };
  }
  const mask = (0xffffffff << (32 - prefix)) >>> 0;
  const host = (ipInt & ~mask) >>> 0;
  if (host === 0 || host === (~mask >>> 0)) return { ok: false, message: "ipv4_cidr cannot be network or broadcast address" };
  const gw = str(body.gateway);
  if (parseStrictIpv4(gw) === null) return { ok: false, message: "gateway must be a valid unicast IPv4 address" };
  const dns = cleanStrings(body.dns_servers) ?? [];
  if (dns.length < 1 || dns.length > 4 || dns.some((d) => parseStrictIpv4(d) === null)) {
    return { ok: false, message: "dns_servers must contain 1..=4 unicast IPv4 addresses" };
  }
  const domainsRaw = typeof body.domains === "string" ? body.domains.trim() : "";
  if (domainsRaw.length > 253 || domainsRaw.includes(",")) return { ok: false, message: "invalid search domains" };
  return { ok: true, value: { mode: "static", ipv4_cidr: `${ipStr.trim()}/${prefix}`, gateway: gw, dns_servers: dns, domains: domainsRaw || null } };
}

function validateDemoMac(raw) {
  const t = str(raw);
  const sep = t.includes(":") !== t.includes("-") ? (t.includes(":") ? ":" : "-") : null;
  if (!sep) return null;
  const parts = t.split(sep);
  if (parts.length !== 6 || parts.some((p) => !/^[0-9a-fA-F]{2}$/.test(p))) return null;
  const norm = parts.map((p) => p.toLowerCase()).join(":");
  if (norm === "00:00:00:00:00:00" || norm === "ff:ff:ff:ff:ff:ff" || (Number.parseInt(parts[0], 16) & 1) !== 0) return null;
  return norm;
}

function recomputeDemoWan(state) {
  const wan = state.wan;
  const order = { cellular_only: ["cellular"], wifi_only: ["wifi"], ethernet_only: ["ethernet"] }[wan.mode] ?? wan.priority;
  const allowed = order.filter((k) => !(k === "ethernet" && wan.ethernet.role === "lan_tether") && Boolean(wan.sources[k]?.enabled && wan.sources[k]?.link_up));
  const active = allowed.find((k) => wan.sources[k].health === "healthy") ?? allowed.find((k) => wan.sources[k].health === "captive_portal") ?? allowed[0] ?? "none";
  Object.assign(wan, {
    active_wan: active,
    active_iface: active === "none" ? null : (wan.sources[active]?.iface ?? null),
    failover_active: wan.mode === "auto_failover" && active !== "none" && active !== order[0],
    updated_at: nowIso(),
  });
  syncStatusWithWan(state);
}

const syncScanSavedFlags = (state) => {
  const saved = new Set((state.wanWifiProfiles.profiles ?? []).map((p) => p.ssid));
  state.wanWifiScan.networks = (state.wanWifiScan.networks ?? []).map((n) => ({ ...n, saved: saved.has(n.ssid) }));
};

const updateTailscalePeers = (state) => {
  const ts = state.tailscale;
  const activeId = ts.enabled && ts.exit_node_enabled ? ts.exit_node_id : null;
  ts.peers = (ts.peers ?? []).map((p) => ({ ...p, is_exit_node: Boolean(activeId && (p.id === activeId || p.hostname === activeId)) }));
  ts.peers_online = ts.running ? ts.peers.filter((p) => p.online).length : 0;
};

const SYSTEM_ROUTES = {
  "PUT /api/services/tailscale": ({ body, state }) => {
    const ts = state.tailscale;
    ts.enabled = Boolean(body.enabled);
    ts.running = ts.enabled;
    ts.state = ts.enabled ? "running" : "stopped";
    ts.exit_node_enabled = Boolean(body.exit_node_enabled);
    ts.exit_node_id = ts.exit_node_enabled ? (body.exit_node_id ?? null) : null;
    if (Array.isArray(body.advertise_routes)) ts.advertise_routes = body.advertise_routes;
    if (typeof body.ipv6_leak_protection === "boolean") ts.ipv6_leak_protection = body.ipv6_leak_protection;
    if ("login_server" in body) ts.login_server = typeof body.login_server === "string" ? body.login_server.trim() || null : null;
    updateTailscalePeers(state);
    return ts;
  },
  "POST /api/services/tailscale/up": ({ state }) => {
    Object.assign(state.tailscale, { enabled: true, running: true, state: "running" });
    updateTailscalePeers(state);
    return state.tailscale;
  },
  "POST /api/services/tailscale/down": ({ state }) => {
    Object.assign(state.tailscale, { running: false, state: "stopped" });
    updateTailscalePeers(state);
    return state.tailscale;
  },
  "POST /api/services/tailscale/login": ({ body, state }) => {
    if ("login_server" in body) state.tailscale.login_server = typeof body.login_server === "string" ? body.login_server.trim() || null : null;
    const base = String(state.tailscale.login_server ?? "https://login.tailscale.com").replace(/\/+$/, "");
    return { auth_url: `${base}/a/example-demo-token`, qr_supported: true };
  },
  "PUT /api/services/doh": ({ body, state }) =>
    (state.doh = { ...state.doh, enabled: Boolean(body.enabled), provider: body.provider ?? "cloudflare", custom_url: body.custom_url ?? null, nextdns_profile_id: body.nextdns_profile_id ?? null }),
  "PUT /api/wan/policy": ({ body, state, bad, conf }) => {
    const valid = new Set(["ethernet", "wifi", "cellular"]);
    const pri = Array.isArray(body.priority) ? body.priority.map(String) : [];
    if (pri.length !== 3 || new Set(pri).size !== 3 || pri.some((p) => !valid.has(p))) { bad("priority must contain ethernet, wifi, and cellular once each"); return; }
    if (body.mode === "ethernet_only" && state.wan.ethernet.role === "lan_tether") { conf("Switch eth0 back to WAN In before setting Ethernet Only."); return; }
    if (body.probe != null) {
      const checked = validateDemoProbe(body.probe);
      if (!checked.ok) { bad(checked.message); return; }
      state.wan.probe = checked.value;
    }
    state.wan.mode = String(body.mode ?? state.wan.mode);
    state.wan.priority = pri;
    if (typeof body.auto_join_saved_wifi === "boolean") state.wan.auto_join_saved_wifi = body.auto_join_saved_wifi;
    recomputeDemoWan(state);
    return state.wan;
  },
  "POST /api/wan/wifi/scan": ({ state }) => {
    state.wan.wifi.radio_enabled = true;
    Object.assign(state.wanWifiScan, { radio_enabled: true, scanned_at: nowIso(), stale: false });
    syncScanSavedFlags(state);
    return state.wanWifiScan;
  },
  "POST /api/wan/wifi/connect": ({ body, state, bad }) => {
    const profiles = state.wanWifiProfiles.profiles ?? [];
    const profile = body.profile_id ? profiles.find((p) => p.id === body.profile_id) : null;
    const ssid = str(body.ssid ?? profile?.ssid);
    if (!ssid) { bad("ssid or profile_id is required"); return; }
    const scanMatch = (state.wanWifiScan.networks ?? []).find((n) => n.ssid === ssid);
    const band = String(scanMatch?.band ?? (body.prefer_opposite_band === false ? "5ghz" : "2.4ghz"));
    Object.assign(state.wan.wifi, {
      radio_enabled: true, connected_ssid: ssid, band,
      freq_mhz: scanMatch?.freq_mhz ?? (band === "5ghz" ? 5180 : 2437),
      rssi_dbm: scanMatch?.rssi_dbm ?? -60, link_speed_mbps: band === "5ghz" ? 866 : 286,
      score: 60, concurrency: band === "5ghz" ? "scc" : "dbdc", ap_drifted: band === "5ghz",
    });
    Object.assign(state.wan.sources.wifi, {
      health: "healthy", enabled: true, link_up: true, ip: "198.51.100.24",
      dns_count: 1, has_http_proxy: false, consecutive_fails: 0, last_probe_at: nowIso(), probe_rtt_ms: 21,
    });
    const isHidden = typeof body.hidden === "boolean" ? body.hidden : Boolean(profile?.hidden);
    const autoRand = typeof body.auto_randomize_mac === "boolean" ? body.auto_randomize_mac : Boolean(profile?.auto_randomize_mac);
    const idx = profiles.findIndex((p) => p.ssid === ssid);
    if (idx >= 0) {
      profiles[idx] = { ...profiles[idx], hidden: isHidden, auto_randomize_mac: autoRand, last_connected_at: nowIso(), ...(body.passphrase ? { psk_saved: true } : {}) };
      syncScanSavedFlags(state);
    } else if (body.save_profile !== false) {
      profiles.push({
        id: `wp_${Date.now()}`, ssid, security: body.security ?? scanMatch?.security ?? "wpa2",
        auto_join: true, priority: 50, prefer_opposite_band: body.prefer_opposite_band !== false,
        psk_saved: Boolean(body.passphrase), hidden: isHidden, auto_randomize_mac: autoRand, last_connected_at: nowIso(),
      });
      state.wanWifiProfiles.profiles = profiles;
      syncScanSavedFlags(state);
    }
    recomputeDemoWan(state);
    return state.wan;
  },
  "POST /api/wan/wifi/disconnect": ({ state }) => {
    Object.assign(state.wan.wifi, {
      radio_enabled: state.wan.mode !== "cellular_only" && state.wan.sources.cellular.health !== "healthy",
      connected_ssid: null, band: null, freq_mhz: null, rssi_dbm: null, link_speed_mbps: null, score: null, concurrency: "idle", ap_drifted: false,
    });
    Object.assign(state.wan.sources.wifi, { health: "link_down", link_up: false, ip: null, probe_rtt_ms: null });
    recomputeDemoWan(state);
    return state.wan;
  },
  "PUT /api/wan/ethernet/role": ({ body, state, bad, conf }) => {
    const role = body.role === "lan_tether" || body.role === "wan" ? body.role : null;
    if (!role) { bad("role must be wan or lan_tether"); return; }
    if (role === "lan_tether" && state.wan.mode === "ethernet_only") { conf("Switch WAN mode off Ethernet Only before enabling LAN Out."); return; }
    state.wan.ethernet.role = role;
    if (typeof body.quiet_ap === "boolean") state.wan.ethernet.quiet_ap = body.quiet_ap;
    state.wan.sources.ethernet.enabled = role === "wan";
    state.wan.sources.ethernet.health = role === "lan_tether" ? "disabled" : state.wan.ethernet.carrier ? "healthy" : "link_down";
    recomputeDemoWan(state);
    return state.wan;
  },
  "PUT /api/wan/ethernet/ip": ({ body, state, bad, conf }) => {
    if (state.wan.ethernet.role === "lan_tether") { conf("cannot configure Ethernet IP while role is lan_tether"); return; }
    const checked = validateDemoEthIp(body);
    if (!checked.ok) { bad(checked.message); return; }
    state.wan.ethernet.ip_config = checked.value;
    if (checked.value.mode === "static" && checked.value.ipv4_cidr) {
      state.wan.sources.ethernet.ip = checked.value.ipv4_cidr.split("/")[0];
      state.wan.sources.ethernet.dns_count = checked.value.dns_servers.length;
    } else if (state.wan.ethernet.carrier) {
      state.wan.sources.ethernet.ip = "192.0.2.40";
      state.wan.sources.ethernet.dns_count = 1;
    }
    state.wan.updated_at = nowIso();
    return state.wan;
  },
  "PUT /api/wan/mac": ({ body, state, bad }) => {
    const source = body?.source === "wifi" || body?.source === "ethernet" ? body.source : null;
    if (!source) { bad("source must be wifi or ethernet"); return; }
    const rawMac = typeof body?.mac === "string" ? body.mac.trim() : "";
    const nextMac = rawMac ? validateDemoMac(rawMac) : null;
    if (rawMac && !nextMac) { bad("mac must be a valid unicast MAC address"); return; }
    state.wan[source].mac_clone = nextMac;
    state.wan.updated_at = nowIso();
    return state.wan;
  },
  "POST /api/wan/captive-portal/assist": ({ body, state }) => {
    const enabled = Boolean(body.enabled);
    const ttl = clampInt(body.ttl_s ?? 180, 30, 600, 180);
    state.wan.captive_portal = enabled
      ? { ...state.wan.captive_portal, state: "assist_active", assist_remaining_s: ttl }
      : { ...state.wan.captive_portal, state: state.wan.captive_portal.portal_url ? "detected" : "clear", assist_remaining_s: 0 };
    recomputeDemoWan(state);
    return state.wan;
  },
  "PUT /api/power/charging": ({ body, state }) => {
    const c = state.charging;
    applyDeskPresetToCharging(state, body);
    if (typeof body.sc_ibat_limit === "number") c.sc_ibat_limit = body.sc_ibat_limit;
    c.charging_state = c.enable_sc && c.battery_pct >= c.sc_tuisoc ? "Capped" : "Charging";
    Object.assign(state.status, { enable_sc: c.enable_sc, sc_tuisoc: c.sc_tuisoc, charging_state: c.charging_state });
    return c;
  },
  "PUT /api/power/leds": ({ body, state }) => { state.leds.stealth_mode = Boolean(body.stealth_mode); return state.leds; },
  "PUT /api/lcd/settings": ({ body, state }) => (state.lcd = { ...state.lcd, ...body }),
  "PUT /api/system/debloat": ({ body, state }) => {
    const d = state.debloat;
    if (typeof body.tier1_enabled === "boolean") d.tier1_enabled = body.tier1_enabled;
    if (typeof body.tier2_enabled === "boolean") d.tier2_enabled = body.tier2_enabled;
    d.presets = d.presets.map((p) => ({ ...p, enabled: p.tier === 1 ? d.tier1_enabled : d.tier2_enabled }));
    d.targets = d.targets.map((t) =>
      body.target_id && t.id === body.target_id && typeof body.disabled === "boolean" ? { ...t, disabled: body.disabled }
      : t.tier === 1 && typeof body.tier1_enabled === "boolean" ? { ...t, disabled: body.tier1_enabled }
      : t.tier === 2 && typeof body.tier2_enabled === "boolean" ? { ...t, disabled: body.tier2_enabled }
      : t,
    );
    d.reclaimed_pss_mb = Number(d.targets.filter((t) => t.disabled).reduce((s, t) => s + Number(t.pss_mb ?? 0), 0).toFixed(1));
    return d;
  },
  "POST /api/ota/check": ({ body, state }) => {
    const channel = body.channel === "beta" || body.channel === "stable" ? body.channel : state.ota.channel;
    const version = channel === "beta" ? "1.1.0-beta.1" : "1.0.1";
    return {
      update_available: true, current_version: state.ota.current_version, current_build_seq: state.ota.current_build_seq,
      latest_manifest: {
        schema: 1, channel, version, build_seq: state.ota.current_build_seq + 1,
        min_compatible_version: "0.9.0", min_boot_stub_version: state.ota.min_boot_stub_version,
        binary_sha256: "a".repeat(64), binary_size: 4_820_416,
        download_url: `ota.example.test/${channel}/linklan-agent-${version}`, key_id: "ed25519-main-2026",
      },
      boot_stub_compatible: state.ota.boot_stub_version >= state.ota.min_boot_stub_version,
      message: `Update ${version} verified and ready to stage on inactive slot.`,
    };
  },
  "POST /api/ota/apply": ({ body, state }) =>
    (state.ota = {
      ...state.ota, channel: body.channel ?? state.ota.channel,
      trial_slot: state.ota.active_slot === "a" ? "b" : "a", pending_version: body.version ?? "1.0.1",
      trial_active: true, trial_attempts: 1, trial_seconds_remaining: 60, trial_status: "running",
    }),
  "POST /api/ota/rollback": ({ state, ok }) => {
    const prevSlot = state.ota.active_slot === "a" ? "b" : "a";
    const nextVersion = prevSlot === "a" ? state.ota.slot_a_version : state.ota.slot_b_version;
    state.ota = {
      ...state.ota, active_slot: prevSlot, trial_slot: null, trial_active: false, trial_seconds_remaining: 0,
      trial_status: "rolled_back", current_version: nextVersion, pending_version: null, last_rollback_reason: "manual_rollback",
    };
    Object.assign(state.status, { active_slot: prevSlot, version: nextVersion });
    ok(state.ota, 202);
  },
  "PUT /api/services/scheduler": ({ body, state }) =>
    (state.scheduler = {
      ...state.scheduler, nightly_reboot_enabled: Boolean(body.nightly_reboot_enabled),
      nightly_reboot_time: String(body.nightly_reboot_time ?? "04:00"),
      timezone: String(body.timezone ?? state.scheduler.timezone),
      ...(Array.isArray(body.rules) ? { rules: body.rules } : {}),
    }),
  "POST /api/telemetry/ingest": ({ body, state }) => ({
    enabled: Boolean(state.observability.enabled),
    accepted_spans: Array.isArray(body.spans) ? body.spans.length : 0,
    accepted_logs: Array.isArray(body.logs) ? body.logs.length : 0,
    dropped: 0,
  }),
  "PUT /api/settings/observability": ({ body, state }) =>
    (state.observability = {
      ...state.observability, enabled: Boolean(body.enabled), endpoint: body.endpoint ?? state.observability.endpoint,
      service_name: str(body.service_name, "linklan-agent") || "linklan-agent",
      traces_enabled: Boolean(body.traces_enabled), logs_enabled: Boolean(body.logs_enabled),
      metrics_enabled: Boolean(body.metrics_enabled), log_level: body.log_level ?? state.observability.log_level,
      metrics_interval_s: typeof body.metrics_interval_s === "number" ? clampInt(body.metrics_interval_s, 15, 3600, state.observability.metrics_interval_s) : state.observability.metrics_interval_s,
    }),
  "POST /api/settings/observability/test": ({ state }) => {
    Object.assign(state.observability, {
      exported_spans: (state.observability.exported_spans ?? 0) + 1,
      exported_logs: (state.observability.exported_logs ?? 0) + 1,
      last_export_ok_at: nowIso(), last_error: null,
    });
    return { ok: true, duration_ms: 42, trace_id: "0123456789abcdef0123456789abcdef", error: null };
  },
  "PUT /api/net/config": ({ body, state }) =>
    (state.netConfig = { ipv6_tether_enabled: Boolean(body.ipv6_tether_enabled), custom_dns_servers: (cleanStrings(body.custom_dns_servers) ?? []).slice(0, 4) }),
  "PUT /api/net/firewall": ({ body, state }) =>
    (state.userFirewall = {
      firewall_enabled: Boolean(body.firewall_enabled),
      ip_blocklist: cleanStrings(body.ip_blocklist) ?? [],
      port_forwards: Array.isArray(body.port_forwards) ? body.port_forwards : [],
      dmz_host: typeof body.dmz_host === "string" && body.dmz_host.trim() ? body.dmz_host.trim() : null,
    }),
  "PUT /api/system/device": ({ body, state, bad }) => {
    const name = str(body.device_name);
    const bytes = Buffer.byteLength(name, "utf8");
    if (bytes < 1 || bytes > 32) { bad("device_name must be 1 to 32 UTF-8 bytes"); return; }
    state.status.device_name = name;
    return { device_name: name };
  },
  "POST /api/system/reboot": () => ({ ok: true, delay_s: 2, message: "Demo reboot scheduled" }),
};

export function handleSystemDemoRoute(method, urlPath, body, state, res, sendJson) {
  const ctx = {
    body, state,
    ok: (p, s = 200) => sendOk(sendJson, res, p, s),
    bad: (m) => badReq(sendJson, res, m),
    conf: (m) => conflict(sendJson, res, m),
  };
  if (dispatch(SYSTEM_ROUTES, method, urlPath, ctx)) return true;

  const wanProfileMatch = method === "DELETE" && urlPath.match(/^\/api\/wan\/wifi\/profiles\/([^/]+)$/);
  if (wanProfileMatch) {
    const id = decodeURIComponent(wanProfileMatch[1]);
    const before = state.wanWifiProfiles.profiles.length;
    state.wanWifiProfiles.profiles = state.wanWifiProfiles.profiles.filter((p) => p.id !== id);
    if (state.wanWifiProfiles.profiles.length === before) return notFound(sendJson, res, "Wi-Fi profile not found");
    syncScanSavedFlags(state);
    return sendOk(sendJson, res, state.wanWifiProfiles);
  }
  return false;
}
