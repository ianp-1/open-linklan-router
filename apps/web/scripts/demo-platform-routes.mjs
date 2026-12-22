import { isIP } from "node:net";
import { badReq, cleanStrings, conflict, isPlainObject, notFound, nowIso, sendOk, str } from "./demo-helpers.mjs";
import { buildRedactedConfigView, parseManifestToml, validateConfigFieldValue, validatePluginId } from "./demo-plugin-manifest.mjs";

const DEFAULT_PLUGIN_RSS_BYTES = 16_777_216;
const DEFAULT_WG_PEER_PUBKEY = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";

export const BOOTSTRAP_CAPABILITIES = [
  "multi_wan", "plugins", "vpn_wireguard", "vpn_tailscale", "dns_coordinator", "net_diagnostics",
  "boot_stub_callback_ipc", "rf_auto", "signal_finder", "dataplane_tuner", "wifi_acs", "adblock",
  "desk_battery_care", "power_hardware_telemetry", "thermal_governor", "auto_sim",
  "config_profiles", "router_alerts", "telemetry_history", "speedtest",
];

const summarizePlugins = (state) =>
  (state.plugins.plugins ?? []).map((e) => ({
    id: e.manifest.id, name: e.manifest.name, version: e.manifest.version, capabilities: e.manifest.capabilities,
    state: e.status.state, ui_enabled: e.manifest.capabilities.includes("ui_proxy") && e.manifest.ui_port != null,
    ui_port: e.manifest.ui_port, autostart: e.manifest.autostart, over_rss_limit: e.status.over_rss_limit,
  }));

export function syncPlatformState(state) {
  const plugins = state.plugins.plugins ?? [];
  state.plugins.total_rss_bytes = plugins.reduce((s, e) => s + (e.status.rss_bytes ?? 0), 0);
  const activeBackends = (state.vpn.backends ?? []).filter((b) => b.running || b.connected);
  const activeOwners = activeBackends.map((b) => b.id);
  state.status.active_plugin_count = plugins.filter((p) => p.status.state === "running").length;
  state.status.active_vpn_count = activeBackends.length;
  state.diagnosticsNet.plugins = summarizePlugins(state);
  Object.assign(state.diagnosticsNet.net_plane, {
    client_routes: (state.vpn.client_routes ?? []).map((r) => ({ ...r })),
    registered_vpns: activeBackends.map((b) => ({ owner: b.id, pref: b.bypass_pref, fwmark: b.bypass_fwmark, tunnel_iface: b.tunnel_iface })),
    offload_owners: activeOwners, v6_leak_owners: activeOwners, offload_disabled: activeOwners.length > 0,
  });
}

export function initPlatformState(state) {
  const wgBackend = (state.vpn.backends ?? []).find((b) => b.id === "wireguard") ?? null;
  state.pluginLogs = {};
  state.pluginConfigs = {};
  state.pluginNextPid = 4400;
  for (const e of state.plugins.plugins ?? []) {
    const id = e.manifest.id;
    const ts = e.status.started_at ?? nowIso();
    state.pluginConfigs[id] = {};
    state.pluginLogs[id] = [`${ts} [${id}] sidecar state=${e.status.state}`];
    if (e.manifest.dns_port != null) state.pluginLogs[id].push(`${ts} [${id}] dns ready on 127.0.0.1:${e.manifest.dns_port}`);
  }
  state.wireguard = {
    enabled: Boolean(wgBackend), auto_start: false, endpoint: wgBackend?.endpoint ?? "198.51.100.10:51820",
    interface_address: "10.9.0.2/32", peer_public_key: DEFAULT_WG_PEER_PUBKEY, allowed_ips: ["0.0.0.0/0"],
    mtu: 1420, persistent_keepalive: 25, has_private_key: Boolean(wgBackend), has_preshared_key: false,
  };
  syncPlatformState(state);
}

export function buildBootstrapPlatformFields(state) {
  syncPlatformState(state);
  return { capabilities: [...BOOTSTRAP_CAPABILITIES], plugins: summarizePlugins(state), tunnels: (state.vpn.backends ?? []).map((b) => ({ ...b })) };
}

function getWireGuardBackend(state) {
  let b = (state.vpn.backends ?? []).find((x) => x.id === "wireguard");
  if (!b) {
    b = { id: "wireguard", kind: "wireguard", running: false, connected: false, tunnel_iface: "wg0", bypass_pref: 5241, bypass_fwmark: "0x81000/0xff0000", endpoint: state.wireguard.endpoint || null, last_error: null };
    state.vpn.backends = [...(state.vpn.backends ?? []), b];
  }
  return b;
}

const buildWireGuardResponse = (state) => {
  const wg = state.wireguard;
  return {
    enabled: wg.enabled, auto_start: wg.auto_start, endpoint: wg.endpoint, interface_address: wg.interface_address,
    peer_public_key: wg.peer_public_key, allowed_ips: [...wg.allowed_ips], mtu: wg.mtu, persistent_keepalive: wg.persistent_keepalive,
    private_key_configured: wg.has_private_key, preshared_key_configured: wg.has_preshared_key,
    kill_switch: Boolean(state.vpn?.kill_switch), active_profile_id: state.activeWireGuardProfileId ?? null,
    status: { ...getWireGuardBackend(state) },
  };
};

const findPlugin = (state, id) => (state.plugins.plugins ?? []).find((e) => e.manifest.id === id) ?? null;

export function handlePlatformDemoRoute(method, urlPath, parsedUrl, body, state, res, sendJson, sendNoContent) {
  if (method === "GET" && urlPath === "/api/plugins") { syncPlatformState(state); return sendOk(sendJson, res, state.plugins); }
  if (method === "POST" && urlPath === "/api/plugins") {
    const parsed = parseManifestToml(body.manifest_toml);
    if (parsed.error) return badReq(sendJson, res, parsed.error);
    const { manifest } = parsed;
    const existing = findPlugin(state, manifest.id);
    if (existing?.status.state === "running") return conflict(sendJson, res, `stop plugin '${manifest.id}' before updating`);
    const detail = {
      manifest,
      status: { id: manifest.id, state: "stopped", pid: null, rss_bytes: null, max_rss_mb: manifest.max_rss_mb, over_rss_limit: false, restart_count: 0, backoff_secs: null, last_exit_code: null, last_error: null, started_at: null },
    };
    state.plugins.plugins = existing ? state.plugins.plugins.map((p) => (p.manifest.id === manifest.id ? detail : p)) : [...state.plugins.plugins, detail];
    state.pluginConfigs[manifest.id] ??= {};
    state.pluginLogs[manifest.id] = [`${nowIso()} [${manifest.id}] manifest installed`];
    syncPlatformState(state);
    return sendOk(sendJson, res, detail, 201);
  }

  const pAct = urlPath.match(/^\/api\/plugins\/([^/]+)\/(start|stop|restart|logs|config)$/);
  if (pAct) {
    const id = decodeURIComponent(pAct[1]);
    const action = pAct[2];
    const idErr = validatePluginId(id);
    if (idErr) return badReq(sendJson, res, idErr);
    const entry = findPlugin(state, id);
    if (!entry) return notFound(sendJson, res, `plugin '${id}' not found`);

    if (method === "POST" && (action === "start" || action === "restart")) {
      const now = nowIso();
      state.pluginNextPid += 1;
      entry.status = {
        ...entry.status, state: "running", pid: state.pluginNextPid, rss_bytes: DEFAULT_PLUGIN_RSS_BYTES,
        over_rss_limit: entry.manifest.max_rss_mb != null && 16 > entry.manifest.max_rss_mb,
        restart_count: action === "restart" ? entry.status.restart_count + 1 : entry.status.restart_count,
        backoff_secs: null, last_error: null, started_at: now,
      };
      state.pluginLogs[id] = [...(state.pluginLogs[id] ?? []), `${now} [${id}] ${action} completed`];
      syncPlatformState(state);
      return sendOk(sendJson, res, entry);
    }
    if (method === "POST" && action === "stop") {
      entry.status = { ...entry.status, state: "stopped", pid: null, rss_bytes: null, over_rss_limit: false, backoff_secs: null, last_exit_code: 0 };
      state.pluginLogs[id] = [...(state.pluginLogs[id] ?? []), `${nowIso()} [${id}] stopped`];
      syncPlatformState(state);
      return sendOk(sendJson, res, entry);
    }
    if (method === "GET" && action === "logs") return sendOk(sendJson, res, { id, lines: [...(state.pluginLogs[id] ?? [])] });
    if (action === "config" && method === "GET") return sendOk(sendJson, res, buildRedactedConfigView(entry.manifest, state.pluginConfigs[id] ?? {}));
    if (action === "config" && method === "PUT") {
      if (!isPlainObject(body.values)) return badReq(sendJson, res, "values object is required");
      const next = { ...(state.pluginConfigs[id] ?? {}) };
      for (const [k, v] of Object.entries(body.values)) {
        const field = (entry.manifest.config_fields ?? []).find((f) => f.key === k);
        if (!field) return badReq(sendJson, res, `unknown config field '${k}'`);
        if (v === null) {
          if (field.required) return badReq(sendJson, res, `required config field '${k}' cannot be null`);
          delete next[k];
          continue;
        }
        const fieldErr = validateConfigFieldValue(field, v);
        if (fieldErr) return badReq(sendJson, res, fieldErr);
        next[k] = v;
      }
      for (const f of entry.manifest.config_fields ?? []) {
        if (!f.required) continue;
        const eff = Object.hasOwn(next, f.key) ? next[f.key] : (f.default ?? null);
        if (eff === null || eff === undefined || eff === "") return badReq(sendJson, res, `required config field '${f.key}' is missing`);
      }
      state.pluginConfigs[id] = next;
      return sendOk(sendJson, res, buildRedactedConfigView(entry.manifest, next));
    }
  }

  const pMatch = urlPath.match(/^\/api\/plugins\/([^/]+)$/);
  if (pMatch) {
    const id = decodeURIComponent(pMatch[1]);
    const idErr = validatePluginId(id);
    if (idErr) return badReq(sendJson, res, idErr);
    if (method === "GET") {
      const entry = findPlugin(state, id);
      return entry ? sendOk(sendJson, res, entry) : notFound(sendJson, res, `plugin '${id}' not found`);
    }
    if (method === "DELETE") {
      state.plugins.plugins = (state.plugins.plugins ?? []).filter((p) => p.manifest.id !== id);
      delete state.pluginConfigs[id];
      delete state.pluginLogs[id];
      syncPlatformState(state);
      sendNoContent(res);
      return true;
    }
  }

  if (method === "GET" && urlPath === "/api/vpn") { syncPlatformState(state); return sendOk(sendJson, res, state.vpn); }
  if (method === "GET" && urlPath === "/api/vpn/wireguard") return sendOk(sendJson, res, buildWireGuardResponse(state));
  if (method === "PUT" && urlPath === "/api/vpn/wireguard") {
    const wg = state.wireguard;
    const hasPrivateKey = typeof body.private_key === "string" ? body.private_key.length > 0 : wg.has_private_key;
    const hasPresharedKey = typeof body.preshared_key === "string" ? body.preshared_key.length > 0 : wg.has_preshared_key;
    const [endpoint, ifaceAddr, peerPubKey] = [str(body.endpoint), str(body.interface_address), str(body.peer_public_key)];
    const allowedIps = cleanStrings(body.allowed_ips) ?? [];
    const mtu = body.mtu === undefined ? wg.mtu : body.mtu;
    const keepalive = body.persistent_keepalive === undefined ? wg.persistent_keepalive : body.persistent_keepalive;
    if (!hasPrivateKey) return badReq(sendJson, res, "wireguard private_key is not configured");
    if (!endpoint || !ifaceAddr || !peerPubKey || allowedIps.length === 0) return badReq(sendJson, res, "endpoint, interface_address, peer_public_key, and allowed_ips are required");
    if (mtu !== null && (!Number.isInteger(mtu) || mtu < 1280 || mtu > 9000)) return badReq(sendJson, res, "mtu must be between 1280 and 9000");
    if (keepalive !== null && (!Number.isInteger(keepalive) || keepalive < 0 || keepalive > 65535)) return badReq(sendJson, res, "persistent_keepalive must be between 0 and 65535");
    state.wireguard = { enabled: Boolean(body.enabled), auto_start: Boolean(body.auto_start), endpoint, interface_address: ifaceAddr, peer_public_key: peerPubKey, allowed_ips: allowedIps, mtu, persistent_keepalive: keepalive, has_private_key: hasPrivateKey, has_preshared_key: hasPresharedKey };
    Object.assign(getWireGuardBackend(state), { running: false, connected: false, endpoint, last_error: null });
    syncPlatformState(state);
    return sendOk(sendJson, res, buildWireGuardResponse(state));
  }
  if (method === "POST" && (urlPath === "/api/vpn/wireguard/up" || urlPath === "/api/vpn/wireguard/down")) {
    const up = urlPath.endsWith("/up");
    const wg = state.wireguard;
    if (up && !(wg.has_private_key && wg.endpoint.trim() && wg.interface_address.trim() && wg.peer_public_key.trim() && wg.allowed_ips.length > 0)) {
      return badReq(sendJson, res, "wireguard is not configured");
    }
    Object.assign(getWireGuardBackend(state), { running: up, connected: up, ...(up ? { endpoint: wg.endpoint } : {}), last_error: null });
    syncPlatformState(state);
    return sendOk(sendJson, res, buildWireGuardResponse(state));
  }
  if (urlPath === "/api/vpn/client-routes" && method === "PUT") {
    const [ip, table] = [str(body.ip), str(body.table)];
    if (!ip || isIP(ip) === 0 || !table) return badReq(sendJson, res, "valid client ip and routing table are required");
    const routes = state.vpn.client_routes ?? [];
    const existing = routes.find((r) => r.ip === ip);
    let pref = existing?.pref;
    if (pref === undefined) {
      const used = new Set(routes.map((r) => r.pref));
      pref = 5300;
      while (used.has(pref)) pref += 1;
    }
    const entry = { ip, table, pref };
    state.vpn.client_routes = existing ? routes.map((r) => (r.ip === ip ? entry : r)) : [...routes, entry];
    syncPlatformState(state);
    return sendOk(sendJson, res, entry);
  }
  if (urlPath === "/api/vpn/client-routes" && method === "DELETE") {
    const ip = str(parsedUrl.searchParams.get("ip") ?? body.ip);
    if (!ip) return badReq(sendJson, res, "missing client ip");
    state.vpn.client_routes = (state.vpn.client_routes ?? []).filter((r) => r.ip !== ip);
    syncPlatformState(state);
    sendNoContent(res);
    return true;
  }
  if (method === "GET" && urlPath === "/api/diagnostics/net") {
    syncPlatformState(state);
    state.diagnosticsNet.timestamp = nowIso();
    return sendOk(sendJson, res, state.diagnosticsNet);
  }
  return false;
}
