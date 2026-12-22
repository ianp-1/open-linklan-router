import { describe, expect, test } from "bun:test";
import { resolveLegacyPath, resolveSection } from "@/lib/navigation";
import { SETTINGS_SEARCH_INDEX, searchSettings } from "@/lib/searchIndex";

describe("Settings search index and ranking", () => {
  test("returns Quick Jump items on empty query", () => {
    const items = searchSettings("");
    expect(items.length).toBeGreaterThanOrEqual(4);
    expect(items.every((item) => item.quickJump)).toBe(true);
  });

  test("finds expected settings for natural search queries", () => {
    const cases: Array<[string, string]> = [
      ["backup", "/settings/general"],
      ["charging", "/settings/battery"],
      ["forwarding", "/internet/sms?forwarding=1"],
      ["wifi password", "/network/wifi"],
      ["adblock", "/services/dns"],
      ["alerts", "/services/automation"],
      ["thermal", "/settings/battery"],
      ["lcd", "/settings/hardware"],
      ["ota", "/settings/updates"],
      ["reboot", "/settings/general"],
    ];

    for (const [query, expectedPath] of cases) {
      const results = searchSettings(query);
      expect(results.length).toBeGreaterThan(0);
      expect(results[0].path).toBe(expectedPath);
    }
  });

  test("matches multi-word queries and returns empty for unmatched tokens", () => {
    const matches = searchSettings("sms otp");
    expect(matches.some((m) => m.id === "sms-forwarding")).toBe(true);
    expect(searchSettings("nonexistent-xyzzy-term")).toEqual([]);
  });

  test("all indexed paths are canonical with zero legacy redirects", () => {
    const ids = new Set<string>();
    for (const item of SETTINGS_SEARCH_INDEX) {
      expect(ids.has(item.id)).toBe(false);
      ids.add(item.id);
      const cleanPath = item.path.split("?")[0];
      expect(resolveLegacyPath(cleanPath)).toBeNull();
      expect(resolveSection(cleanPath)).toBe(item.sectionId);
    }
  });
});
