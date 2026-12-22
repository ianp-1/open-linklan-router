import type { components } from "@/api/schema";
import { isValidIpAddress, isValidIpv4 } from "@/components/settings/diagnosticsHelpers";

type PortForwardProto = components["schemas"]["PortForwardProto"];
type PortForwardRule = components["schemas"]["PortForwardRule"];

export const MAX_CUSTOM_DNS_SERVERS = 4;

export function deriveIpv4HostPlaceholder(
  baseIp: string | null | undefined,
  hostOctet: number,
  fallback: string,
): string {
  if (!baseIp) return fallback;
  const trimmed = baseIp.trim();
  if (!isValidIpv4(trimmed)) return fallback;
  const parts = trimmed.split(".");
  return `${parts[0]}.${parts[1]}.${parts[2]}.${hostOctet}`;
}

export function isValidIpv4OrCidr(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed) return false;
  if (!trimmed.includes("/")) return isValidIpv4(trimmed);
  const parts = trimmed.split("/");
  if (parts.length !== 2) return false;
  const [ip, prefixRaw] = parts;
  if (!isValidIpv4(ip) || !/^\d{1,2}$/.test(prefixRaw)) return false;
  const prefix = Number(prefixRaw);
  return prefix >= 0 && prefix <= 32;
}

export function isValidPort(raw: string | number): boolean {
  const n = typeof raw === "number" ? raw : /^\d+$/.test(raw.trim()) ? Number(raw.trim()) : Number.NaN;
  return Number.isInteger(n) && n >= 1 && n <= 65535;
}

export function validateCustomDnsAdd(
  candidate: string,
  existing: readonly string[],
): { ok: true; value: string } | { ok: false; error: string } {
  const trimmed = candidate.trim();
  if (!isValidIpAddress(trimmed)) {
    return { ok: false, error: "Enter a valid IPv4 or IPv6 DNS server address." };
  }
  if (existing.length >= MAX_CUSTOM_DNS_SERVERS) {
    return { ok: false, error: `Maximum ${MAX_CUSTOM_DNS_SERVERS} custom DNS servers allowed.` };
  }
  if (existing.some((ip) => ip.toLowerCase() === trimmed.toLowerCase())) {
    return { ok: false, error: "That DNS server is already in the list." };
  }
  return { ok: true, value: trimmed };
}

export function validateBlocklistAdd(
  candidate: string,
  existing: readonly string[],
): { ok: true; value: string } | { ok: false; error: string } {
  const trimmed = candidate.trim();
  if (!isValidIpv4OrCidr(trimmed)) {
    return { ok: false, error: "Enter a valid IPv4 address or CIDR (for example 203.0.113.10/32)." };
  }
  if (existing.includes(trimmed)) {
    return { ok: false, error: "That address is already blocked." };
  }
  return { ok: true, value: trimmed };
}

export function validateDmzHost(
  raw: string,
): { ok: true; value: string | null } | { ok: false; error: string } {
  const trimmed = raw.trim();
  if (!trimmed) return { ok: true, value: null };
  if (!isValidIpv4(trimmed)) {
    return { ok: false, error: "DMZ host must be a valid IPv4 address or blank." };
  }
  return { ok: true, value: trimmed };
}

export function validatePortForwardDraft(input: {
  id?: string;
  name: string;
  proto: PortForwardProto;
  externalPort: string;
  internalIp: string;
  internalPort: string;
  enabled: boolean;
}): { ok: true; value: PortForwardRule } | { ok: false; error: string } {
  const name = input.name.trim();
  if (!name || name.length > 48) {
    return { ok: false, error: "Rule name must be 1 to 48 characters." };
  }
  if (!isValidPort(input.externalPort)) {
    return { ok: false, error: "External port must be between 1 and 65535." };
  }
  const internalIp = input.internalIp.trim();
  if (!isValidIpv4(internalIp)) {
    return { ok: false, error: "Internal IP must be a valid IPv4 address." };
  }
  if (!isValidPort(input.internalPort)) {
    return { ok: false, error: "Internal port must be between 1 and 65535." };
  }
  return {
    ok: true,
    value: {
      id: input.id?.trim() || `pf_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
      name,
      proto: input.proto,
      external_port: Number(input.externalPort.trim()),
      internal_ip: internalIp,
      internal_port: Number(input.internalPort.trim()),
      enabled: input.enabled,
    },
  };
}
