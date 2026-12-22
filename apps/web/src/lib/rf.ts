import type { CellLockRat, ModemThermalThrottle, RfAutoState, RfPreset } from "@/api/types";
import type { StatusTone } from "@/components/status";

export interface RfPresetOption {
  id: RfPreset;
  label: string;
  description: string;
}

export const RF_PRESET_OPTIONS: readonly RfPresetOption[] = [
  {
    id: "auto",
    label: "Automatic",
    description: "Best balance of speed and coverage",
  },
  {
    id: "5g_midband",
    label: "Fastest 5G",
    description: "Prefers high-speed 5G bands",
  },
  {
    id: "long_range",
    label: "Best Range",
    description: "Better indoor and rural reach",
  },
  {
    id: "cool_lte",
    label: "Cooler Operation",
    description: "Uses 4G LTE to reduce heat",
  },
] as const;

export function rfPresetLabel(preset: RfPreset | string): string {
  const hit = RF_PRESET_OPTIONS.find((item) => item.id === preset);
  return hit ? hit.label : preset;
}

export function rfScoreTone(score: number): StatusTone {
  if (!Number.isFinite(score)) return "neutral";
  if (score >= 70) return "good";
  if (score >= 45) return "warn";
  return "bad";
}

export function rfScoreLabel(score: number): string {
  if (!Number.isFinite(score)) return "Unknown";
  if (score >= 80) return "Excellent";
  if (score >= 65) return "Good";
  if (score >= 45) return "Fair";
  return "Poor";
}

export function isThermalThrottled(throttle: ModemThermalThrottle | null | undefined): boolean {
  if (!throttle) return false;
  return (
    throttle.tx_backoff_lte_db > 0 ||
    throttle.tx_backoff_nr_db > 0 ||
    throttle.ca_throttled ||
    throttle.scg_off ||
    throttle.pa_throttled
  );
}

export function thermalThrottleSeverity(
  throttle: ModemThermalThrottle | null | undefined,
): "bad" | "warn" | null {
  if (!throttle || !isThermalThrottled(throttle)) return null;
  if (
    throttle.pa_throttled ||
    throttle.scg_off ||
    throttle.tx_backoff_lte_db >= 6 ||
    throttle.tx_backoff_nr_db >= 6
  ) {
    return "bad";
  }
  return "warn";
}

export function thermalThrottleReasons(throttle: ModemThermalThrottle | null | undefined): string[] {
  if (!throttle) return [];
  const reasons: string[] = [];
  if (throttle.pa_throttled) reasons.push("PA Throttled");
  if (throttle.scg_off) reasons.push("NR SCG Disabled");
  if (throttle.ca_throttled) reasons.push("CA Throttled");
  if (throttle.tx_backoff_nr_db > 0) reasons.push(`NR TX -${throttle.tx_backoff_nr_db} dB`);
  if (throttle.tx_backoff_lte_db > 0) reasons.push(`LTE TX -${throttle.tx_backoff_lte_db} dB`);
  if (throttle.cooler_level_nr > 0) reasons.push(`NR Cooler L${throttle.cooler_level_nr}`);
  if (throttle.cooler_level_lte > 0) reasons.push(`LTE Cooler L${throttle.cooler_level_lte}`);
  return reasons;
}

export function normalizeCellLockRat(rat: string | null | undefined): CellLockRat | null {
  if (!rat) return null;
  const upper = rat.trim().toUpperCase();
  if (upper === "LTE" || upper === "4G" || upper === "EUTRA" || upper === "E-UTRA") return "LTE";
  if (upper === "NR" || upper === "5G" || upper === "5G_NR" || upper === "NR5G") return "NR";
  return null;
}

export function rfAutoStateMeta(state: RfAutoState): { label: string; tone: StatusTone } {
  switch (state) {
    case "disabled":
      return { label: "Off", tone: "neutral" };
    case "monitoring":
      return { label: "Active", tone: "good" };
    case "sweeping":
      return { label: "Optimizing", tone: "accent" };
    case "healing":
      return { label: "Recovering", tone: "warn" };
    case "rollback_pending":
      return { label: "Testing Change", tone: "warn" };
    case "paused_mobile":
      return { label: "Paused (Moving)", tone: "neutral" };
    case "paused_esim":
      return { label: "Paused (eSIM)", tone: "neutral" };
  }
}

export function isRfAutoActionable(
  state: RfAutoState | null | undefined,
): state is "sweeping" | "healing" | "rollback_pending" {
  return state === "sweeping" || state === "healing" || state === "rollback_pending";
}

export function formatSelfHealStage(stage: number): string {
  switch (stage) {
    case 0:
      return "Idle";
    case 1:
      return "Step 1 · 5G Reset";
    case 2:
      return "Step 2 · Data Reconnect";
    case 3:
      return "Step 3 · Radio Restart";
    default:
      return `Step ${stage}`;
  }
}

export function formatCaCarriers(carriersMhz: readonly number[], totalMhz: number): string {
  const validTotal = Number.isFinite(totalMhz) ? totalMhz : 0;
  if (carriersMhz.length === 0) {
    return validTotal > 0 ? `${validTotal.toFixed(0)} MHz` : "Single Carrier";
  }
  const breakdown = carriersMhz.map((w) => `${Number(w).toFixed(0)}`).join(" + ");
  const ccLabel = `${carriersMhz.length} CC`;
  return `${validTotal.toFixed(0)} MHz (${ccLabel}: ${breakdown})`;
}

export function formatSignalDelta(
  current: number,
  baseline: number | null,
  unit: string,
  decimals = 1,
): { label: string; tone: "good" | "bad" | "neutral" } {
  if (baseline === null || !Number.isFinite(current) || !Number.isFinite(baseline)) {
    return { label: `0${decimals > 0 ? `.${"0".repeat(decimals)}` : ""}${unit}`, tone: "neutral" };
  }
  const diff = current - baseline;
  const threshold = decimals > 0 ? 0.05 : 0.5;
  if (Math.abs(diff) < threshold) {
    return { label: `0${decimals > 0 ? `.${"0".repeat(decimals)}` : ""}${unit}`, tone: "neutral" };
  }
  const sign = diff > 0 ? "+" : "";
  return {
    label: `${sign}${diff.toFixed(decimals)}${unit}`,
    tone: diff > 0 ? "good" : "bad",
  };
}

export function formatRfEventKind(kind: string): string {
  switch (kind) {
    case "ca_verify":
      return "Multi-Band Boost";
    case "rf_map_cleared":
      return "Towers Reset";
    case "band_sweep":
    case "sweep":
      return "Signal Optimization";
    case "preset_applied":
    case "preset":
      return "Priority Changed";
    case "config_updated":
      return "Settings Updated";
    case "self_heal":
      return "Drop Recovery";
    case "rollback":
      return "Auto-Revert";
    case "rollback_armed":
      return "Testing Change";
    case "rollback_disarmed":
      return "Change Verified";
    default:
      return kind
        .replace(/[_-]+/g, " ")
        .replace(/\b\w/g, (ch) => ch.toUpperCase())
        .replace(/\b(Rf|Ca|Nr|Lte|Endc)\b/g, (m) => m.toUpperCase());
  }
}

export function formatCountdownClock(seconds: number): string {
  const clamped = Math.max(0, Math.floor(seconds));
  const mins = Math.floor(clamped / 60);
  const secs = clamped % 60;
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}
