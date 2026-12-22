import type { DeskChargePreset, SignalQuality, SseEvent, StockLcdMode, TelemetrySample } from "@/api/types";

export const STALE_WATCHDOG_MS = 5000;

export type SseParsedFrame =
  | { kind: "ping"; comment: string }
  | { kind: "event"; id: string; event: SseEvent["type"]; payload: SseEvent }
  | { kind: "unknown"; raw: string };

const KNOWN_SSE_TYPES = new Set<string>([
  "Telemetry",
  "Power",
  "Clients",
  "EsimProgress",
  "SmsReceived",
  "OtaState",
  "LcdSettings",
  "WanState",
  "ControlsEvent",
  "RouterAlert",
]);

const KNOWN_SIGNAL_QUALITIES: readonly SignalQuality[] = ["strong", "good", "fair", "weak"];
const KNOWN_LCD_MODES: readonly StockLcdMode[] = ["apps_lcd", "cn_kte_mifi", "off"];

export function classifyRsrp(rsrp: number): SignalQuality {
  if (!Number.isFinite(rsrp) || rsrp >= 0) return "weak";
  if (rsrp >= -85) return "strong";
  if (rsrp >= -95) return "good";
  if (rsrp >= -105) return "fair";
  return "weak";
}

export function normalizeSignalQuality(rsrp: number, raw?: string | null): SignalQuality {
  if (raw && (KNOWN_SIGNAL_QUALITIES as readonly string[]).includes(raw)) {
    return raw as SignalQuality;
  }
  return classifyRsrp(rsrp);
}

export function signalQualityLabel(quality: SignalQuality): string {
  switch (quality) {
    case "strong":
      return "Strong";
    case "good":
      return "Good";
    case "fair":
      return "Fair";
    case "weak":
      return "Weak";
  }
}

export function inferDeskChargePreset(enableSc: boolean, soc: number): DeskChargePreset {
  if (!enableSc) return "off";
  if (soc === 50) return "desk_50";
  if (soc === 60) return "desk_60";
  if (soc === 80) return "daily_80";
  return "custom";
}

export function normalizeStockLcdMode(raw?: string | null): StockLcdMode {
  if (raw && (KNOWN_LCD_MODES as readonly string[]).includes(raw)) {
    return raw as StockLcdMode;
  }
  return "apps_lcd";
}

export function safeEnumLabel(value: string | null | undefined, fallback = "Unknown"): string {
  if (!value) return fallback;
  return value.replace(/[_-]+/g, " ").replace(/\b\w/g, (ch) => ch.toUpperCase());
}

export function parseSseEventJson(rawJson: string): SseEvent | null {
  try {
    const parsed: unknown = JSON.parse(rawJson);
    if (typeof parsed !== "object" || parsed === null) return null;
    const candidate = parsed as { type?: unknown; data?: unknown };
    if (typeof candidate.type !== "string" || !KNOWN_SSE_TYPES.has(candidate.type)) {
      return null;
    }
    if (typeof candidate.data !== "object" || candidate.data === null) {
      return null;
    }
    return parsed as SseEvent;
  } catch {
    return null;
  }
}

export function parseSseText(raw: string): SseParsedFrame[] {
  const normalized = raw.replace(/\r\n/g, "\n");
  const blocks = normalized.split("\n\n");
  const frames: SseParsedFrame[] = [];

  for (const block of blocks) {
    const trimmed = block.trim();
    if (!trimmed) continue;

    const lines = block.split("\n");
    let id = "";
    let eventName = "";
    const dataLines: string[] = [];
    const comments: string[] = [];

    for (const line of lines) {
      if (line.startsWith(":")) {
        comments.push(line.slice(1).trim());
      } else if (line.startsWith("id:")) {
        id = line.slice(3).trim();
      } else if (line.startsWith("event:")) {
        eventName = line.slice(6).trim();
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice(5).trimStart());
      }
    }

    if (dataLines.length === 0) {
      if (comments.length > 0) {
        frames.push({ kind: "ping", comment: comments.join(" ") });
      }
      continue;
    }

    const payload = parseSseEventJson(dataLines.join("\n"));
    if (payload && (!eventName || eventName === payload.type)) {
      frames.push({ kind: "event", id, event: payload.type, payload });
    } else {
      frames.push({ kind: "unknown", raw: block });
    }
  }

  return frames;
}

export function findTelemetryGaps(samples: readonly TelemetrySample[], maxStepMs = 3500): number[] {
  const gapIndices: number[] = [];
  for (let i = 1; i < samples.length; i++) {
    const prev = Date.parse(samples[i - 1].timestamp);
    const curr = Date.parse(samples[i].timestamp);
    if (Number.isFinite(prev) && Number.isFinite(curr) && curr - prev > maxStepMs) {
      gapIndices.push(i);
    }
  }
  return gapIndices;
}

export function formatTimeShort(isoTimestamp: string): string {
  const d = new Date(isoTimestamp);
  if (Number.isNaN(d.getTime())) return isoTimestamp;
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}
