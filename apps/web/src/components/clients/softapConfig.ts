import type { SoftApBand, SoftApConfig, SoftApUpdateRequest } from "@/api/types";

export type SoftApSecurityType = SoftApConfig["security_type"];
export type SoftApTxPower = SoftApConfig["tx_power"];
export type SoftApChannelWidth = SoftApConfig["channel_width"];
export type SoftApHwMode = SoftApConfig["hw_mode"];
export type SoftApAutoShutdownMinutes = SoftApConfig["auto_shutdown_minutes"];

export const CHANNELS_24GHZ = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13] as const;
export const CHANNELS_5GHZ = [36, 40, 44, 48, 149, 153, 157, 161] as const;

export const SOFTAP_SECURITY_OPTIONS: ReadonlyArray<{ value: SoftApSecurityType; label: string }> = [
  { value: "open", label: "Open" },
  { value: "wpa2", label: "WPA2-PSK" },
  { value: "wpa2_wpa3", label: "WPA2/WPA3 Transition" },
  { value: "wpa3", label: "WPA3-SAE" },
];

export const SOFTAP_BAND_OPTIONS: ReadonlyArray<{ value: SoftApBand; label: string }> = [
  { value: "5ghz", label: "5 GHz" },
  { value: "2.4ghz", label: "2.4 GHz" },
  { value: "dual", label: "Dual" },
];

export const SOFTAP_CHANNEL_WIDTH_OPTIONS: ReadonlyArray<{ value: SoftApChannelWidth; label: string }> = [
  { value: "auto", label: "Auto" },
  { value: "20mhz", label: "20 MHz" },
  { value: "40mhz", label: "40 MHz" },
  { value: "80mhz", label: "80 MHz" },
];

export const SOFTAP_HW_MODE_OPTIONS: ReadonlyArray<{ value: SoftApHwMode; label: string }> = [
  { value: "auto", label: "Auto" },
  { value: "11n", label: "802.11n" },
  { value: "11ac", label: "802.11ac" },
  { value: "11ax", label: "802.11ax" },
];

export const SOFTAP_TX_POWER_OPTIONS: ReadonlyArray<{ value: SoftApTxPower; label: string }> = [
  { value: "low", label: "Low (15 dBm)" },
  { value: "normal", label: "Normal (18 dBm)" },
  { value: "max", label: "Max" },
];

export const SOFTAP_AUTO_SHUTDOWN_OPTIONS: ReadonlyArray<{
  value: SoftApAutoShutdownMinutes;
  label: string;
}> = [
  { value: 0, label: "Off" },
  { value: 10, label: "10 min" },
  { value: 20, label: "20 min" },
  { value: 30, label: "30 min" },
  { value: 60, label: "60 min" },
  { value: 120, label: "120 min" },
];

export const SOFTAP_COUNTRY_PRESETS: ReadonlyArray<{ value: string; label: string }> = [
  { value: "", label: "Default / None" },
  { value: "US", label: "US - United States" },
  { value: "CN", label: "CN - China" },
  { value: "GB", label: "GB - United Kingdom" },
  { value: "JP", label: "JP - Japan" },
  { value: "DE", label: "DE - Germany" },
  { value: "HK", label: "HK - Hong Kong" },
  { value: "SG", label: "SG - Singapore" },
  { value: "CA", label: "CA - Canada" },
  { value: "AU", label: "AU - Australia" },
];

export const FIXED_TX_POWER_NOTE =
  "Runtime TX power control requires a writable MT6635 driver interface (/proc/net/wlan/driver).";

const COUNTRY_CODE_RE = /^[A-Z]{2}$/;
const AUTO_SHUTDOWN_VALUES = new Set<number>([0, 10, 20, 30, 60, 120]);

export function getChannelsForBand(band: SoftApBand): number[] {
  if (band === "2.4ghz") return [0, ...CHANNELS_24GHZ];
  if (band === "5ghz") return [0, ...CHANNELS_5GHZ];
  return [0, ...CHANNELS_24GHZ, ...CHANNELS_5GHZ];
}

export function isChannelValidForBand(channel: number, band: SoftApBand): boolean {
  if (!Number.isInteger(channel)) return false;
  return getChannelsForBand(band).includes(channel);
}

export function isChannelWidthAllowedForBand(width: SoftApChannelWidth, band: SoftApBand): boolean {
  return !(band === "2.4ghz" && width === "80mhz");
}

export function isHwModeAllowedForBand(mode: SoftApHwMode, band: SoftApBand): boolean {
  return !(band === "2.4ghz" && mode === "11ac");
}

export function normalizeFieldsForBand(
  fields: { channel: number; channelWidth: SoftApChannelWidth; hwMode: SoftApHwMode },
  nextBand: SoftApBand,
): { channel: number; channelWidth: SoftApChannelWidth; hwMode: SoftApHwMode } {
  return {
    channel: isChannelValidForBand(fields.channel, nextBand) ? fields.channel : 0,
    channelWidth: isChannelWidthAllowedForBand(fields.channelWidth, nextBand) ? fields.channelWidth : "auto",
    hwMode: isHwModeAllowedForBand(fields.hwMode, nextBand) ? fields.hwMode : "auto",
  };
}

export function isValidSoftApPassphrase(value: string): boolean {
  if (value.length < 8 || value.length > 63) return false;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code > 0x7e) return false;
  }
  return true;
}

export function formatSoftApSecurityLabel(security: SoftApSecurityType): string {
  return SOFTAP_SECURITY_OPTIONS.find((opt) => opt.value === security)?.label ?? security;
}

export function formatChannelOptionLabel(channel: number): string {
  return channel === 0 ? "Auto (0)" : `Channel ${channel}`;
}

export function formatChannelWidthLabel(width: SoftApChannelWidth): string {
  return SOFTAP_CHANNEL_WIDTH_OPTIONS.find((opt) => opt.value === width)?.label ?? width;
}

export function formatHwModeLabel(mode: SoftApHwMode): string {
  return SOFTAP_HW_MODE_OPTIONS.find((opt) => opt.value === mode)?.label ?? mode;
}

export function formatTxPowerReadout(dbm: number | null | undefined): string | null {
  return typeof dbm === "number" && Number.isFinite(dbm) ? `${dbm} dBm` : null;
}

export function getCountryCodeOptions(
  currentCode: string | null | undefined,
): ReadonlyArray<{ value: string; label: string }> {
  const normalized = currentCode?.trim().toUpperCase() ?? "";
  if (!normalized || !COUNTRY_CODE_RE.test(normalized)) return SOFTAP_COUNTRY_PRESETS;
  if (SOFTAP_COUNTRY_PRESETS.some((opt) => opt.value === normalized)) return SOFTAP_COUNTRY_PRESETS;
  return [...SOFTAP_COUNTRY_PRESETS, { value: normalized, label: normalized }];
}

export interface SoftApFormDraft {
  enabled: boolean;
  ssid: string;
  passphrase: string;
  securityType: SoftApSecurityType;
  band: SoftApBand;
  channel: string;
  hidden: boolean;
  maxClients: string;
  apIsolate: boolean;
  autoShutdownMinutes: SoftApAutoShutdownMinutes;
  txPower: SoftApTxPower;
  channelWidth: SoftApChannelWidth;
  hwMode: SoftApHwMode;
  countryCode: string;
  bandwidth80mhz: boolean;
  autoCountry: boolean;
}

export function softApConfigToDraft(cfg: SoftApConfig): SoftApFormDraft {
  return {
    enabled: cfg.enabled,
    ssid: cfg.ssid,
    passphrase: "",
    securityType: cfg.security_type,
    band: cfg.band,
    channel: String(cfg.channel),
    hidden: cfg.hidden,
    maxClients: String(cfg.max_clients),
    apIsolate: cfg.ap_isolate,
    autoShutdownMinutes: AUTO_SHUTDOWN_VALUES.has(cfg.auto_shutdown_minutes) ? cfg.auto_shutdown_minutes : 0,
    txPower: cfg.tx_power,
    channelWidth: cfg.channel_width,
    hwMode: cfg.hw_mode,
    countryCode: cfg.country_code?.trim().toUpperCase() ?? "",
    bandwidth80mhz: cfg.bandwidth_80mhz ?? (cfg.channel_width === "80mhz" && cfg.band !== "2.4ghz"),
    autoCountry: cfg.auto_country ?? false,
  };
}

export function validateAndBuildSoftApRequest(
  draft: SoftApFormDraft,
  current: Pick<SoftApConfig, "security_type" | "passphrase" | "tx_power_supported">,
): { ok: true; value: SoftApUpdateRequest } | { ok: false; error: string } {
  const ssid = draft.ssid.trim();
  if (ssid.length < 1 || ssid.length > 32) {
    return { ok: false, error: "SSID must be between 1 and 32 characters." };
  }

  let passphraseField: string | undefined;
  if (draft.securityType === "open") {
    passphraseField = "";
  } else if (draft.passphrase.length > 0) {
    if (!isValidSoftApPassphrase(draft.passphrase)) {
      return { ok: false, error: "Passphrase must be 8 to 63 printable ASCII characters." };
    }
    passphraseField = draft.passphrase;
  } else if (current.security_type === "open" && !current.passphrase) {
    return { ok: false, error: "Enter an 8 to 63 character passphrase when enabling Wi-Fi security." };
  }

  const parsedChannel = Number.parseInt(draft.channel, 10);
  if (!Number.isFinite(parsedChannel) || !isChannelValidForBand(parsedChannel, draft.band)) {
    return { ok: false, error: "Select a valid channel for the chosen radio band." };
  }

  if (!isChannelWidthAllowedForBand(draft.channelWidth, draft.band)) {
    return { ok: false, error: "80 MHz channel width is only available on 5 GHz or Dual band." };
  }

  if (!isHwModeAllowedForBand(draft.hwMode, draft.band)) {
    return { ok: false, error: "802.11ac mode is only available on 5 GHz or Dual band." };
  }

  const parsedMax = Number.parseInt(draft.maxClients, 10);
  if (!Number.isFinite(parsedMax) || parsedMax < 1 || parsedMax > 32) {
    return { ok: false, error: "Max clients must be between 1 and 32." };
  }

  if (!AUTO_SHUTDOWN_VALUES.has(draft.autoShutdownMinutes)) {
    return { ok: false, error: "Select a valid Wi-Fi auto-sleep timer." };
  }

  const trimmedCountry = draft.countryCode.trim().toUpperCase();
  if (trimmedCountry.length > 0 && !COUNTRY_CODE_RE.test(trimmedCountry)) {
    return { ok: false, error: "Country code must be a 2-letter ISO code (for example US)." };
  }

  const value: SoftApUpdateRequest = {
    enabled: draft.enabled,
    ssid,
    security_type: draft.securityType,
    band: draft.band,
    channel: parsedChannel,
    hidden: draft.hidden,
    max_clients: parsedMax,
    ap_isolate: draft.apIsolate,
    auto_shutdown_minutes: draft.autoShutdownMinutes,
    channel_width: draft.channelWidth,
    hw_mode: draft.hwMode,
    country_code: trimmedCountry.length > 0 ? trimmedCountry : null,
    bandwidth_80mhz: draft.band === "2.4ghz" ? false : draft.bandwidth80mhz,
    auto_country: draft.autoCountry,
  };

  if (passphraseField !== undefined) {
    value.passphrase = passphraseField;
  }
  if (current.tx_power_supported) {
    value.tx_power = draft.txPower;
  }

  return { ok: true, value };
}
