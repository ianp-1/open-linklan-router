import type { components } from "@/api/schema";

type DnsRecordType = components["schemas"]["DnsRecordType"];
type PingRequest = components["schemas"]["PingRequest"];
type TracerouteRequest = components["schemas"]["TracerouteRequest"];
type DnsLookupRequest = components["schemas"]["DnsLookupRequest"];

export const QUICK_DIAGNOSTIC_TARGETS = ["1.1.1.1", "8.8.8.8", "google.com"] as const;
export const DNS_RECORD_TYPES: readonly DnsRecordType[] = ["A", "AAAA", "TXT"];

const HOSTNAME_LABEL_RE = /^[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?$/;
const IFACE_RE = /^[a-zA-Z0-9._-]{1,16}$/;

export function isValidIpv4(value: string): boolean {
  const parts = value.split(".");
  if (parts.length !== 4) return false;
  return parts.every((part) => {
    if (!/^\d{1,3}$/.test(part)) return false;
    if (part.length > 1 && part.startsWith("0")) return false;
    const n = Number(part);
    return n >= 0 && n <= 255;
  });
}

export function isValidIpv6(value: string): boolean {
  if (!value?.includes(":") || value.length > 45) return false;
  if (!/^[0-9a-fA-F:]+$/.test(value)) return false;
  if (value.includes(":::")) return false;
  const halves = value.split("::");
  if (halves.length > 2) return false;
  const left = halves[0] ? halves[0].split(":") : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(":") : [];
  const validGroups = [...left, ...right].every((g) => /^[0-9a-fA-F]{1,4}$/.test(g));
  if (!validGroups) return false;
  if (halves.length === 1) return left.length === 8;
  return left.length + right.length < 8;
}

export function isValidIpAddress(value: string): boolean {
  const trimmed = value.trim();
  return isValidIpv4(trimmed) || isValidIpv6(trimmed);
}

export function isValidHostname(value: string): boolean {
  const trimmed = value.trim().replace(/\.$/, "");
  if (!trimmed || trimmed.length > 253) return false;
  const labels = trimmed.split(".");
  if (labels.some((label) => !HOSTNAME_LABEL_RE.test(label))) return false;
  if (labels.length === 1 && /^\d+$/.test(labels[0])) return false;
  return true;
}

export function isValidDiagnosticTarget(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 253 || /\s/.test(trimmed) || trimmed.startsWith("-")) return false;
  return isValidIpAddress(trimmed) || isValidHostname(trimmed);
}

export function isValidInterfaceName(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed) return true;
  return IFACE_RE.test(trimmed) && !trimmed.startsWith("-");
}

export type ValidationResult<T> = { ok: true; value: T } | { ok: false; error: string };

function parseOptionalInt(
  raw: string,
  min: number,
  max: number,
  label: string,
): ValidationResult<number | undefined> {
  const trimmed = raw.trim();
  if (!trimmed) return { ok: true, value: undefined };
  if (!/^\d+$/.test(trimmed))
    return { ok: false, error: `${label} must be an integer between ${min} and ${max}.` };
  const n = Number(trimmed);
  if (!Number.isInteger(n) || n < min || n > max) {
    return { ok: false, error: `${label} must be between ${min} and ${max}.` };
  }
  return { ok: true, value: n };
}

export function validatePingInput(input: {
  target: string;
  count: string;
  timeoutS: string;
  iface: string;
}): ValidationResult<PingRequest> {
  const target = input.target.trim();
  if (!isValidDiagnosticTarget(target)) {
    return { ok: false, error: "Enter a valid IPv4, IPv6, or hostname target." };
  }
  if (!isValidInterfaceName(input.iface)) {
    return { ok: false, error: "Interface name may only contain letters, digits, ., _, or -." };
  }
  const count = parseOptionalInt(input.count, 1, 10, "Count");
  if (!count.ok) return count;
  const timeout = parseOptionalInt(input.timeoutS, 1, 15, "Timeout (s)");
  if (!timeout.ok) return timeout;
  return {
    ok: true,
    value: {
      target,
      ...(count.value !== undefined ? { count: count.value } : {}),
      ...(timeout.value !== undefined ? { timeout_s: timeout.value } : {}),
      ...(input.iface.trim() ? { interface: input.iface.trim() } : {}),
    },
  };
}

export function validateTracerouteInput(input: {
  target: string;
  maxHops: string;
  timeoutS: string;
  iface: string;
}): ValidationResult<TracerouteRequest> {
  const target = input.target.trim();
  if (!isValidDiagnosticTarget(target)) {
    return { ok: false, error: "Enter a valid IPv4, IPv6, or hostname target." };
  }
  if (!isValidInterfaceName(input.iface)) {
    return { ok: false, error: "Interface name may only contain letters, digits, ., _, or -." };
  }
  const maxHops = parseOptionalInt(input.maxHops, 1, 30, "Max hops");
  if (!maxHops.ok) return maxHops;
  const timeout = parseOptionalInt(input.timeoutS, 1, 10, "Timeout (s)");
  if (!timeout.ok) return timeout;
  return {
    ok: true,
    value: {
      target,
      ...(maxHops.value !== undefined ? { max_hops: maxHops.value } : {}),
      ...(timeout.value !== undefined ? { timeout_s: timeout.value } : {}),
      ...(input.iface.trim() ? { interface: input.iface.trim() } : {}),
    },
  };
}

export function validateDnsLookupInput(input: {
  hostname: string;
  server: string;
  recordType: DnsRecordType;
}): ValidationResult<DnsLookupRequest> {
  const hostname = input.hostname.trim();
  if (!isValidHostname(hostname)) {
    return { ok: false, error: "Enter a valid hostname (for example google.com)." };
  }
  const server = input.server.trim();
  if (server && !isValidIpAddress(server)) {
    return { ok: false, error: "DNS server must be a valid IPv4 or IPv6 address." };
  }
  return {
    ok: true,
    value: {
      hostname,
      record_type: input.recordType,
      ...(server ? { server } : {}),
    },
  };
}

export function utf8ByteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

export function validateDeviceName(raw: string): ValidationResult<string> {
  const trimmed = raw.trim();
  const len = utf8ByteLength(trimmed);
  if (len < 1 || len > 32) {
    return { ok: false, error: "Device name must be 1 to 32 UTF-8 bytes." };
  }
  return { ok: true, value: trimmed };
}

export function validatePasswordChange(input: {
  currentPassword: string;
  newPassword: string;
  confirmPassword: string;
}): ValidationResult<{ current_password: string; new_password: string }> {
  if (!input.currentPassword) {
    return { ok: false, error: "Enter your current admin password." };
  }
  if (input.newPassword.length < 8) {
    return { ok: false, error: "New password must be at least 8 characters." };
  }
  if (input.newPassword !== input.confirmPassword) {
    return { ok: false, error: "New password and confirmation do not match." };
  }
  return {
    ok: true,
    value: {
      current_password: input.currentPassword,
      new_password: input.newPassword,
    },
  };
}
