import { badReq, nowIso, sendOk } from "./demo-helpers.mjs";

const VALID_TRIGGERS = ["power_short", "power_double", "power_long", "side_short", "side_double", "side_long", "chord_short", "chord_long"];
const POWER_INTERCEPT_TRIGGERS = new Set(["power_short", "power_double", "power_long", "chord_short", "chord_long"]);

const ACTION_SHORT_LABELS = {
  none: "DISABLED", nav_next: "NEXT", nav_prev: "PREV", confirm: "OK", nav_home: "HOME",
  screen_sleep: "SLEEP", cycle_wifi_qr: "WIFI QR", toggle_signal_finder: "FINDER",
  toggle_tailscale: "TAILSCALE", toggle_wireguard: "WIREGUARD", toggle_doh: "DOH DNS",
  toggle_wifi_ap: "WIFI AP", wan_reprobe: "WAN PROBE", switch_sim_slot: "SWITCH SIM",
  clear_rf_locks: "RF AUTO", modem_reset: "MODEM RST", run_speedtest: "SPEEDTEST",
  cycle_charge_preset: "CHARGE CAP", toggle_top_up: "TOP-UP 100%",
  toggle_lcd_stealth: "LCD STEALTH", reboot_router: "REBOOT",
};

const LCD_COMMANDS = new Set(["nav_next", "nav_prev", "confirm", "nav_home", "screen_sleep", "cycle_wifi_qr", "toggle_signal_finder"]);

const PRESETS = {
  stock: [false, { power_short: "none", power_double: "none", power_long: "none", side_short: "nav_next", side_double: "nav_prev", side_long: "confirm", chord_short: "none", chord_long: "none" }],
  two_button_nav: [true, { power_short: "nav_prev", power_double: "screen_sleep", power_long: "screen_sleep", side_short: "nav_next", side_double: "nav_prev", side_long: "toggle_signal_finder", chord_short: "confirm", chord_long: "clear_rf_locks" }],
  field_shortcuts: [true, { power_short: "nav_prev", power_double: "screen_sleep", power_long: "screen_sleep", side_short: "nav_next", side_double: "cycle_charge_preset", side_long: "toggle_tailscale", chord_short: "confirm", chord_long: "toggle_wifi_ap" }],
};

const TIMING_BOUNDS = [["hold_ms", 500, 2500], ["double_tap_ms", 180, 600], ["chord_window_ms", 80, 450], ["poweroff_hold_ms", 3000, 6000]];

function inferPreset(bindings, interceptPower) {
  for (const [name, [reqIntercept, map]] of Object.entries(PRESETS)) {
    if (interceptPower === reqIntercept && VALID_TRIGGERS.every((t) => bindings[t] === map[t])) return name;
  }
  return "custom";
}

export function handleControlsDemoRoute(method, urlPath, body, state, res, sendJson) {
  if (method === "GET" && urlPath === "/api/controls") return sendOk(sendJson, res, state.controls);

  if (method === "PUT" && urlPath === "/api/controls") {
    const prev = state.controls;
    let nextBindings = { ...prev.bindings };
    let nextIntercept = prev.intercept_power_button;
    let nextTiming = { ...prev.timing };

    if (body.preset && !body.bindings) {
      if (Object.hasOwn(PRESETS, body.preset)) {
        [nextIntercept, nextBindings] = [PRESETS[body.preset][0], { ...PRESETS[body.preset][1] }];
      } else if (body.preset !== "custom") {
        return badReq(sendJson, res, `unknown preset '${String(body.preset)}'`);
      }
    }
    if (body.bindings != null) {
      if (typeof body.bindings !== "object") return badReq(sendJson, res, "bindings must be an object");
      for (const t of VALID_TRIGGERS) {
        const act = body.bindings[t];
        if (!Object.hasOwn(ACTION_SHORT_LABELS, act)) return badReq(sendJson, res, `invalid action for ${t}: '${String(act)}'`);
        nextBindings[t] = act;
      }
    }
    if (typeof body.intercept_power_button === "boolean") nextIntercept = body.intercept_power_button;
    if (body.timing != null) {
      if (typeof body.timing !== "object") return badReq(sendJson, res, "timing must be an object");
      nextTiming = {};
      for (const [k, min, max] of TIMING_BOUNDS) {
        const v = body.timing[k];
        if (!Number.isInteger(v) || v < min || v > max) return badReq(sendJson, res, `${k} must be an integer between ${min} and ${max}`);
        nextTiming[k] = v;
      }
    }
    state.controls = {
      preset: inferPreset(nextBindings, nextIntercept),
      intercept_power_button: nextIntercept,
      bindings: nextBindings,
      timing: nextTiming,
      runtime: { ...prev.runtime, grab_active: Boolean(prev.runtime.evdev_available && prev.runtime.uinput_available && nextIntercept) },
    };
    return sendOk(sendJson, res, state.controls);
  }

  if (method === "POST" && urlPath === "/api/controls/simulate") {
    const trigger = String(body.trigger ?? "");
    if (!VALID_TRIGGERS.includes(trigger)) return badReq(sendJson, res, `invalid trigger '${trigger}'`);
    const controls = state.controls;
    if (POWER_INTERCEPT_TRIGGERS.has(trigger) && !controls.intercept_power_button) {
      return sendOk(sendJson, res, { ok: true, trigger, action: "none", executed: false, feedback: "Stock passthrough active (Power button not intercepted)", lcd_command: null });
    }
    const action = controls.bindings[trigger] ?? "none";
    const shortLabel = ACTION_SHORT_LABELS[action] ?? action;
    const executed = action !== "none" && !body.dry_run;
    const feedback = action === "none" ? "No action bound to this trigger" : body.dry_run ? `Dry run: ${shortLabel}` : shortLabel;
    Object.assign(controls.runtime, { last_trigger: trigger, last_action: action, last_feedback: feedback, last_event_at: nowIso() });
    return sendOk(sendJson, res, { ok: true, trigger, action, executed, feedback, lcd_command: LCD_COMMANDS.has(action) ? action : null });
  }
  return false;
}
