import { describe, expect, test } from "bun:test";
import { resolveRequestTimeoutMs } from "@/api/client";
import {
  isValidIpv4OrCidr,
  isValidPort,
  validateBlocklistAdd,
  validateCustomDnsAdd,
  validateDmzHost,
  validatePortForwardDraft,
} from "@/components/services/netFirewallHelpers";
import {
  BYTES_PER_GB,
  BYTES_PER_MB,
  bytesToQuotaDraft,
  quotaDraftToBytes,
  validateQuotaForm,
} from "@/components/services/quotaHelpers";
import {
  isValidDiagnosticTarget,
  isValidHostname,
  isValidInterfaceName,
  isValidIpAddress,
  isValidIpv4,
  isValidIpv6,
  utf8ByteLength,
  validateDeviceName,
  validateDnsLookupInput,
  validatePasswordChange,
  validatePingInput,
  validateTracerouteInput,
} from "@/components/settings/diagnosticsHelpers";

describe("Wave 3 traffic quota helpers", () => {
  test("converts bytes to GB/MB drafts and back", () => {
    expect(bytesToQuotaDraft(null)).toEqual({ value: "", unit: "GB" });
    expect(bytesToQuotaDraft(0)).toEqual({ value: "", unit: "GB" });
    expect(bytesToQuotaDraft(10 * BYTES_PER_GB)).toEqual({ value: "10", unit: "GB" });
    expect(bytesToQuotaDraft(1.5 * BYTES_PER_GB)).toEqual({ value: "1.5", unit: "GB" });
    expect(bytesToQuotaDraft(512 * BYTES_PER_MB)).toEqual({ value: "512", unit: "MB" });

    expect(quotaDraftToBytes({ value: "", unit: "GB" }, "Daily limit")).toEqual({ ok: true, value: null });
    expect(quotaDraftToBytes({ value: "2.5", unit: "GB" }, "Daily limit")).toEqual({
      ok: true,
      value: Math.round(2.5 * BYTES_PER_GB),
    });
    expect(quotaDraftToBytes({ value: "250", unit: "MB" }, "Daily limit")).toEqual({
      ok: true,
      value: 250 * BYTES_PER_MB,
    });
    expect(quotaDraftToBytes({ value: "0", unit: "GB" }, "Daily limit").ok).toBe(false);
    expect(quotaDraftToBytes({ value: "-5", unit: "GB" }, "Daily limit").ok).toBe(false);
    expect(quotaDraftToBytes({ value: "abc", unit: "GB" }, "Daily limit").ok).toBe(false);
  });

  test("validates billing day 1..=28 and enforce_cap flag", () => {
    const valid = validateQuotaForm({
      daily: { value: "5", unit: "GB" },
      monthly: { value: "100", unit: "GB" },
      billingDay: "15",
      enforceCap: true,
    });
    expect(valid.ok).toBe(true);
    if (valid.ok) {
      expect(valid.value).toEqual({
        daily_limit_bytes: 5 * BYTES_PER_GB,
        monthly_limit_bytes: 100 * BYTES_PER_GB,
        billing_day: 15,
        enforce_cap: true,
      });
    }

    expect(
      validateQuotaForm({
        daily: { value: "", unit: "GB" },
        monthly: { value: "", unit: "GB" },
        billingDay: "0",
        enforceCap: false,
      }).ok,
    ).toBe(false);
    expect(
      validateQuotaForm({
        daily: { value: "", unit: "GB" },
        monthly: { value: "", unit: "GB" },
        billingDay: "29",
        enforceCap: false,
      }).ok,
    ).toBe(false);
  });
});

describe("Wave 3 networking and firewall helpers", () => {
  test("validates IPv4, IPv6, CIDR, and ports", () => {
    expect(isValidIpv4("1.1.1.1")).toBe(true);
    expect(isValidIpv4("192.168.43.1")).toBe(true);
    expect(isValidIpv4("256.1.1.1")).toBe(false);
    expect(isValidIpv4("01.1.1.1")).toBe(false);

    expect(isValidIpv6("2606:4700:4700::1111")).toBe(true);
    expect(isValidIpv6("::1")).toBe(true);
    expect(isValidIpv6("2001:db8:::1")).toBe(false);
    expect(isValidIpv6("not-an-ip")).toBe(false);

    expect(isValidIpAddress("8.8.8.8")).toBe(true);
    expect(isValidIpAddress("2001:4860:4860::8888")).toBe(true);
    expect(isValidIpAddress("google.com")).toBe(false);

    expect(isValidIpv4OrCidr("203.0.113.10")).toBe(true);
    expect(isValidIpv4OrCidr("198.51.100.0/24")).toBe(true);
    expect(isValidIpv4OrCidr("198.51.100.0/33")).toBe(false);
    expect(isValidIpv4OrCidr("bad/24")).toBe(false);

    expect(isValidPort("22")).toBe(true);
    expect(isValidPort(65535)).toBe(true);
    expect(isValidPort(0)).toBe(false);
    expect(isValidPort("65536")).toBe(false);
    expect(isValidPort("ssh")).toBe(false);
  });

  test("validates custom DNS list (max 4, unique), blocklist, DMZ, and port forwards", () => {
    expect(validateCustomDnsAdd("1.1.1.1", [])).toEqual({ ok: true, value: "1.1.1.1" });
    expect(validateCustomDnsAdd("1.1.1.1", ["1.1.1.1"]).ok).toBe(false);
    expect(validateCustomDnsAdd("9.9.9.9", ["1.1.1.1", "1.0.0.1", "8.8.8.8", "8.8.4.4"]).ok).toBe(false);
    expect(validateCustomDnsAdd("dns.google", []).ok).toBe(false);

    expect(validateBlocklistAdd("203.0.113.5", [])).toEqual({ ok: true, value: "203.0.113.5" });
    expect(validateBlocklistAdd("203.0.113.5", ["203.0.113.5"]).ok).toBe(false);
    expect(validateBlocklistAdd("example.com", []).ok).toBe(false);

    expect(validateDmzHost("")).toEqual({ ok: true, value: null });
    expect(validateDmzHost("192.168.43.50")).toEqual({ ok: true, value: "192.168.43.50" });
    expect(validateDmzHost("2001:db8::1").ok).toBe(false);

    const rule = validatePortForwardDraft({
      id: "pf_1",
      name: "SSH",
      proto: "tcp",
      externalPort: "2222",
      internalIp: "192.168.43.20",
      internalPort: "22",
      enabled: true,
    });
    expect(rule.ok).toBe(true);
    if (rule.ok) {
      expect(rule.value).toEqual({
        id: "pf_1",
        name: "SSH",
        proto: "tcp",
        external_port: 2222,
        internal_ip: "192.168.43.20",
        internal_port: 22,
        enabled: true,
      });
    }
    expect(
      validatePortForwardDraft({
        name: "",
        proto: "udp",
        externalPort: "53",
        internalIp: "192.168.43.20",
        internalPort: "53",
        enabled: true,
      }).ok,
    ).toBe(false);
    expect(
      validatePortForwardDraft({
        name: "BadIP",
        proto: "both",
        externalPort: "80",
        internalIp: "999.0.0.1",
        internalPort: "80",
        enabled: true,
      }).ok,
    ).toBe(false);
  });
});

describe("Wave 3 diagnostic, device, and auth helpers", () => {
  test("validates diagnostic targets, hostnames, and interface names", () => {
    expect(isValidDiagnosticTarget("1.1.1.1")).toBe(true);
    expect(isValidDiagnosticTarget("2606:4700:4700::1111")).toBe(true);
    expect(isValidDiagnosticTarget("google.com")).toBe(true);
    expect(isValidDiagnosticTarget("-c 1")).toBe(false);
    expect(isValidDiagnosticTarget("1.1.1.1; rm -rf /")).toBe(false);
    expect(isValidDiagnosticTarget("")).toBe(false);

    expect(isValidHostname("one.one.one.one")).toBe(true);
    expect(isValidHostname("12345")).toBe(false);
    expect(isValidHostname("bad host")).toBe(false);

    expect(isValidInterfaceName("")).toBe(true);
    expect(isValidInterfaceName("ccmni0")).toBe(true);
    expect(isValidInterfaceName("-i")).toBe(false);
    expect(isValidInterfaceName("ccmni0;id")).toBe(false);
  });

  test("validates ping, traceroute, and dns lookup inputs", () => {
    expect(validatePingInput({ target: "1.1.1.1", count: "4", timeoutS: "5", iface: "ccmni0" }).ok).toBe(
      true,
    );
    expect(validatePingInput({ target: "1.1.1.1", count: "10", timeoutS: "5", iface: "ccmni0" }).ok).toBe(
      true,
    );
    expect(validatePingInput({ target: "1.1.1.1", count: "11", timeoutS: "5", iface: "" }).ok).toBe(false);
    expect(validateTracerouteInput({ target: "8.8.8.8", maxHops: "30", timeoutS: "3", iface: "" }).ok).toBe(
      true,
    );
    expect(validateTracerouteInput({ target: "8.8.8.8", maxHops: "31", timeoutS: "3", iface: "" }).ok).toBe(
      false,
    );
    expect(validateDnsLookupInput({ hostname: "google.com", server: "1.1.1.1", recordType: "AAAA" }).ok).toBe(
      true,
    );
    expect(validateDnsLookupInput({ hostname: "google.com", server: "bad-ip", recordType: "A" }).ok).toBe(
      false,
    );
  });

  test("validates device name UTF-8 bytes and password changes", () => {
    expect(utf8ByteLength("LA7-5G")).toBe(6);
    expect(validateDeviceName("LA7-5G Router")).toEqual({ ok: true, value: "LA7-5G Router" });
    expect(validateDeviceName("").ok).toBe(false);
    expect(validateDeviceName("a".repeat(33)).ok).toBe(false);
    expect(validateDeviceName("🚀".repeat(9)).ok).toBe(false);

    expect(
      validatePasswordChange({
        currentPassword: "old-password",
        newPassword: "new-strong-password",
        confirmPassword: "new-strong-password",
      }).ok,
    ).toBe(true);
    expect(
      validatePasswordChange({
        currentPassword: "",
        newPassword: "new-strong-password",
        confirmPassword: "new-strong-password",
      }).ok,
    ).toBe(false);
    expect(
      validatePasswordChange({
        currentPassword: "old-password",
        newPassword: "short",
        confirmPassword: "short",
      }).ok,
    ).toBe(false);
    expect(
      validatePasswordChange({
        currentPassword: "old-password",
        newPassword: "new-strong-password",
        confirmPassword: "different-password",
      }).ok,
    ).toBe(false);
  });

  test("assigns slow hardware timeout to active diagnostic and net config routes", () => {
    expect(resolveRequestTimeoutMs({ method: "POST", url: "/api/diagnostics/ping" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "/api/diagnostics/traceroute" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "/api/diagnostics/dns" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "/api/net/firewall" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "/api/settings/observability/test" })).toBe(30_000);
  });
});
