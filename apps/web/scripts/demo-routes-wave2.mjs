import { badReq, clampInt, cleanStrings, dispatch, notFound, nowIso, sendOk, slugify, str } from "./demo-helpers.mjs";

const DEFAULT_WG_PEER_PUBKEY = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";
const DESK_PRESET_SOC = { off: 100, desk_50: 50, desk_60: 60, daily_80: 80 };

function parseWireGuardConfText(conf) {
  const sec = { interface: {}, peer: {} };
  let cur = null;
  for (const raw of String(conf ?? "").split(/\r?\n/)) {
    const line = raw.replace(/[;#].*$/, "").trim();
    if (!line) continue;
    const m = line.match(/^\[([^\]]+)\]$/);
    if (m) { cur = m[1].trim().toLowerCase(); continue; }
    const eq = line.indexOf("=");
    if (eq > 0 && cur && sec[cur]) sec[cur][line.slice(0, eq).trim().toLowerCase()] = line.slice(eq + 1).trim();
  }
  const { interface: iface, peer } = sec;
  const endpoint = peer.endpoint ?? "";
  const address = (iface.address ?? "").split(",")[0]?.trim() ?? "";
  const peerPub = peer.publickey ?? "";
  const privKey = iface.privatekey ?? "";
  if (!endpoint || !address || !peerPub || !privKey) {
    return { ok: false, error: "WireGuard .conf must include PrivateKey, Address, Peer PublicKey, and Endpoint." };
  }
  const allowed = (peer.allowedips ?? "0.0.0.0/0").split(",").map((s) => s.trim()).filter(Boolean);
  const dns = (iface.dns ?? "").split(",").map((s) => s.trim()).filter(Boolean);
  const mtu = iface.mtu ? Number.parseInt(iface.mtu, 10) : 1420;
  const ka = peer.persistentkeepalive ? Number.parseInt(peer.persistentkeepalive, 10) : 25;
  return {
    ok: true,
    value: {
      endpoint, interface_address: address, peer_public_key: peerPub,
      has_private_key: true, has_preshared_key: Boolean(peer.presharedkey),
      allowed_ips: allowed.length > 0 ? allowed : ["0.0.0.0/0"], dns,
      mtu: Number.isInteger(mtu) && mtu >= 1280 && mtu <= 9000 ? mtu : 1420,
      persistent_keepalive: Number.isInteger(ka) && ka >= 0 ? ka : 25,
    },
  };
}

function buildProfilesResponse(state) {
  return {
    active_profile_id: state.activeWireGuardProfileId ?? null,
    kill_switch: Boolean(state.vpn?.kill_switch),
    profiles: (state.wireguardProfiles ?? []).map((p) => ({
      id: p.id, name: p.name, active: p.id === state.activeWireGuardProfileId,
      endpoint: p.endpoint, interface_address: p.interface_address, peer_public_key: p.peer_public_key,
      allowed_ips: [...p.allowed_ips], dns: [...(p.dns ?? [])], mtu: p.mtu ?? 1420,
      persistent_keepalive: p.persistent_keepalive ?? null,
      private_key_configured: Boolean(p.has_private_key), preshared_key_configured: Boolean(p.has_preshared_key),
    })),
  };
}

function applyActiveProfileToLegacyWg(state, p) {
  if (!p || !state.wireguard) return;
  state.activeWireGuardProfileId = p.id;
  Object.assign(state.wireguard, {
    endpoint: p.endpoint, interface_address: p.interface_address, peer_public_key: p.peer_public_key,
    allowed_ips: [...p.allowed_ips], mtu: p.mtu ?? 1420, persistent_keepalive: p.persistent_keepalive ?? 25,
    has_private_key: Boolean(p.has_private_key), has_preshared_key: Boolean(p.has_preshared_key),
  });
  const wgBackend = (state.vpn?.backends ?? []).find((b) => b.id === "wireguard");
  if (wgBackend) wgBackend.endpoint = p.endpoint;
}

const EXTRA_DEBLOAT_ROWS = [
  ["zygote_secondary", "init_service", 3, "32-bit Secondary Zygote", 46.7, "Tier 3 opt-in (HIL-verified 0 child processes; all router apps are 64-bit). Strictly ctl.stop only (never kill due to onrestart restart zygote); restored on reboot."],
  ["vendor.vibrator-default", "init_service", 2, "MediaTek Vibrator HAL (android.hardware.vibrator-service.mediatek)", 4.8, "Confirmed no physical vibrator on LA7-5G (~4.8 MB RSS). RAM-only ctl.stop; automatically restored on reboot."],
  ["com.android.systemui", "apk", 3, "Android System UI", 84.8, "Tier 3 opt-in (PERSISTENT; system_server binds KeyguardService/ImageWallpaper). Verify wake/sleep and apps/lcd stay healthy; reversible via pm enable or uninstall.sh."],
  ["com.mediatek.ims", "apk", 3, "MediaTek IMS Service", 24.0, "Tier 3 opt-in (com.android.phone holds PER binding to MtkDynamicImsService). Keep enabled if carrier uses SMS-over-IMS on LTE/5G SA; reversible via pm enable or uninstall.sh."],
  ["com.android.se", "apk", 3, "Android Secure Element Service", 10.8, "Tier 3 opt-in (0 open SE channels on LA7-5G). Verify SIM/eSIM carrier applet access stays healthy; reversible via pm enable or uninstall.sh."],
  ["mtk_secure_element_hal_service", "init_service", 3, "MediaTek Secure Element HAL", 2.4, "Tier 3 opt-in (no init onrestart rules; 0 open SE channels on LA7-5G). RAM-only ctl.stop; automatically restored on reboot or uninstall.sh."],
];

export function initWave2State(state) {
  const hw = state.powerHardware;
  const gov = state.thermalGovernor;
  state.dataplane = {
    tuner: { applied: true, tcp_congestion: "cubic", ipv6_tcpmss_clamped: true, rps_ifaces: ["ccmni1", "ap0", "rndis0"], irq_distributed: true, tailscale_gomemlimit: "64MiB", tailscale_gogc: 50, last_applied_at: nowIso(), warnings: [] },
    bpf_offload: { active_filters: ["clsact/ccmni1", "clsact/ap0"], setting_disabled: false, effectively_bypassed: false, bypass_owners: [] },
    qos: { enabled: false, upload_mbps: 50, download_mbps: 200, wan_iface: "ccmni1", client_caps: [] },
    ttl: { enabled: false, ipv4_ttl: 65, ipv6_hl: 65 },
  };
  state.adblock = {
    enabled: false, local_lan_dns: true, blocklist_entries: 12480, estimated_rss_bytes: 1_920_000,
    max_rss_bytes: 8_388_608, queries_blocked: 0, custom_deny: [], custom_allow: [], last_updated_at: nowIso(),
  };
  state.activeWireGuardProfileId = "home-wg";
  state.wireguardProfiles = [{
    id: "home-wg", name: "Home WireGuard",
    endpoint: state.wireguard?.endpoint ?? "198.51.100.10:51820",
    interface_address: state.wireguard?.interface_address ?? "10.9.0.2/32",
    peer_public_key: state.wireguard?.peer_public_key ?? DEFAULT_WG_PEER_PUBKEY,
    allowed_ips: state.wireguard?.allowed_ips ?? ["0.0.0.0/0"],
    dns: ["1.1.1.1"], mtu: state.wireguard?.mtu ?? 1420,
    persistent_keepalive: state.wireguard?.persistent_keepalive ?? 25,
    has_private_key: true, has_preshared_key: false,
  }];
  if (state.vpn) {
    state.vpn.kill_switch = Boolean(state.vpn.kill_switch ?? false);
    state.vpn.client_policies = Array.isArray(state.vpn.client_policies) ? state.vpn.client_policies : [];
  }
  if (state.charging) {
    const deskPreset = state.charging.enable_sc ? "daily_80" : "off";
    Object.assign(state.charging, {
      desk_preset: deskPreset, top_up_active: false, top_up_remaining_s: null,
      vbus_mv: hw?.adc?.vbus_mv ?? 5050, vsys_mv: hw?.adc?.vsys_mv ?? 4200, ibus_ma: hw?.adc?.ibus_ma ?? 720,
      router_watts: hw?.adc?.router_watts ?? 3.636, underpowered_hub: hw?.usb_pd?.underpowered_hub ?? false,
      underpowered_hub_reason: hw?.usb_pd?.underpowered_hub_reason ?? null, pd_ready: hw?.usb_pd?.pe_ready ?? true,
    });
    state.prevDeskPreset = deskPreset;
    state.prevDeskSoc = state.charging.sc_tuisoc;
  }
  if (state.status) {
    Object.assign(state.status, {
      router_watts: hw?.adc?.router_watts ?? 3.636,
      thermal_stage: gov?.stage ?? "normal",
      power_profile: gov?.effective_profile ?? "performance",
    });
  }
  if (state.softAp) {
    state.softAp.bandwidth_80mhz ??= state.softAp.channel_width === "80mhz" || state.softAp.band !== "2.4ghz";
    state.softAp.auto_country ??= false;
  }
  if (Array.isArray(state.debloat?.targets)) {
    const existing = new Set(state.debloat.targets.map((t) => t.id));
    for (const [id, kind, tier, title, pss_mb, warning] of EXTRA_DEBLOAT_ROWS) {
      if (!existing.has(id)) {
        state.debloat.targets.push({ id, kind, tier, title, pss_mb, disabled: tier === 2 ? Boolean(state.debloat.tier2_enabled) : false, reversible: true, warning });
      }
    }
  }
}

export function applyDeskPresetToCharging(state, body) {
  const c = state.charging;
  const preset = body.desk_preset;
  if (preset && Object.hasOwn(DESK_PRESET_SOC, preset)) {
    c.desk_preset = preset;
    c.enable_sc = preset !== "off";
    c.sc_tuisoc = DESK_PRESET_SOC[preset];
  } else {
    if (typeof body.enable_sc === "boolean") c.enable_sc = body.enable_sc;
    if (typeof body.sc_tuisoc === "number") c.sc_tuisoc = Math.min(100, Math.max(50, Math.round(body.sc_tuisoc / 5) * 5));
    c.desk_preset = preset === "custom" ? "custom" : !c.enable_sc ? "off" : ({ 50: "desk_50", 60: "desk_60", 80: "daily_80" }[c.sc_tuisoc] ?? "custom");
  }
  c.top_up_active = false;
  c.top_up_remaining_s = null;
  state.prevDeskPreset = c.desk_preset;
  state.prevDeskSoc = c.sc_tuisoc;
}

const WAVE2_ROUTES = {
  "GET /api/net/dataplane": ({ state }) => state.dataplane,
  "PUT /api/net/dataplane": ({ body, state }) => {
    if (body.reapply_tuner) Object.assign(state.dataplane.tuner, { applied: true, last_applied_at: nowIso() });
    if (body.qos && typeof body.qos === "object") {
      const q = body.qos;
      state.dataplane.qos = {
        enabled: Boolean(q.enabled), upload_mbps: Math.max(1, Number(q.upload_mbps) || 50),
        download_mbps: Math.max(1, Number(q.download_mbps) || 200),
        wan_iface: q.wan_iface ?? state.dataplane.qos.wan_iface ?? "ccmni1",
        client_caps: Array.isArray(q.client_caps) ? q.client_caps : [],
      };
      const owners = new Set(state.dataplane.bpf_offload.bypass_owners);
      if (state.dataplane.qos.enabled) owners.add("qos");
      else owners.delete("qos");
      state.dataplane.bpf_offload.bypass_owners = [...owners];
      state.dataplane.bpf_offload.effectively_bypassed = owners.size > 0;
    }
    if (body.ttl && typeof body.ttl === "object") {
      state.dataplane.ttl = {
        enabled: Boolean(body.ttl.enabled),
        ipv4_ttl: clampInt(body.ttl.ipv4_ttl ?? 65, 1, 255, 65),
        ipv6_hl: clampInt(body.ttl.ipv6_hl ?? 65, 1, 255, 65),
      };
    }
    return state.dataplane;
  },
  "POST /api/wifi/acs": ({ body, state }) => {
    const band = body.band ?? state.softAp?.band ?? "5ghz";
    const candidates = band === "2.4ghz"
      ? [
          { channel: 1, freq_mhz: 2412, band: "2.4ghz", bss_count: 1, max_rssi_dbm: -74, score: 88 },
          { channel: 6, freq_mhz: 2437, band: "2.4ghz", bss_count: 4, max_rssi_dbm: -56, score: 54 },
          { channel: 11, freq_mhz: 2462, band: "2.4ghz", bss_count: 2, max_rssi_dbm: -68, score: 76 },
        ]
      : [
          { channel: 36, freq_mhz: 5180, band: "5ghz", bss_count: 2, max_rssi_dbm: -69, score: 81 },
          { channel: 44, freq_mhz: 5220, band: "5ghz", bss_count: 1, max_rssi_dbm: -78, score: 91 },
          { channel: 149, freq_mhz: 5745, band: "5ghz", bss_count: 0, max_rssi_dbm: null, score: 98 },
          { channel: 157, freq_mhz: 5785, band: "5ghz", bss_count: 1, max_rssi_dbm: -80, score: 93 },
        ];
    const best = candidates.reduce((a, b) => (b.score > a.score ? b : a), candidates[0]);
    const switched = Boolean(body.apply && state.softAp && state.softAp.channel !== best.channel);
    if (body.apply && state.softAp) state.softAp.channel = best.channel;
    return {
      suppressed: false, suppression_reason: null, current_channel: state.softAp?.channel ?? best.channel,
      recommended_channel: best.channel, recommended_freq_mhz: best.freq_mhz, switched, scanned_at: nowIso(), candidates,
    };
  },
  "GET /api/services/adblock": ({ state }) => state.adblock,
  "PUT /api/services/adblock": ({ body, state }) => {
    state.adblock.enabled = Boolean(body.enabled);
    if (typeof body.local_lan_dns === "boolean") state.adblock.local_lan_dns = body.local_lan_dns;
    const deny = cleanStrings(body.custom_deny, true);
    const allow = cleanStrings(body.custom_allow, true);
    if (deny !== null) state.adblock.custom_deny = deny;
    if (allow !== null) state.adblock.custom_allow = allow;
    if (state.adblock.enabled && state.adblock.queries_blocked === 0) state.adblock.queries_blocked = 142;
    state.adblock.last_updated_at = nowIso();
    return state.adblock;
  },
  "GET /api/vpn/wireguard/profiles": ({ state }) => buildProfilesResponse(state),
  "POST /api/vpn/wireguard/profiles": ({ body, state, bad }) => {
    const [name, endpoint, ifaceAddr, peerPub] = [str(body.name), str(body.endpoint), str(body.interface_address), str(body.peer_public_key)];
    if (!name || !endpoint || !ifaceAddr || !peerPub) { bad("name, endpoint, interface_address, and peer_public_key are required"); return; }
    const id = slugify(body.id || name, `wg-${Date.now()}`);
    const existing = (state.wireguardProfiles ?? []).find((p) => p.id === id);
    const hasPriv = typeof body.private_key === "string" && body.private_key.trim().length > 0 ? true : Boolean(existing?.has_private_key);
    if (!hasPriv) { bad("private_key is required for new profile"); return; }
    const allowed = cleanStrings(body.allowed_ips);
    const nextProfile = {
      id, name, endpoint, interface_address: ifaceAddr, peer_public_key: peerPub,
      allowed_ips: allowed && allowed.length > 0 ? allowed : ["0.0.0.0/0"],
      dns: cleanStrings(body.dns) ?? [],
      mtu: typeof body.mtu === "number" ? body.mtu : (existing?.mtu ?? 1420),
      persistent_keepalive: body.persistent_keepalive !== undefined ? body.persistent_keepalive : (existing?.persistent_keepalive ?? 25),
      has_private_key: hasPriv,
      has_preshared_key: typeof body.preshared_key === "string" ? body.preshared_key.trim().length > 0 : Boolean(existing?.has_preshared_key),
    };
    state.wireguardProfiles = existing ? state.wireguardProfiles.map((p) => (p.id === id ? nextProfile : p)) : [...(state.wireguardProfiles ?? []), nextProfile];
    if (body.activate || state.wireguardProfiles.length === 1) applyActiveProfileToLegacyWg(state, nextProfile);
    return buildProfilesResponse(state);
  },
  "POST /api/vpn/wireguard/import-conf": ({ body, state, bad }) => {
    const parsed = parseWireGuardConfText(body.conf);
    if (!parsed.ok) { bad(parsed.error); return; }
    const name = str(body.name) || `Imported ${parsed.value.endpoint.split(":")[0]}`;
    const id = slugify(body.id || name, `wg-${Date.now()}`);
    const nextProfile = { id, name, ...parsed.value };
    const exists = (state.wireguardProfiles ?? []).some((p) => p.id === id);
    state.wireguardProfiles = exists ? state.wireguardProfiles.map((p) => (p.id === id ? nextProfile : p)) : [...(state.wireguardProfiles ?? []), nextProfile];
    if (body.activate !== false) applyActiveProfileToLegacyWg(state, nextProfile);
    return buildProfilesResponse(state);
  },
  "PUT /api/vpn/kill-switch": ({ body, state }) => { state.vpn.kill_switch = Boolean(body.enabled); return state.vpn; },
  "PUT /api/vpn/client-policy": ({ body, state, bad }) => {
    const tableMap = { wireguard: "5241", tailscale: "52", direct: "main", default: null };
    const policy = String(body.policy ?? "");
    if (!Object.hasOwn(tableMap, policy)) { bad("policy must be default, wireguard, tailscale, or direct"); return; }
    const clientId = str(body.client_id ?? body.ip ?? body.mac);
    if (!clientId) { bad("client_id, mac, or ip is required"); return; }
    const entry = { client_id: clientId, mac: body.mac ?? null, ip: body.ip ?? null, policy, table: tableMap[policy], pref: policy === "default" ? null : 5310 };
    const prev = state.vpn.client_policies ?? [];
    if (policy === "default") {
      state.vpn.client_policies = prev.filter((e) => e.client_id !== clientId && (!body.ip || e.ip !== body.ip));
    } else {
      const idx = prev.findIndex((e) => e.client_id === clientId || (body.ip && e.ip === body.ip));
      state.vpn.client_policies = idx >= 0 ? prev.map((e, i) => (i === idx ? entry : e)) : [...prev, entry];
    }
    return entry;
  },
  "POST /api/power/top-up": ({ body, state }) => {
    const c = state.charging;
    if (body.enabled) {
      state.prevDeskPreset = c.desk_preset ?? "daily_80";
      state.prevDeskSoc = c.sc_tuisoc;
      Object.assign(c, { top_up_active: true, top_up_remaining_s: clampInt(body.timeout_s ?? 14400, 300, 43200, 14400), enable_sc: false, charging_state: c.battery_pct >= 100 ? "Full" : "Charging" });
    } else {
      const deskPreset = state.prevDeskPreset ?? "daily_80";
      const soc = state.prevDeskSoc ?? 80;
      const en = deskPreset !== "off";
      Object.assign(c, { top_up_active: false, top_up_remaining_s: null, desk_preset: deskPreset, sc_tuisoc: soc, enable_sc: en, charging_state: en && c.battery_pct >= soc ? "Capped" : "Charging" });
    }
    Object.assign(state.status, { enable_sc: c.enable_sc, sc_tuisoc: c.sc_tuisoc, charging_state: c.charging_state });
    return c;
  },
  "GET /api/power/hardware": ({ state }) => state.powerHardware,
  "GET /api/power/thermal-governor": ({ state }) => state.thermalGovernor,
  "PUT /api/power/thermal-governor": ({ body, state, bad }) => {
    const capsMap = { eco: { little_max_khz: 1400000, big_max_khz: 1600000 }, balanced: { little_max_khz: 1800000, big_max_khz: 2000000 }, performance: { little_max_khz: null, big_max_khz: null }, auto: { little_max_khz: null, big_max_khz: null } };
    const profile = String(body.profile ?? "");
    if (!Object.hasOwn(capsMap, profile)) { bad("profile must be auto, performance, balanced, or eco"); return; }
    const g = state.thermalGovernor;
    g.configured_profile = profile;
    g.effective_profile = profile === "auto" ? "performance" : profile;
    g.cpu_caps = capsMap[g.effective_profile];
    state.status.power_profile = g.effective_profile;
    return g;
  },
};

export function handleWave2DemoRoute(method, urlPath, body, state, res, sendJson) {
  const ctx = { body, state, ok: (p, s = 200) => sendOk(sendJson, res, p, s), bad: (m) => badReq(sendJson, res, m) };
  if (dispatch(WAVE2_ROUTES, method, urlPath, ctx)) return true;

  const wgDel = method === "DELETE" && urlPath.match(/^\/api\/vpn\/wireguard\/profiles\/([^/]+)$/);
  if (wgDel) {
    const id = decodeURIComponent(wgDel[1]);
    const prev = state.wireguardProfiles ?? [];
    state.wireguardProfiles = prev.filter((p) => p.id !== id);
    if (state.wireguardProfiles.length === prev.length) return notFound(sendJson, res, `WireGuard profile '${id}' not found`);
    if (state.activeWireGuardProfileId === id) {
      state.activeWireGuardProfileId = state.wireguardProfiles[0]?.id ?? null;
      if (state.wireguardProfiles[0]) applyActiveProfileToLegacyWg(state, state.wireguardProfiles[0]);
    }
    return sendOk(sendJson, res, buildProfilesResponse(state));
  }
  return false;
}
