import type { EthernetIpConfig } from "@/api/types";

export const DEFAULT_ETHERNET_IP: EthernetIpConfig = {
  mode: "dhcp",
  ipv4_cidr: null,
  gateway: null,
  dns_servers: [],
  domains: null,
};

export interface EthernetIpDraft {
  mode: "dhcp" | "static";
  ipv4Cidr: string;
  gateway: string;
  dnsServersText: string;
  domains: string;
}

export function ethernetIpToDraft(cfg: EthernetIpConfig | null | undefined): EthernetIpDraft {
  const c = cfg ?? DEFAULT_ETHERNET_IP;
  return {
    mode: c.mode === "static" ? "static" : "dhcp",
    ipv4Cidr: c.ipv4_cidr ?? "",
    gateway: c.gateway ?? "",
    dnsServersText: (c.dns_servers ?? []).join(", "),
    domains: c.domains ?? "",
  };
}

export function isEthernetIpEqual(a: EthernetIpConfig | null | undefined, b: EthernetIpConfig): boolean {
  const left = a ?? DEFAULT_ETHERNET_IP;
  const leftDns = left.dns_servers ?? [];
  const rightDns = b.dns_servers ?? [];
  return (
    left.mode === b.mode &&
    (left.ipv4_cidr ?? null) === (b.ipv4_cidr ?? null) &&
    (left.gateway ?? null) === (b.gateway ?? null) &&
    (left.domains ?? null) === (b.domains ?? null) &&
    leftDns.length === rightDns.length &&
    leftDns.every((d, i) => d === rightDns[i])
  );
}

function parseStrictUnicastIpv4(raw: string): number | null {
  const parts = raw.split(".");
  if (parts.length !== 4) return null;
  const octets: number[] = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    if (part.length > 1 && part.startsWith("0")) return null;
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) return null;
    octets.push(n);
  }
  const [a, b, c, d] = octets;
  if (a === 0 || a === 127 || (a >= 224 && a <= 239)) return null;
  if (a === 255 && b === 255 && c === 255 && d === 255) return null;
  return (((a << 24) >>> 0) + (b << 16) + (c << 8) + d) >>> 0;
}

export function validateEthernetIpDraft(
  draft: EthernetIpDraft,
): { ok: true; value: EthernetIpConfig } | { ok: false; error: string } {
  if (draft.mode === "dhcp") {
    return { ok: true, value: { ...DEFAULT_ETHERNET_IP, dns_servers: [] } };
  }
  const cidr = draft.ipv4Cidr.trim();
  const slashIdx = cidr.indexOf("/");
  if (slashIdx <= 0 || slashIdx === cidr.length - 1 || cidr.includes("/", slashIdx + 1)) {
    return { ok: false, error: "Enter IPv4 CIDR like 192.168.10.2/24." };
  }
  const ipStr = cidr.slice(0, slashIdx).trim();
  const prefixStr = cidr.slice(slashIdx + 1).trim();
  const ipInt = parseStrictUnicastIpv4(ipStr);
  if (ipInt === null) {
    return { ok: false, error: "IPv4 address must be a valid unicast address." };
  }
  if (!/^\d+$/.test(prefixStr)) {
    return { ok: false, error: "CIDR prefix must be a whole number (1 to 30)." };
  }
  const prefix = Number(prefixStr);
  if (prefix < 1 || prefix > 30) {
    return { ok: false, error: "CIDR prefix must be between 1 and 30." };
  }
  const mask = (0xffffffff << (32 - prefix)) >>> 0;
  const host = (ipInt & ~mask) >>> 0;
  if (host === 0 || host === ~mask >>> 0) {
    return { ok: false, error: "IPv4 address cannot be the network or broadcast address." };
  }

  const gwStr = draft.gateway.trim();
  if (parseStrictUnicastIpv4(gwStr) === null) {
    return { ok: false, error: "Gateway must be a valid unicast IPv4 address." };
  }

  const dnsServers = draft.dnsServersText
    .split(/[\s,]+/)
    .map((item) => item.trim())
    .filter(Boolean);
  if (dnsServers.length < 1 || dnsServers.length > 4) {
    return { ok: false, error: "Enter 1 to 4 IPv4 DNS servers." };
  }
  const badDns = dnsServers.find((entry) => parseStrictUnicastIpv4(entry) === null);
  if (badDns) {
    return { ok: false, error: `Invalid DNS server "${badDns}". Use a unicast IPv4 address.` };
  }

  const domainsRaw = draft.domains.trim();
  let hasCtrl = false;
  for (let i = 0; i < domainsRaw.length; i += 1) {
    const code = domainsRaw.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      hasCtrl = true;
      break;
    }
  }
  if (domainsRaw.length > 253 || domainsRaw.includes(",") || hasCtrl) {
    return { ok: false, error: "Search domains must be under 253 chars without commas." };
  }

  return {
    ok: true,
    value: {
      mode: "static",
      ipv4_cidr: `${ipStr}/${prefix}`,
      gateway: gwStr,
      dns_servers: dnsServers,
      domains: domainsRaw.length > 0 ? domainsRaw : null,
    },
  };
}

export function validateUnicastMac(raw: string): { ok: true; value: string } | { ok: false; error: string } {
  const trimmed = raw.trim();
  const hasColon = trimmed.includes(":");
  const hasDash = trimmed.includes("-");
  if (hasColon === hasDash) {
    return { ok: false, error: "Use 6 hex octets separated by ':' or '-'." };
  }
  const sep = hasColon ? ":" : "-";
  const parts = trimmed.split(sep);
  if (parts.length !== 6 || parts.some((p) => !/^[0-9a-fA-F]{2}$/.test(p))) {
    return { ok: false, error: "MAC address must contain 6 two-digit hex octets." };
  }
  const normalized = parts.map((p) => p.toLowerCase()).join(":");
  if (normalized === "00:00:00:00:00:00") {
    return { ok: false, error: "MAC address cannot be all zeros." };
  }
  if (normalized === "ff:ff:ff:ff:ff:ff") {
    return { ok: false, error: "MAC address cannot be broadcast." };
  }
  const firstByte = Number.parseInt(parts[0], 16);
  if ((firstByte & 0x01) !== 0) {
    return { ok: false, error: "MAC address must be unicast (even first octet)." };
  }
  return { ok: true, value: normalized };
}
