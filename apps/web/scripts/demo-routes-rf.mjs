import { badReq, clampInt, conflict, dispatch, nowIso, sendOk } from "./demo-helpers.mjs";

const VALID_PRESETS = new Set(["auto", "5g_midband", "long_range", "cool_lte"]);

function pushRfEvent(state, kind, detail) {
  const prev = Array.isArray(state.rfAuto.status.recent_events) ? state.rfAuto.status.recent_events : [];
  state.rfAuto.status.recent_events = [{ timestamp: nowIso(), kind, detail }, ...prev].slice(0, 12);
}

export function syncStatusWithRf(state) {
  if (!state.rfDiagnostics || !state.rfAuto) return;
  Object.assign(state.status, {
    rf_score: state.rfDiagnostics.rf_score,
    ca_bandwidth_mhz: state.rfDiagnostics.ca_bandwidth_mhz,
    rf_auto_state: state.rfAuto.status.state,
    endc_deactivated: state.rfDiagnostics.endc_deactivated,
  });
}

export function buildDemoRfTelemetryPatch(state, tick) {
  if (!state.rfDiagnostics) return {};
  const finderActive = Boolean(state.rfAuto?.status?.signal_finder_active);
  const jitter = finderActive ? Math.sin(tick * 0.9) * 2.5 : 0;
  const baseLte = state.rfDiagnostics.lte_anchor?.rsrp ?? state.status.rsrp ?? -86;
  const baseNr = state.rfDiagnostics.nr_leg?.rsrp ?? null;
  const lteRsrp = Number((baseLte + jitter).toFixed(1));
  return {
    rsrp: finderActive ? lteRsrp : undefined,
    rf_score: clampInt((state.rfDiagnostics.rf_score ?? 56) + (finderActive ? jitter * 2 : 0), 0, 100, 56),
    ca_bandwidth_mhz: state.rfDiagnostics.ca_bandwidth_mhz,
    lte_rsrp: lteRsrp,
    nr_rsrp: baseNr !== null ? Number((baseNr + jitter * 1.2).toFixed(1)) : null,
  };
}

const RF_ROUTES = {
  "GET /api/modem/rf-diagnostics": ({ state }) => { state.rfDiagnostics.timestamp = nowIso(); return state.rfDiagnostics; },
  "GET /api/modem/rf-auto": ({ state }) => state.rfAuto,
  "PUT /api/modem/rf-auto": ({ body, state }) => {
    const cfg = state.rfAuto.config;
    const mode = typeof body.mode === "string" && VALID_PRESETS.has(body.mode) ? body.mode : cfg.mode;
    const b = (k) => (typeof body[k] === "boolean" ? body[k] : cfg[k]);
    state.rfAuto.config = {
      enabled: b("enabled"), mode, auto_band_sweep: b("auto_band_sweep"),
      auto_self_heal: b("auto_self_heal"), auto_ca_verify: b("auto_ca_verify"), rf_map_enabled: b("rf_map_enabled"),
      dead_man_rollback_s: typeof body.dead_man_rollback_s === "number" ? clampInt(body.dead_man_rollback_s, 30, 300, cfg.dead_man_rollback_s) : cfg.dead_man_rollback_s,
      idle_threshold_kbps: typeof body.idle_threshold_kbps === "number" ? clampInt(body.idle_threshold_kbps, 10, 5000, cfg.idle_threshold_kbps) : cfg.idle_threshold_kbps,
    };
    Object.assign(state.rfAuto.status, {
      active_preset: mode, state: state.rfAuto.config.enabled ? "monitoring" : "disabled",
      last_action: state.rfAuto.config.enabled ? "Updated automatic signal optimization" : "Turned off automatic signal optimization",
    });
    pushRfEvent(state, "config_updated", state.rfAuto.status.last_action);
    syncStatusWithRf(state);
    return state.rfAuto;
  },
  "POST /api/modem/rf-auto/preset": ({ body, state, bad }) => {
    const preset = typeof body.preset === "string" ? body.preset : "";
    if (!VALID_PRESETS.has(preset)) { bad("preset must be auto, 5g_midband, long_range, or cool_lte"); return; }
    const isAuto = preset === "auto";
    state.rfAuto.config.mode = preset;
    Object.assign(state.rfAuto.status, {
      active_preset: preset, rollback_armed: !isAuto,
      rollback_deadline_s: isAuto ? null : state.rfAuto.config.dead_man_rollback_s,
      state: state.rfAuto.config.enabled ? (isAuto ? "monitoring" : "rollback_pending") : "disabled",
      last_action: `Applied preset ${preset}`,
    });
    state.rfDiagnostics.endc_deactivated = preset === "cool_lte";
    pushRfEvent(state, "preset_applied", `Applied ${preset} RF preset`);
    syncStatusWithRf(state);
    return state.rfAuto;
  },
  "POST /api/modem/rf-auto/sweep": ({ state, conf }) => {
    if (state.status.airplane_mode) { conf("Cannot run band sweep while Airplane Mode is enabled."); return; }
    state.rfAuto.status.last_action = "Manual band sweep completed";
    state.rfAuto.status.rf_map_entries = Math.max(1, state.rfAuto.status.rf_map_entries ?? 0);
    pushRfEvent(state, "band_sweep", "Manual sweep completed (serving carrier retained)");
    syncStatusWithRf(state);
    return { ok: true, message: "Band sweep complete. Serving carrier retained.", status: state.rfAuto.status };
  },
  "DELETE /api/modem/rf-auto/map": ({ state }) => {
    Object.assign(state.rfAuto.status, { rf_map_entries: 0, last_action: "Cleared per-tower RF map" });
    pushRfEvent(state, "rf_map_cleared", "Cleared learned per-tower RF map entries");
    return state.rfAuto;
  },
  "POST /api/modem/signal-finder": ({ body, state }) => {
    const enabled = Boolean(body.enabled);
    const expires = enabled ? clampInt(body.duration_s ?? 120, 10, 120, 120) : 0;
    Object.assign(state.rfAuto.status, { signal_finder_active: enabled, signal_finder_expires_s: enabled ? expires : null });
    return { active: enabled, expires_s: expires, cadence_hz: enabled ? 2 : 1 };
  },
};

export function handleRfDemoRoute(method, urlPath, body, state, res, sendJson) {
  return dispatch(RF_ROUTES, method, urlPath, {
    body, state,
    ok: (p, s = 200) => sendOk(sendJson, res, p, s),
    bad: (m) => badReq(sendJson, res, m),
    conf: (m) => conflict(sendJson, res, m),
  });
}
