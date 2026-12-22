import { describe, expect, test } from "bun:test";
import type { SoftApConfig } from "@/api/types";
import {
  CHANNELS_5GHZ,
  CHANNELS_24GHZ,
  formatTxPowerReadout,
  getChannelsForBand,
  getCountryCodeOptions,
  isChannelValidForBand,
  isChannelWidthAllowedForBand,
  isHwModeAllowedForBand,
  isValidSoftApPassphrase,
  normalizeFieldsForBand,
  softApConfigToDraft,
  validateAndBuildSoftApRequest,
} from "@/components/clients/softapConfig";
import { buildWifiQrPayload } from "@/lib/qr";
import { readFixture } from "./test-helpers";

describe("SoftAP configuration helpers", () => {
  const fixture = readFixture<SoftApConfig>("wifi-softap.json");

  test("filters channels by band", () => {
    expect(getChannelsForBand("2.4ghz")).toEqual([0, ...CHANNELS_24GHZ]);
    expect(getChannelsForBand("5ghz")).toEqual([0, ...CHANNELS_5GHZ]);
    expect(getChannelsForBand("dual")).toEqual([0, ...CHANNELS_24GHZ, ...CHANNELS_5GHZ]);

    expect(isChannelValidForBand(0, "2.4ghz")).toBe(true);
    expect(isChannelValidForBand(11, "2.4ghz")).toBe(true);
    expect(isChannelValidForBand(14, "2.4ghz")).toBe(false);
    expect(isChannelValidForBand(36, "2.4ghz")).toBe(false);

    expect(isChannelValidForBand(149, "5ghz")).toBe(true);
    expect(isChannelValidForBand(6, "5ghz")).toBe(false);
    expect(isChannelValidForBand(165, "5ghz")).toBe(false);

    expect(isChannelValidForBand(6, "dual")).toBe(true);
    expect(isChannelValidForBand(161, "dual")).toBe(true);
  });

  test("enforces 80MHz and 11ac restrictions on 2.4 GHz", () => {
    expect(isChannelWidthAllowedForBand("80mhz", "2.4ghz")).toBe(false);
    expect(isChannelWidthAllowedForBand("40mhz", "2.4ghz")).toBe(true);
    expect(isChannelWidthAllowedForBand("80mhz", "5ghz")).toBe(true);
    expect(isChannelWidthAllowedForBand("80mhz", "dual")).toBe(true);

    expect(isHwModeAllowedForBand("11ac", "2.4ghz")).toBe(false);
    expect(isHwModeAllowedForBand("11n", "2.4ghz")).toBe(true);
    expect(isHwModeAllowedForBand("11ax", "2.4ghz")).toBe(true);
    expect(isHwModeAllowedForBand("11ac", "5ghz")).toBe(true);

    expect(normalizeFieldsForBand({ channel: 149, channelWidth: "80mhz", hwMode: "11ac" }, "2.4ghz")).toEqual(
      { channel: 0, channelWidth: "auto", hwMode: "auto" },
    );

    expect(normalizeFieldsForBand({ channel: 6, channelWidth: "20mhz", hwMode: "11ax" }, "2.4ghz")).toEqual({
      channel: 6,
      channelWidth: "20mhz",
      hwMode: "11ax",
    });
  });

  test("validates printable ASCII passphrases (0x20..=0x7E)", () => {
    expect(isValidSoftApPassphrase("1234567")).toBe(false);
    expect(isValidSoftApPassphrase("12345678")).toBe(true);
    expect(isValidSoftApPassphrase("a".repeat(63))).toBe(true);
    expect(isValidSoftApPassphrase("a".repeat(64))).toBe(false);
    expect(isValidSoftApPassphrase("pass word!")).toBe(true);
    expect(isValidSoftApPassphrase("pass~word")).toBe(true);
    expect(isValidSoftApPassphrase("pass\tword")).toBe(false);
    expect(isValidSoftApPassphrase("pass\nword")).toBe(false);
    expect(isValidSoftApPassphrase("pass\x7fword")).toBe(false);
    expect(isValidSoftApPassphrase("hélloworld")).toBe(false);
  });

  test("supports keep-current passphrase, open networks, tx power gating, and validation errors", () => {
    const keepDraft = softApConfigToDraft(fixture);
    expect(keepDraft.passphrase).toBe("");
    const keepResult = validateAndBuildSoftApRequest(keepDraft, {
      ...fixture,
      tx_power_supported: false,
    });
    expect(keepResult.ok).toBe(true);
    if (keepResult.ok) {
      expect("passphrase" in keepResult.value).toBe(false);
      expect("tx_power" in keepResult.value).toBe(false);
      expect(keepResult.value.country_code).toBe("US");
    }

    const supportedResult = validateAndBuildSoftApRequest(
      {
        ...keepDraft,
        txPower: "max",
        passphrase: "NewValidPass123",
        apIsolate: true,
        autoShutdownMinutes: 30,
      },
      fixture,
    );
    expect(supportedResult.ok).toBe(true);
    if (supportedResult.ok) {
      expect(supportedResult.value.passphrase).toBe("NewValidPass123");
      expect(supportedResult.value.tx_power).toBe("max");
      expect(supportedResult.value.ap_isolate).toBe(true);
      expect(supportedResult.value.auto_shutdown_minutes).toBe(30);
    }

    const openResult = validateAndBuildSoftApRequest(
      { ...keepDraft, securityType: "open", countryCode: "" },
      fixture,
    );
    expect(openResult.ok).toBe(true);
    if (openResult.ok) {
      expect(openResult.value.security_type).toBe("open");
      expect(openResult.value.passphrase).toBe("");
      expect(openResult.value.country_code).toBeNull();
    }

    expect(
      validateAndBuildSoftApRequest(
        { ...keepDraft, securityType: "wpa3", passphrase: "" },
        { security_type: "open", passphrase: "", tx_power_supported: false },
      ).ok,
    ).toBe(false);

    expect(validateAndBuildSoftApRequest({ ...keepDraft, band: "2.4ghz", channel: "149" }, fixture).ok).toBe(
      false,
    );
    expect(
      validateAndBuildSoftApRequest(
        { ...keepDraft, band: "2.4ghz", channel: "6", channelWidth: "80mhz" },
        fixture,
      ).ok,
    ).toBe(false);
    expect(
      validateAndBuildSoftApRequest({ ...keepDraft, band: "2.4ghz", channel: "6", hwMode: "11ac" }, fixture)
        .ok,
    ).toBe(false);
    expect(validateAndBuildSoftApRequest({ ...keepDraft, passphrase: "short" }, fixture).ok).toBe(false);
    expect(validateAndBuildSoftApRequest({ ...keepDraft, passphrase: "bad\u001bpass1" }, fixture).ok).toBe(
      false,
    );
  });

  test("formats TX power readout and preserves non-preset country codes", () => {
    expect(formatTxPowerReadout(20)).toBe("20 dBm");
    expect(formatTxPowerReadout(null)).toBeNull();
    expect(getCountryCodeOptions("FR").some((opt) => opt.value === "FR")).toBe(true);
    expect(getCountryCodeOptions("US").filter((opt) => opt.value === "US")).toHaveLength(1);
  });
});

describe("Wi-Fi QR payload security formatting", () => {
  test("formats open, wpa2, wpa2_wpa3, and wpa3 payloads accurately", () => {
    expect(
      buildWifiQrPayload({
        ssid: "Guest;Net",
        passphrase: "ignored",
        hidden: false,
        securityType: "open",
      }),
    ).toBe("WIFI:T:nopass;S:Guest\\;Net;H:false;;");

    expect(
      buildWifiQrPayload({
        ssid: "LegacyOpen",
        passphrase: "",
        hidden: true,
        securityType: "nopass",
      }),
    ).toBe("WIFI:T:nopass;S:LegacyOpen;H:true;;");

    expect(
      buildWifiQrPayload({
        ssid: "Home5G",
        passphrase: "Pass:Word\\123",
        hidden: false,
        securityType: "wpa2",
      }),
    ).toBe("WIFI:T:WPA;S:Home5G;P:Pass\\:Word\\\\123;H:false;;");

    expect(
      buildWifiQrPayload({
        ssid: "MixedNet",
        passphrase: "MixedPass123",
        hidden: true,
        securityType: "wpa2_wpa3",
      }),
    ).toBe("WIFI:T:WPA;S:MixedNet;P:MixedPass123;H:true;;");

    expect(
      buildWifiQrPayload({
        ssid: "SecureNet",
        passphrase: "SaePass123",
        hidden: false,
        securityType: "wpa3",
      }),
    ).toBe("WIFI:T:SAE;S:SecureNet;P:SaePass123;H:false;;");
  });
});
