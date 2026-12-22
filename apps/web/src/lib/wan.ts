import { ApiRequestError } from "@/api/client";
import type {
  EthernetRole,
  UsbRole,
  WanActiveSource,
  WanHealth,
  WanMode,
  WanProbeConfig,
  WanSource,
  WanStatus,
  WifiBand,
  WifiConcurrencyMode,
  WifiScanNetwork,
  WifiSecurity,
} from "@/api/types";
import type { StatusTone } from "@/components/shared";

export {
  DEFAULT_ETHERNET_IP,
  type EthernetIpDraft,
  ethernetIpToDraft,
  isEthernetIpEqual,
  validateEthernetIpDraft,
  validateUnicastMac,
} from "@/lib/wanValidation";

export const WAN_SOURCE_META: Record<WanSource, { label: string; shortLabel: string; description: string }> =
  {
    ethernet: {
      label: "USB-C Ethernet",
      shortLabel: "Ethernet",
      description: "Wired upstream via USB-C Ethernet adapter.",
    },
    wifi: {
      label: "Wi-Fi Repeater",
      shortLabel: "Wi-Fi",
      description: "Upstream hotspot or hotel Wi-Fi.",
    },
    cellular: {
      label: "Cellular",
      shortLabel: "Cellular",
      description: "Built-in cellular modem data connection.",
    },
  };

export const WAN_MODE_OPTIONS: ReadonlyArray<{
  value: WanMode;
  label: string;
  description: string;
}> = [
  {
    value: "auto_failover",
    label: "Auto Failover",
    description: "Uses the highest-priority healthy uplink and keeps idle Wi-Fi asleep.",
  },
  {
    value: "cellular_only",
    label: "Cellular Only",
    description: "Pins internet traffic to cellular and pauses Wi-Fi repeater scanning.",
  },
  {
    value: "wifi_only",
    label: "Wi-Fi Only",
    description: "Routes exclusively through Wi-Fi without falling back to cellular.",
  },
  {
    value: "ethernet_only",
    label: "Ethernet Only",
    description: "Requires USB-C Ethernet in WAN In role and disables automatic fallback.",
  },
];

export function formatWanActiveLabel(
  source: WanActiveSource | null | undefined,
  networkMode?: string | null,
): string {
  switch (source) {
    case "ethernet":
      return "Ethernet";
    case "wifi":
      return "Wi-Fi";
    case "cellular": {
      const mode = networkMode?.trim();
      if (!mode) return "Cellular";
      if (/5g|\bnr\b/i.test(mode)) return "5G";
      if (/lte|4g/i.test(mode)) return "4G LTE";
      if (/umts|wcdma|hspa|3g/i.test(mode)) return "3G";
      if (/gsm|edge|gprs|2g/i.test(mode)) return "2G";
      return "Cellular";
    }
    case "none":
      return "None";
    default:
      return "Unknown";
  }
}

export function formatWanActiveFullLabel(source: WanActiveSource, networkMode?: string | null): string {
  switch (source) {
    case "ethernet":
      return "USB-C Ethernet";
    case "wifi":
      return "Wi-Fi Repeater";
    case "cellular": {
      const rat = formatWanActiveLabel("cellular", networkMode);
      return rat === "Cellular" ? "Cellular" : `${rat} Cellular`;
    }
    case "none":
      return "No Active WAN";
  }
}

export function formatWanHealth(health: WanHealth): { label: string; tone: StatusTone } {
  switch (health) {
    case "healthy":
      return { label: "Healthy", tone: "good" };
    case "captive_portal":
      return { label: "Captive Portal", tone: "warn" };
    case "no_internet":
      return { label: "No Internet", tone: "bad" };
    case "link_down":
      return { label: "Link Down", tone: "neutral" };
    case "disabled":
      return { label: "Disabled", tone: "neutral" };
    case "unknown":
      return { label: "Checking", tone: "neutral" };
  }
}

export function formatConcurrencyMode(mode: WifiConcurrencyMode): {
  label: string;
  detail: string;
  tone: StatusTone;
} {
  switch (mode) {
    case "dbdc":
      return {
        label: "DBDC",
        detail: "Opposite bands",
        tone: "good",
      };
    case "scc":
      return {
        label: "SCC",
        detail: "Same-channel share",
        tone: "warn",
      };
    case "mcc":
      return {
        label: "MCC",
        detail: "Multi-channel share",
        tone: "warn",
      };
    case "idle":
      return {
        label: "Idle",
        detail: "Full ap0 airtime",
        tone: "neutral",
      };
  }
}

export function formatUsbRole(role: UsbRole): string {
  switch (role) {
    case "dfp":
      return "Host (DFP)";
    case "ufp":
      return "Device (UFP)";
    case "none":
      return "Disconnected";
  }
}

export function formatBandLabel(band: WifiBand | null | undefined): string {
  if (band === "2.4ghz") return "2.4 GHz";
  if (band === "5ghz") return "5 GHz";
  return "--";
}

export function formatSecurityLabel(security: WifiSecurity): string {
  switch (security) {
    case "open":
      return "Open";
    case "wep":
      return "WEP";
    case "wpa2":
      return "WPA2";
    case "wpa3":
      return "WPA3";
    case "wpa2_wpa3":
      return "WPA2/WPA3";
    case "enterprise":
      return "Enterprise";
  }
}

export function isValidWanPriority(priority: readonly WanSource[]): boolean {
  if (priority.length !== 3) return false;
  return new Set(priority).size === 3;
}

export function movePriorityItem(
  priority: readonly WanSource[],
  index: number,
  direction: -1 | 1,
): WanSource[] {
  const target = index + direction;
  if (index < 0 || index >= priority.length || target < 0 || target >= priority.length) {
    return [...priority];
  }
  const next = [...priority];
  const current = next[index];
  next[index] = next[target];
  next[target] = current;
  return next;
}

export function canSetWanMode(
  mode: WanMode,
  ethernetRole: EthernetRole,
): { allowed: boolean; reason?: string } {
  if (mode === "ethernet_only" && ethernetRole === "lan_tether") {
    return {
      allowed: false,
      reason: "Switch eth0 back to WAN In before locking WAN mode to Ethernet Only.",
    };
  }
  return { allowed: true };
}

export function canSwitchEthernetRole(
  mode: WanMode,
  role: EthernetRole,
): { allowed: boolean; reason?: string } {
  if (role === "lan_tether" && mode === "ethernet_only") {
    return {
      allowed: false,
      reason: "WAN mode is locked to Ethernet Only. Choose Auto Failover or another mode first.",
    };
  }
  return { allowed: true };
}

export const DEFAULT_WAN_PROBE: WanProbeConfig = {
  targets: ["1.1.1.1:443", "9.9.9.9:443"],
  interval_s: 15,
  timeout_ms: 3000,
  fail_threshold: 3,
  recover_threshold: 2,
  max_rtt_ms: 300,
  max_loss_pct: 15,
  quality_degrade_enabled: true,
};

export interface WanProbeDraft {
  targetsText: string;
  intervalS: string;
  timeoutMs: string;
  failThreshold: string;
  recoverThreshold: string;
  maxRttMs: string;
  maxLossPct: string;
  qualityDegradeEnabled: boolean;
}

const IPV4_PORT_RE = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3}):(\d{1,5})$/;

export function parseProbeTargets(raw: string): string[] {
  return raw
    .split(/[\s,]+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

function isValidIpv4Port(entry: string): boolean {
  const match = IPV4_PORT_RE.exec(entry);
  if (!match) return false;
  for (let i = 1; i <= 4; i += 1) {
    const part = match[i];
    if (part.length > 1 && part.startsWith("0")) return false;
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) return false;
  }
  const portPart = match[5];
  if (portPart.length > 1 && portPart.startsWith("0")) return false;
  const port = Number(portPart);
  return Number.isInteger(port) && port >= 1 && port <= 65535;
}

function parseIntInRange(raw: string, label: string, min: number, max: number): number | string {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return `${label} must be a whole number (${min} to ${max}).`;
  const val = Number(trimmed);
  if (!Number.isInteger(val) || val < min || val > max) {
    return `${label} must be between ${min} and ${max}.`;
  }
  return val;
}

export function validateWanProbeDraft(
  draft: WanProbeDraft,
): { ok: true; value: WanProbeConfig } | { ok: false; error: string } {
  const targets = parseProbeTargets(draft.targetsText);
  if (targets.length < 1 || targets.length > 5) {
    return { ok: false, error: "Enter 1 to 5 IPv4 probe targets (ip:port)." };
  }
  const badTarget = targets.find((t) => !isValidIpv4Port(t));
  if (badTarget) {
    return { ok: false, error: `Invalid probe target "${badTarget}". Use IPv4 ip:port.` };
  }
  const interval = parseIntInRange(draft.intervalS, "Interval (s)", 5, 300);
  if (typeof interval === "string") return { ok: false, error: interval };
  const timeout = parseIntInRange(draft.timeoutMs, "Timeout (ms)", 500, 10000);
  if (typeof timeout === "string") return { ok: false, error: timeout };
  const failThreshold = parseIntInRange(draft.failThreshold, "Fail threshold", 1, 10);
  if (typeof failThreshold === "string") return { ok: false, error: failThreshold };
  const recoverThreshold = parseIntInRange(draft.recoverThreshold, "Recover threshold", 1, 10);
  if (typeof recoverThreshold === "string") return { ok: false, error: recoverThreshold };
  const maxRttMs = parseIntInRange(draft.maxRttMs, "Max RTT (ms)", 50, 5000);
  if (typeof maxRttMs === "string") return { ok: false, error: maxRttMs };
  const maxLossPct = parseIntInRange(draft.maxLossPct, "Max packet loss (%)", 1, 100);
  if (typeof maxLossPct === "string") return { ok: false, error: maxLossPct };
  return {
    ok: true,
    value: {
      targets,
      interval_s: interval,
      timeout_ms: timeout,
      fail_threshold: failThreshold,
      recover_threshold: recoverThreshold,
      max_rtt_ms: maxRttMs,
      max_loss_pct: maxLossPct,
      quality_degrade_enabled: draft.qualityDegradeEnabled,
    },
  };
}

export function isWanProbeEqual(a: WanProbeConfig, b: WanProbeConfig): boolean {
  if (
    a.interval_s !== b.interval_s ||
    a.timeout_ms !== b.timeout_ms ||
    a.fail_threshold !== b.fail_threshold ||
    a.recover_threshold !== b.recover_threshold ||
    (a.max_rtt_ms ?? DEFAULT_WAN_PROBE.max_rtt_ms) !== (b.max_rtt_ms ?? DEFAULT_WAN_PROBE.max_rtt_ms) ||
    (a.max_loss_pct ?? DEFAULT_WAN_PROBE.max_loss_pct) !==
      (b.max_loss_pct ?? DEFAULT_WAN_PROBE.max_loss_pct) ||
    (a.quality_degrade_enabled ?? DEFAULT_WAN_PROBE.quality_degrade_enabled) !==
      (b.quality_degrade_enabled ?? DEFAULT_WAN_PROBE.quality_degrade_enabled) ||
    a.targets.length !== b.targets.length
  ) {
    return false;
  }
  return a.targets.every((target, idx) => target === b.targets[idx]);
}

export function probeToDraft(probe: WanProbeConfig): WanProbeDraft {
  return {
    targetsText: probe.targets.join(", "),
    intervalS: String(probe.interval_s),
    timeoutMs: String(probe.timeout_ms),
    failThreshold: String(probe.fail_threshold),
    recoverThreshold: String(probe.recover_threshold),
    maxRttMs: String(probe.max_rtt_ms ?? DEFAULT_WAN_PROBE.max_rtt_ms ?? 300),
    maxLossPct: String(probe.max_loss_pct ?? DEFAULT_WAN_PROBE.max_loss_pct ?? 15),
    qualityDegradeEnabled: probe.quality_degrade_enabled ?? DEFAULT_WAN_PROBE.quality_degrade_enabled ?? true,
  };
}

export function isWanPolicyDirty(
  current: WanStatus,
  draft: {
    mode: WanMode;
    priority: readonly WanSource[];
    autoJoin: boolean;
    probe?: WanProbeConfig;
  },
): boolean {
  if (current.mode !== draft.mode) return true;
  if (current.auto_join_saved_wifi !== draft.autoJoin) return true;
  if (current.priority.length !== draft.priority.length) return true;
  if (current.priority.some((item, idx) => item !== draft.priority[idx])) return true;
  if (draft.probe && !isWanProbeEqual(current.probe ?? DEFAULT_WAN_PROBE, draft.probe)) return true;
  return false;
}

export function formatCountdownSeconds(totalSeconds: number): string {
  const clamped = Math.max(0, Math.floor(totalSeconds));
  const mins = Math.floor(clamped / 60);
  const secs = clamped % 60;
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

export function sortScanNetworks(networks: readonly WifiScanNetwork[]): WifiScanNetwork[] {
  const sorted = [...networks].sort((a, b) => {
    if (a.saved !== b.saved) return a.saved ? -1 : 1;
    if (a.dbdc_preferred !== b.dbdc_preferred) return a.dbdc_preferred ? -1 : 1;
    return b.rssi_dbm - a.rssi_dbm;
  });
  const seen = new Set<string>();
  return sorted.filter((net) => {
    if (seen.has(net.ssid)) return false;
    seen.add(net.ssid);
    return true;
  });
}

export function isSafePortalUrl(raw: string | null | undefined): raw is string {
  if (!raw) return false;
  try {
    const parsed = new URL(raw.trim());
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

export function formatWanErrorMessage(err: unknown, fallback: string): string {
  if (err instanceof ApiRequestError) {
    if (err.status === 409) {
      return err.message || "Action conflicts with the current WAN mode or Ethernet role.";
    }
    return err.message || fallback;
  }
  return err instanceof Error ? err.message : fallback;
}
