import type {
  ControlAction,
  ControlBindings,
  ControlsPreset,
  ControlsState,
  ControlTiming,
  ControlTrigger,
} from "@/api/types";

export type ControlActionCategory =
  "LCD Navigation" | "Network & Privacy" | "Cellular & Troubleshooting" | "Power & System";

export type ControlHotspotId = "power" | "side" | "chord";

export interface ControlActionMeta {
  id: ControlAction;
  label: string;
  shortLabel: string;
  category: ControlActionCategory;
  description: string;
  destructive?: boolean;
}

export type SelectableControlsPreset = Exclude<ControlsPreset, "custom">;

export interface ControlPresetMeta {
  id: SelectableControlsPreset;
  title: string;
  shortLabel: string;
  subtitle: string;
  recommended?: boolean;
  interceptPowerButton: boolean;
  bindings: ControlBindings;
}

export interface ControlTriggerMeta {
  id: ControlTrigger;
  label: string;
  gestureHint: string;
}

export interface ControlHotspotMeta {
  id: ControlHotspotId;
  title: string;
  shortTitle: string;
  hardwareCode: string;
  requiresPowerIntercept: boolean;
  triggers: readonly ControlTriggerMeta[];
}

export const ACTION_CATEGORIES: readonly ControlActionCategory[] = [
  "LCD Navigation",
  "Network & Privacy",
  "Cellular & Troubleshooting",
  "Power & System",
];

// Format: id\tlabel\tshortLabel\tcategoryIdx\tdescription\tdestructive(1)
const RAW_ACTIONS = `
none\tDisabled (No Action)\tDISABLED\t0\tLeaves this gesture unassigned so accidental presses do nothing.
nav_next\tNext Screen / Item\tNEXT\t0\tAdvances the front 240x320 LCD to the next screen or menu option.
nav_prev\tPrevious Screen / Item\tPREV\t0\tMoves the front 240x320 LCD back to the previous screen or option.
confirm\tConfirm / Select\tOK\t0\tConfirms the highlighted item or action on the front LCD.
nav_home\tJump to Home Screen\tHOME\t0\tReturns the front LCD directly to the primary 5G status screen.
screen_sleep\tSleep / Wake Screen\tSLEEP\t0\tTurns the front LCD off immediately or wakes it from sleep.
cycle_wifi_qr\tShow Wi-Fi QR Code\tWIFI QR\t0\tJumps directly to the Wi-Fi SoftAP QR code screen for quick sharing.
toggle_signal_finder\tToggle Signal Finder\tFINDER\t0\tStarts or stops the live RSRP / SINR antenna aiming screen.
toggle_tailscale\tToggle Tailscale VPN\tTAILSCALE\t1\tBrings the userspace Tailscale mesh tunnel up or down.
toggle_wireguard\tToggle WireGuard VPN\tWIREGUARD\t1\tConnects or disconnects the active WireGuard VPN tunnel.
toggle_doh\tToggle Encrypted DNS (DoH)\tDOH DNS\t1\tEnables or pauses local DNS-over-HTTPS interception.
toggle_wifi_ap\tToggle Wi-Fi Hotspot AP\tWIFI AP\t1\tTurns the local 5 GHz / 2.4 GHz Wi-Fi hotspot on or off.
wan_reprobe\tRe-probe Active WAN\tWAN PROBE\t1\tTriggers an immediate Multi-WAN health check across active uplinks.
switch_sim_slot\tSwitch SIM / eSIM Slot\tSWITCH SIM\t2\tToggles active cellular registration between Physical SIM and eSIM.
clear_rf_locks\tReset Band & Cell Locks\tRF AUTO\t2\tClears manual PCI / EARFCN / band locks and restores automatic 5G/LTE selection.
modem_reset\tReset Cellular Modem\tMODEM RST\t2\tCycles the cellular radio (AT+CFUN) to recover from a stuck carrier session.\t1
run_speedtest\tRun Quick Speedtest\tSPEEDTEST\t2\tRuns a short throughput and latency check over the active uplink.
cycle_charge_preset\tCycle Charge Cap Preset\tCHARGE CAP\t3\tRotates Smart Charging battery care cap (50%, 80%, 100%).
toggle_top_up\tToggle 100% Top-Up Charge\tTOP-UP 100%\t3\tTemporarily overrides the Smart Charging cap for a one-time full charge.
toggle_lcd_stealth\tToggle LCD Stealth Mode\tLCD STEALTH\t3\tKeeps the front display dark in dim rooms until explicitly woken.
reboot_router\tReboot Router\tREBOOT\t3\tSchedules a full LA7-5G system reboot (briefly drops all connections).\t1
`.trim();

export const CONTROL_ACTIONS: readonly ControlActionMeta[] = RAW_ACTIONS.split("\n").map((line) => {
  const [id, label, shortLabel, catIdx, description, dest] = line.split("\t");
  return {
    id: id as ControlAction,
    label,
    shortLabel,
    category: ACTION_CATEGORIES[Number(catIdx)],
    description,
    ...(dest ? { destructive: true } : {}),
  };
});

export const ACTION_META_BY_ID: Record<ControlAction, ControlActionMeta> = Object.fromEntries(
  CONTROL_ACTIONS.map((item) => [item.id, item]),
) as Record<ControlAction, ControlActionMeta>;

export const ACTIONS_BY_CATEGORY = ACTION_CATEGORIES.map((category) => ({
  category,
  actions: CONTROL_ACTIONS.filter((a) => a.category === category),
}));

const BINDING_KEYS: readonly (keyof ControlBindings)[] = [
  "power_short",
  "power_double",
  "power_long",
  "side_short",
  "side_double",
  "side_long",
  "chord_short",
  "chord_long",
];

const mkBindings = (csv: string) =>
  Object.fromEntries(csv.split(",").map((v, i) => [BINDING_KEYS[i], v])) as ControlBindings;

export const STOCK_BINDINGS = mkBindings("none,none,none,nav_next,nav_prev,confirm,none,none");
export const TWO_BUTTON_NAV_BINDINGS = mkBindings(
  "nav_prev,screen_sleep,screen_sleep,nav_next,nav_prev,toggle_signal_finder,confirm,clear_rf_locks",
);
export const FIELD_SHORTCUTS_BINDINGS = mkBindings(
  "nav_prev,screen_sleep,screen_sleep,nav_next,cycle_charge_preset,toggle_tailscale,confirm,toggle_wifi_ap",
);

export const SELECTABLE_PRESETS: readonly ControlPresetMeta[] = [
  {
    id: "stock",
    title: "Classic 1-Button",
    shortLabel: "1-Button Stock",
    subtitle: "Side button navigates; Power stays stock Android sleep/wake.",
    interceptPowerButton: false,
    bindings: STOCK_BINDINGS,
  },
  {
    id: "two_button_nav",
    title: "Two-Button D-Pad",
    shortLabel: "2-Button D-Pad",
    subtitle: "Power = Prev, Side = Next, Both = OK / Confirm.",
    recommended: true,
    interceptPowerButton: true,
    bindings: TWO_BUTTON_NAV_BINDINGS,
  },
  {
    id: "field_shortcuts",
    title: "Field Shortcuts",
    shortLabel: "Field Shortcuts",
    subtitle: "Two-button D-Pad plus quick Tailscale, Charge Cap, and Wi-Fi AP toggles.",
    interceptPowerButton: true,
    bindings: FIELD_SHORTCUTS_BINDINGS,
  },
];

const STD_TRIGGERS = (p: "power" | "side"): ControlTriggerMeta[] => [
  { id: `${p}_short`, label: "Tap", gestureHint: "Single press while screen is awake" },
  { id: `${p}_double`, label: "Double-Tap", gestureHint: "Two quick presses within window" },
  { id: `${p}_long`, label: "Hold", gestureHint: "Press and hold past hold threshold" },
];

export const CONTROL_HOTSPOTS: readonly ControlHotspotMeta[] = [
  {
    id: "power",
    title: "Power Button (Top)",
    shortTitle: "Power (Top)",
    hardwareCode: "KEY_POWER 116",
    requiresPowerIntercept: true,
    triggers: STD_TRIGGERS("power"),
  },
  {
    id: "chord",
    title: "Both Buttons (Chord)",
    shortTitle: "Both (Chord)",
    hardwareCode: "POWER + SIDE",
    requiresPowerIntercept: true,
    triggers: [
      {
        id: "chord_short",
        label: "Press Both Together",
        gestureHint: "Simultaneous tap within chord window",
      },
      { id: "chord_long", label: "Hold Both Together", gestureHint: "Hold both buttons past hold threshold" },
    ],
  },
  {
    id: "side",
    title: "Side Button (Bottom)",
    shortTitle: "Side (Bottom)",
    hardwareCode: "KEY_VOL_DN 114",
    requiresPowerIntercept: false,
    triggers: STD_TRIGGERS("side"),
  },
];

export const HOTSPOT_BY_ID: Record<ControlHotspotId, ControlHotspotMeta> = Object.fromEntries(
  CONTROL_HOTSPOTS.map((h) => [h.id, h]),
) as Record<ControlHotspotId, ControlHotspotMeta>;

export function triggerToHotspot(trigger: ControlTrigger): ControlHotspotId {
  return trigger.startsWith("power_") ? "power" : trigger.startsWith("side_") ? "side" : "chord";
}

export function bindingsEqual(a: ControlBindings, b: ControlBindings): boolean {
  return BINDING_KEYS.every((k) => a[k] === b[k]);
}

export function getPresetDefaults(preset: SelectableControlsPreset) {
  const match = SELECTABLE_PRESETS.find((p) => p.id === preset) ?? SELECTABLE_PRESETS[0];
  return { intercept_power_button: match.interceptPowerButton, bindings: { ...match.bindings } };
}

export function inferControlsPreset(
  bindings: ControlBindings,
  interceptPowerButton: boolean,
): ControlsPreset {
  const hit = SELECTABLE_PRESETS.find(
    (p) => p.interceptPowerButton === interceptPowerButton && bindingsEqual(bindings, p.bindings),
  );
  return hit ? hit.id : "custom";
}

const PRESET_BADGE: Record<ControlsPreset, string> = {
  stock: "1-Button Stock",
  two_button_nav: "2-Button D-Pad",
  field_shortcuts: "Field Shortcuts",
  custom: "Custom Map",
};

export function formatControlsPresetBadge(preset?: ControlsPreset | null): string {
  return preset ? PRESET_BADGE[preset] : "Button Remap";
}

export function summarizeHotspot(
  hotspotId: ControlHotspotId,
  bindings: ControlBindings,
  interceptPowerButton: boolean,
): string {
  if (hotspotId === "power") {
    if (!interceptPowerButton) return "Stock Sleep / Wake";
    return `Tap ${ACTION_META_BY_ID[bindings.power_short].shortLabel} · Hold ${ACTION_META_BY_ID[bindings.power_long].shortLabel}`;
  }
  if (hotspotId === "side") {
    return `Tap ${ACTION_META_BY_ID[bindings.side_short].shortLabel} · Hold ${ACTION_META_BY_ID[bindings.side_long].shortLabel}`;
  }
  if (!interceptPowerButton) return "Inactive in Stock";
  const tap = ACTION_META_BY_ID[bindings.chord_short].shortLabel;
  const hold = ACTION_META_BY_ID[bindings.chord_long].shortLabel;
  return hold === "DISABLED" ? `Press ${tap}` : `Press ${tap} · Hold ${hold}`;
}

export interface TimingDraft {
  holdMs: string;
  doubleTapMs: string;
  chordWindowMs: string;
  poweroffHoldMs: string;
}

export function timingToDraft(timing: ControlTiming): TimingDraft {
  return {
    holdMs: String(timing.hold_ms),
    doubleTapMs: String(timing.double_tap_ms),
    chordWindowMs: String(timing.chord_window_ms),
    poweroffHoldMs: String(timing.poweroff_hold_ms),
  };
}

export const TIMING_BOUNDS = {
  holdMs: { min: 500, max: 2500, label: "Hold Threshold" },
  doubleTapMs: { min: 180, max: 600, label: "Double-Tap Window" },
  chordWindowMs: { min: 80, max: 450, label: "Chord Window" },
  poweroffHoldMs: { min: 3000, max: 6000, label: "Hardware Power-Off Hold" },
} as const;

export function validateTimingDraft(
  draft: TimingDraft,
): { ok: true; value: ControlTiming } | { ok: false; error: string } {
  const specs = [
    ["hold_ms", draft.holdMs, TIMING_BOUNDS.holdMs],
    ["double_tap_ms", draft.doubleTapMs, TIMING_BOUNDS.doubleTapMs],
    ["chord_window_ms", draft.chordWindowMs, TIMING_BOUNDS.chordWindowMs],
    ["poweroff_hold_ms", draft.poweroffHoldMs, TIMING_BOUNDS.poweroffHoldMs],
  ] as const;
  const out: Partial<ControlTiming> = {};
  for (const [key, raw, b] of specs) {
    const trimmed = raw.trim();
    if (!/^\d+$/.test(trimmed))
      return { ok: false, error: `${b.label} must be a whole number in milliseconds.` };
    const n = Number.parseInt(trimmed, 10);
    if (n < b.min || n > b.max)
      return { ok: false, error: `${b.label} must be between ${b.min} and ${b.max} ms.` };
    out[key] = n;
  }
  return { ok: true, value: out as ControlTiming };
}

export function isControlsDirty(
  server: ControlsState | undefined,
  draft: { interceptPowerButton: boolean; bindings: ControlBindings; timing: ControlTiming },
): boolean {
  if (!server) return false;
  return (
    server.intercept_power_button !== draft.interceptPowerButton ||
    !bindingsEqual(server.bindings, draft.bindings) ||
    server.timing.hold_ms !== draft.timing.hold_ms ||
    server.timing.double_tap_ms !== draft.timing.double_tap_ms ||
    server.timing.chord_window_ms !== draft.timing.chord_window_ms ||
    server.timing.poweroff_hold_ms !== draft.timing.poweroff_hold_ms
  );
}
