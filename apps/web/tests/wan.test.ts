import { describe, expect, test } from "bun:test";
import type { WanStatus, WifiWanScanResponse } from "@/api/types";
import {
  canSetWanMode,
  canSwitchEthernetRole,
  DEFAULT_ETHERNET_IP,
  DEFAULT_WAN_PROBE,
  ethernetIpToDraft,
  formatBandLabel,
  formatConcurrencyMode,
  formatCountdownSeconds,
  formatSecurityLabel,
  formatUsbRole,
  formatWanActiveFullLabel,
  formatWanActiveLabel,
  formatWanHealth,
  isEthernetIpEqual,
  isSafePortalUrl,
  isValidWanPriority,
  isWanPolicyDirty,
  movePriorityItem,
  parseProbeTargets,
  probeToDraft,
  sortScanNetworks,
  validateEthernetIpDraft,
  validateUnicastMac,
  validateWanProbeDraft,
  WAN_MODE_OPTIONS,
  WAN_SOURCE_META,
} from "@/lib/wan";
import { readFixture } from "./test-helpers";

describe("Multi-WAN policy and formatting helpers", () => {
  const baseWan = readFixture<WanStatus>("wan.json");
  const baseScan = readFixture<WifiWanScanResponse>("wan-wifi-scan.json");

  test("reorders priority cleanly and enforces unique 3-source permutations", () => {
    expect(movePriorityItem(["cellular", "ethernet", "wifi"], 2, -1)).toEqual([
      "cellular",
      "wifi",
      "ethernet",
    ]);
    expect(movePriorityItem(["cellular", "ethernet", "wifi"], 0, -1)).toEqual([
      "cellular",
      "ethernet",
      "wifi",
    ]);
    expect(movePriorityItem(["cellular", "ethernet", "wifi"], 2, 1)).toEqual([
      "cellular",
      "ethernet",
      "wifi",
    ]);
    expect(isValidWanPriority(["ethernet", "wifi", "cellular"])).toBe(true);
    expect(isValidWanPriority(["wifi", "wifi", "cellular"])).toBe(false);
    expect(isValidWanPriority(["wifi", "cellular"])).toBe(false);
  });

  test("enforces mutual exclusion between ethernet_only and lan_tether", () => {
    expect(canSetWanMode("ethernet_only", "lan_tether").allowed).toBe(false);
    expect(canSetWanMode("ethernet_only", "wan").allowed).toBe(true);
    expect(canSetWanMode("auto_failover", "lan_tether").allowed).toBe(true);
    expect(canSwitchEthernetRole("ethernet_only", "lan_tether").allowed).toBe(false);
    expect(canSwitchEthernetRole("auto_failover", "lan_tether").allowed).toBe(true);
    expect(canSwitchEthernetRole("ethernet_only", "wan").allowed).toBe(true);
  });

  test("detects policy dirtiness and formats WAN telemetry states", () => {
    expect(
      isWanPolicyDirty(baseWan, {
        mode: baseWan.mode,
        priority: [...baseWan.priority],
        autoJoin: baseWan.auto_join_saved_wifi,
      }),
    ).toBe(false);
    expect(
      isWanPolicyDirty(baseWan, {
        mode: "wifi_only",
        priority: [...baseWan.priority],
        autoJoin: baseWan.auto_join_saved_wifi,
      }),
    ).toBe(true);
    expect(
      isWanPolicyDirty(baseWan, {
        mode: baseWan.mode,
        priority: ["wifi", "cellular", "ethernet"],
        autoJoin: baseWan.auto_join_saved_wifi,
      }),
    ).toBe(true);

    expect(formatWanActiveLabel("cellular")).toBe("Cellular");
    expect(formatWanActiveLabel("cellular", "5G NR SA")).toBe("5G");
    expect(formatWanActiveLabel("cellular", "4G LTE")).toBe("4G LTE");
    expect(formatWanActiveLabel("cellular", "LTE")).toBe("4G LTE");
    expect(formatWanActiveLabel("cellular", "3G UMTS")).toBe("3G");
    expect(formatWanActiveLabel("cellular", "2G GSM")).toBe("2G");
    expect(formatWanActiveLabel("cellular", "Unknown")).toBe("Cellular");
    expect(formatWanActiveFullLabel("cellular")).toBe("Cellular");
    expect(formatWanActiveFullLabel("cellular", "5G NR SA")).toBe("5G Cellular");
    expect(formatWanActiveFullLabel("cellular", "4G LTE")).toBe("4G LTE Cellular");
    expect(WAN_SOURCE_META.cellular.label).toBe("Cellular");
    expect(WAN_SOURCE_META.cellular.shortLabel).toBe("Cellular");
    expect(WAN_MODE_OPTIONS.find((opt) => opt.value === "cellular_only")?.label).toBe("Cellular Only");
    expect(formatWanActiveLabel(undefined)).toBe("Unknown");
    expect(formatWanActiveLabel("wifi")).toBe("Wi-Fi");
    expect(formatWanActiveLabel("ethernet")).toBe("Ethernet");
    expect(formatWanActiveLabel("none")).toBe("None");
    expect(formatWanHealth("healthy").tone).toBe("good");
    expect(formatWanHealth("captive_portal").tone).toBe("warn");
    expect(formatWanHealth("no_internet").tone).toBe("bad");
    expect(formatConcurrencyMode("dbdc").label).toBe("DBDC");
    expect(formatConcurrencyMode("scc").tone).toBe("warn");
    expect(formatUsbRole("dfp")).toBe("Host (DFP)");
    expect(formatUsbRole("ufp")).toBe("Device (UFP)");
    expect(formatBandLabel("2.4ghz")).toBe("2.4 GHz");
    expect(formatSecurityLabel("wpa2_wpa3")).toBe("WPA2/WPA3");
    expect(formatCountdownSeconds(125)).toBe("2:05");
    expect(formatCountdownSeconds(-4)).toBe("0:00");
  });

  test("sorts Wi-Fi scans by saved, DBDC preference, and RSSI, and guards portal URLs", () => {
    const sorted = sortScanNetworks(baseScan.networks);
    expect(sorted[0]?.ssid).toBe("OpenLinklan_Hotel");
    expect(sorted[1]?.ssid).toBe("Lobby_Guest_Demo");
    expect(sorted[2]?.ssid).toBe("OpenLinklan_Hotel_5G");

    expect(isSafePortalUrl("http://captive.example.test/login")).toBe(true);
    expect(isSafePortalUrl("https://portal.example.test")).toBe(true);
    expect(isSafePortalUrl("javascript:alert(1)")).toBe(false);
    expect(isSafePortalUrl(null)).toBe(false);
  });

  test("deduplicates duplicate SSIDs keeping saved, DBDC-preferred, then strongest RSSI", () => {
    const sorted = sortScanNetworks([
      {
        ssid: "MeshNet",
        bssid_masked: "02:aa:**:**:dd:10",
        band: "2.4ghz",
        freq_mhz: 2412,
        rssi_dbm: -65,
        security: "wpa2",
        saved: false,
        dbdc_preferred: true,
      },
      {
        ssid: "MeshNet",
        bssid_masked: "02:aa:**:**:dd:11",
        band: "2.4ghz",
        freq_mhz: 2462,
        rssi_dbm: -20,
        security: "wpa2",
        saved: false,
        dbdc_preferred: true,
      },
      {
        ssid: "Hotel Wifi",
        bssid_masked: "02:aa:**:**:dd:01",
        band: "5ghz",
        freq_mhz: 5180,
        rssi_dbm: -52,
        security: "wpa2",
        saved: false,
        dbdc_preferred: false,
      },
      {
        ssid: "Hotel Wifi",
        bssid_masked: "02:aa:**:**:dd:02",
        band: "2.4ghz",
        freq_mhz: 2437,
        rssi_dbm: -61,
        security: "wpa2_wpa3",
        saved: false,
        dbdc_preferred: true,
      },
      {
        ssid: "SavedAp",
        bssid_masked: "02:aa:**:**:dd:20",
        band: "5ghz",
        freq_mhz: 5180,
        rssi_dbm: -45,
        security: "wpa2",
        saved: false,
        dbdc_preferred: true,
      },
      {
        ssid: "SavedAp",
        bssid_masked: "02:aa:**:**:dd:21",
        band: "5ghz",
        freq_mhz: 5220,
        rssi_dbm: -70,
        security: "wpa2",
        saved: true,
        dbdc_preferred: false,
      },
    ]);

    expect(sorted).toHaveLength(3);
    expect(sorted.map((n) => [n.ssid, n.freq_mhz, n.rssi_dbm])).toEqual([
      ["SavedAp", 5220, -70],
      ["MeshNet", 2462, -20],
      ["Hotel Wifi", 2437, -61],
    ]);
  });

  test("validates probe drafts and detects probe dirtiness", () => {
    expect(parseProbeTargets("1.1.1.1:443,\n  9.9.9.9:53 ")).toEqual(["1.1.1.1:443", "9.9.9.9:53"]);
    const valid = validateWanProbeDraft(probeToDraft(DEFAULT_WAN_PROBE));
    expect(valid.ok).toBe(true);
    if (valid.ok) {
      expect(valid.value).toEqual(DEFAULT_WAN_PROBE);
      expect(
        isWanPolicyDirty(baseWan, {
          mode: baseWan.mode,
          priority: [...baseWan.priority],
          autoJoin: baseWan.auto_join_saved_wifi,
          probe: valid.value,
        }),
      ).toBe(false);
      expect(
        isWanPolicyDirty(baseWan, {
          mode: baseWan.mode,
          priority: [...baseWan.priority],
          autoJoin: baseWan.auto_join_saved_wifi,
          probe: { ...valid.value, interval_s: 30 },
        }),
      ).toBe(true);
    }

    const baseDraft = probeToDraft(DEFAULT_WAN_PROBE);
    for (const bad of [
      { ...baseDraft, targetsText: "" },
      { ...baseDraft, targetsText: "1.1.1.1:0" },
      { ...baseDraft, targetsText: "[::1]:443" },
      { ...baseDraft, targetsText: "01.1.1.1:443" },
      {
        ...baseDraft,
        targetsText: "1.1.1.1:443,1.1.1.2:443,1.1.1.3:443,1.1.1.4:443,1.1.1.5:443,1.1.1.6:443",
      },
      { ...baseDraft, intervalS: "4" },
      { ...baseDraft, intervalS: "301" },
      { ...baseDraft, timeoutMs: "499" },
      { ...baseDraft, failThreshold: "0" },
      { ...baseDraft, recoverThreshold: "11" },
    ]) {
      expect(validateWanProbeDraft(bad).ok).toBe(false);
    }
  });

  test("validates Ethernet static IPv4 config and unicast MAC clone inputs", () => {
    const dhcp = validateEthernetIpDraft({
      mode: "dhcp",
      ipv4Cidr: "192.168.10.2/24",
      gateway: "192.168.10.1",
      dnsServersText: "1.1.1.1",
      domains: "home.arpa",
    });
    expect(dhcp.ok).toBe(true);
    if (dhcp.ok) {
      expect(dhcp.value).toEqual(DEFAULT_ETHERNET_IP);
      expect(isEthernetIpEqual(DEFAULT_ETHERNET_IP, dhcp.value)).toBe(true);
    }

    const staticOk = validateEthernetIpDraft({
      mode: "static",
      ipv4Cidr: " 192.168.10.2/24 ",
      gateway: " 192.168.10.1 ",
      dnsServersText: "1.1.1.1, 9.9.9.9",
      domains: " home.arpa ",
    });
    expect(staticOk.ok).toBe(true);
    if (staticOk.ok) {
      expect(staticOk.value).toEqual({
        mode: "static",
        ipv4_cidr: "192.168.10.2/24",
        gateway: "192.168.10.1",
        dns_servers: ["1.1.1.1", "9.9.9.9"],
        domains: "home.arpa",
      });
      expect(ethernetIpToDraft(staticOk.value).dnsServersText).toBe("1.1.1.1, 9.9.9.9");
    }

    for (const bad of [
      {
        mode: "static" as const,
        ipv4Cidr: "192.168.10.0/24",
        gateway: "192.168.10.1",
        dnsServersText: "1.1.1.1",
        domains: "",
      },
      {
        mode: "static" as const,
        ipv4Cidr: "192.168.10.2/31",
        gateway: "192.168.10.1",
        dnsServersText: "1.1.1.1",
        domains: "",
      },
      {
        mode: "static" as const,
        ipv4Cidr: "127.0.0.1/8",
        gateway: "192.168.10.1",
        dnsServersText: "1.1.1.1",
        domains: "",
      },
      {
        mode: "static" as const,
        ipv4Cidr: "192.168.10.2/24",
        gateway: "224.0.0.1",
        dnsServersText: "1.1.1.1",
        domains: "",
      },
      {
        mode: "static" as const,
        ipv4Cidr: "192.168.10.2/24",
        gateway: "192.168.10.1",
        dnsServersText: "",
        domains: "",
      },
      {
        mode: "static" as const,
        ipv4Cidr: "192.168.10.2/24",
        gateway: "192.168.10.1",
        dnsServersText: "1.1.1.1",
        domains: "bad,domain",
      },
    ]) {
      expect(validateEthernetIpDraft(bad).ok).toBe(false);
    }

    expect(validateUnicastMac("02-00-00-00-00-AB")).toEqual({
      ok: true,
      value: "02:00:00:00:00:ab",
    });
    expect(validateUnicastMac("02:aa:bb:cc:dd:ee")).toEqual({
      ok: true,
      value: "02:aa:bb:cc:dd:ee",
    });
    for (const bad of [
      "",
      "00:00:00:00:00:00",
      "ff:ff:ff:ff:ff:ff",
      "01:00:5e:00:00:01",
      "03:aa:bb:cc:dd:ee",
      "02:aa-bb:cc:dd:ee",
      "02:aa:bb:cc:dd",
    ]) {
      expect(validateUnicastMac(bad).ok).toBe(false);
    }
  });
});
