import { describe, expect, test } from "bun:test";
import {
  isSectionId,
  isSettingsSub,
  NAV_SECTION_BY_ID,
  NAV_SECTIONS,
  resolveLegacyPath,
  resolveSection,
  SETTINGS_GROUPS,
  SETTINGS_ITEMS,
  type SectionId,
  type SettingsSub,
} from "@/lib/navigation";

describe("Navigation registry and legacy redirects", () => {
  test("defines 5 top-level sections in packet-flow order with unique IDs and single-word labels", () => {
    const ids = NAV_SECTIONS.map((s) => s.id);
    expect(ids).toEqual(["dashboard", "internet", "network", "services", "settings"]);
    expect(new Set(ids).size).toBe(5);

    for (const section of NAV_SECTIONS) {
      expect(section.label.includes(" ")).toBe(false);
      expect(NAV_SECTION_BY_ID[section.id]).toEqual(section);
      expect(isSectionId(section.id)).toBe(true);
      expect(resolveSection(section.defaultPath)).toBe(section.id);
    }

    expect(isSectionId("cellular")).toBe(false);
    expect(isSectionId("clients")).toBe(false);
    expect(isSectionId(undefined)).toBe(false);
  });

  test("groups all 8 settings subsections across Device, Access, and System without duplicates", () => {
    expect(SETTINGS_GROUPS.map((g) => g.label)).toEqual(["Device", "Access", "System"]);
    expect(SETTINGS_GROUPS.map((g) => g.items.map((i) => i.id))).toEqual([
      ["general", "battery", "hardware"],
      ["security"],
      ["updates", "cleanup", "tools", "logs"],
    ]);

    const expectedAll: SettingsSub[] = [
      "general",
      "battery",
      "hardware",
      "security",
      "updates",
      "cleanup",
      "tools",
      "logs",
    ];
    const actualAll = SETTINGS_ITEMS.map((i) => i.id);
    expect(actualAll).toEqual(expectedAll);
    expect(new Set(actualAll).size).toBe(expectedAll.length);

    for (const sub of expectedAll) {
      expect(isSettingsSub(sub)).toBe(true);
    }
    expect(isSettingsSub("diagnostics")).toBe(false);
    expect(isSettingsSub("debloat")).toBe(false);
    expect(isSettingsSub("controls")).toBe(false);
    expect(isSettingsSub("scheduler")).toBe(false);
    expect(isSettingsSub(undefined)).toBe(false);
  });

  test("resolves sections for canonical, legacy, and fallback routes", () => {
    const cases: Array<[string, SectionId]> = [
      ["/", "dashboard"],
      ["/unknown/path", "dashboard"],
      ["/internet", "internet"],
      ["/internet/esim", "internet"],
      ["/internet/wan", "internet"],
      ["/network", "network"],
      ["/network/traffic", "network"],
      ["/services", "services"],
      ["/services/automation", "services"],
      ["/settings", "settings"],
      ["/settings/logs", "settings"],
      ["/cellular", "internet"],
      ["/cellular/radio?finder=1", "internet"],
      ["/clients/wifi", "network"],
      ["/services/wan", "internet"],
      ["/services/traffic", "network"],
      ["/settings/scheduler", "services"],
      ["/settings/diagnostics", "settings"],
    ];

    for (const [pathname, expected] of cases) {
      expect(resolveSection(pathname)).toBe(expected);
    }
  });

  test("redirects all legacy bookmarks and preserves query strings", () => {
    const redirects: Array<[string, string]> = [
      ["/cellular", "/internet/esim"],
      ["/cellular/", "/internet/esim"],
      ["/cellular/esim", "/internet/esim"],
      ["/cellular/radio", "/internet/radio"],
      ["/cellular/sms", "/internet/sms"],
      ["/cellular/at", "/internet/at"],
      ["/cellular/unknown", "/internet/esim"],
      ["/clients", "/network/clients"],
      ["/clients/connected", "/network/clients"],
      ["/clients/wifi", "/network/wifi"],
      ["/clients/topology", "/network/topology"],
      ["/services/wan", "/internet/wan"],
      ["/services/tailscale", "/services/vpn"],
      ["/services/alerts", "/services/automation"],
      ["/services/scenes", "/settings/general"],
      ["/services/traffic", "/network/traffic"],
      ["/settings/debloat", "/settings/cleanup"],
      ["/settings/controls", "/settings/hardware"],
      ["/settings/scheduler", "/services/automation"],
      ["/settings/diagnostics", "/settings/logs"],
    ];

    for (const [legacy, expected] of redirects) {
      expect(resolveLegacyPath(legacy)).toBe(expected);
    }

    expect(resolveLegacyPath("/cellular/radio?finder=1")).toBe("/internet/radio?finder=1");
    expect(resolveLegacyPath("/cellular/radio", "?finder=1")).toBe("/internet/radio?finder=1");
    expect(resolveLegacyPath("/clients/connected?client=cli_01")).toBe("/network/clients?client=cli_01");
    expect(resolveLegacyPath("/clients/connected", "?client=cli_01&theme=dark")).toBe(
      "/network/clients?client=cli_01&theme=dark",
    );
    expect(resolveLegacyPath("/services/wan", "theme=dark")).toBe("/internet/wan?theme=dark");
    expect(resolveLegacyPath("/settings/diagnostics?theme=light")).toBe("/settings/logs?theme=light");

    const canonical = [
      "/",
      "/internet",
      "/internet/esim",
      "/internet/wan",
      "/network/clients",
      "/network/traffic",
      "/services/vpn",
      "/services/automation",
      "/settings/general",
      "/settings/logs",
    ];
    for (const path of canonical) {
      expect(resolveLegacyPath(path)).toBeNull();
    }
  });
});
