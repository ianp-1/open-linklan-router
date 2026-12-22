import { afterEach, describe, expect, test } from "bun:test";
import { createRouterApi, resolveRequestTimeoutMs } from "@/api/client";
import type {
  AutoSimPolicyResponse,
  ConfigProfilesResponse,
  EsimMetadataListResponse,
  RouterAlertsResponse,
  SpeedtestResponse,
  TelemetryHistoryBucket,
} from "@/api/types";
import { isValidProfileKey } from "@/components/cellular/EsimAutoFailoverCard";
import { summarizeTelemetryBuckets } from "@/components/dashboard/TelemetryHistoryCard";
import { summarizeConfigSnapshot } from "@/components/settings/ConfigProfilesCard";
import { formatScheduleDays } from "@/components/settings/SchedulerTab";
import { bufferbloatGradeTone } from "@/components/settings/SpeedtestCard";
import { DEFAULT_WAN_PROBE, probeToDraft, validateWanProbeDraft } from "@/lib/wan";
import { readFixture } from "./test-helpers";

const origFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = origFetch;
});

describe("Wave 3 Tier 3 web helpers and fixtures", () => {
  test("rejects raw ICCID/EID digits in eSIM profile_key validation", () => {
    expect(isValidProfileKey("p_demo_home01")).toBe(true);
    expect(isValidProfileKey("travel-eu.2026")).toBe(true);
    expect(isValidProfileKey("")).toBe(false);
    expect(isValidProfileKey("8901234567890123456")).toBe(false);
    expect(isValidProfileKey("123456789012345")).toBe(false);
    expect(isValidProfileKey("bad key with spaces")).toBe(false);
  });

  test("parses all 5 new Tier 3 golden fixtures cleanly", () => {
    const autoPolicy = readFixture<AutoSimPolicyResponse>("esim-auto-policy.json");
    expect(autoPolicy.config.max_switches_per_hour).toBe(2);
    expect(autoPolicy.status.active_slot).toBe(1);

    const metadata = readFixture<EsimMetadataListResponse>("esim-metadata.json");
    expect(metadata.profiles.length).toBeGreaterThanOrEqual(2);
    for (const p of metadata.profiles) {
      expect(isValidProfileKey(p.profile_key)).toBe(true);
    }

    const profiles = readFixture<ConfigProfilesResponse>("config-profiles.json");
    expect(profiles.profiles.length).toBeGreaterThanOrEqual(2);
    expect(summarizeConfigSnapshot(profiles.profiles[0].snapshot)).toContain("WAN");

    const alerts = readFixture<RouterAlertsResponse>("services-alerts.json");
    expect(alerts.config.enabled_events).toContain("wan_failover");
    expect(alerts.recent_alerts.length).toBeGreaterThanOrEqual(1);

    const speed = readFixture<SpeedtestResponse>("diagnostics-speedtest.json");
    expect(speed.ok).toBe(true);
    expect(bufferbloatGradeTone(speed.grade)).toBe("good");
    expect(bufferbloatGradeTone("A+")).toBe("good");
    expect(bufferbloatGradeTone("B")).toBe("warn");
    expect(bufferbloatGradeTone("C")).toBe("warn");
    expect(bufferbloatGradeTone("D")).toBe("bad");
    expect(bufferbloatGradeTone("F")).toBe("bad");
  });

  test("validates quality-aware WAN probe thresholds", () => {
    const draft = probeToDraft(DEFAULT_WAN_PROBE);
    expect(draft.maxRttMs).toBe("300");
    expect(draft.maxLossPct).toBe("15");
    expect(draft.qualityDegradeEnabled).toBe(true);
    expect(validateWanProbeDraft(draft).ok).toBe(true);
    expect(validateWanProbeDraft({ ...draft, maxRttMs: "49" }).ok).toBe(false);
    expect(validateWanProbeDraft({ ...draft, maxRttMs: "5001" }).ok).toBe(false);
    expect(validateWanProbeDraft({ ...draft, maxLossPct: "0" }).ok).toBe(false);
    expect(validateWanProbeDraft({ ...draft, maxLossPct: "101" }).ok).toBe(false);
  });

  test("formats multi-rule scheduler days and summarizes telemetry history buckets", () => {
    expect(formatScheduleDays([])).toBe("Every day");
    expect(formatScheduleDays([0, 1, 2, 3, 4, 5, 6])).toBe("Every day");
    expect(formatScheduleDays([1, 2, 3, 4, 5])).toBe("Weekdays");
    expect(formatScheduleDays([0, 6])).toBe("Weekends");
    expect(formatScheduleDays([1, 3, 5])).toBe("Mon, Wed, Fri");

    const buckets: TelemetryHistoryBucket[] = [
      {
        timestamp: "2026-12-20T08:00:00.000Z",
        bucket_seconds: 300,
        sample_count: 15,
        rsrp: -86,
        sinr: 18,
        rf_score: 84,
        ca_bandwidth_mhz: 100,
        rtt_ms: 20,
        loss_pct: 0,
        dl_mbps: 140,
        ul_mbps: 35,
        event_marker: null,
      },
      {
        timestamp: "2026-12-20T08:05:00.000Z",
        bucket_seconds: 300,
        sample_count: 15,
        rsrp: -90,
        sinr: 14,
        rf_score: 76,
        ca_bandwidth_mhz: 160,
        rtt_ms: 30,
        loss_pct: 2,
        dl_mbps: 120,
        ul_mbps: 30,
        event_marker: "CA shift",
      },
    ];
    const sum = summarizeTelemetryBuckets(buckets);
    expect(sum.avgRsrp).toBe(-88);
    expect(sum.avgSinr).toBe(16);
    expect(sum.avgRfScore).toBe(80);
    expect(sum.peakCaMhz).toBe(160);
    expect(sum.avgRttMs).toBe(25);
    expect(sum.avgLossPct).toBe(1);
    expect(sum.markers).toHaveLength(1);
  });

  test("wires all Wave 3 endpoints and timeouts in createRouterApi", async () => {
    const seen: Array<{ method: string; url: string }> = [];
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const req = input instanceof Request ? input : null;
      const url = req ? req.url : String(input);
      const method = req ? req.method : (init?.method ?? "GET");
      seen.push({ method, url });
      return new Response(JSON.stringify({ ok: true, profiles: [], entries: [] }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }) as typeof fetch;

    const api = createRouterApi("http://127.0.0.1:9090");
    await api.getEsimAutoPolicy();
    await api.updateEsimAutoPolicy(readFixture<AutoSimPolicyResponse>("esim-auto-policy.json").config);
    await api.getEsimMetadata();
    await api.upsertEsimMetadata("p_demo_home01", { label: "Home 5G" });
    await api.deleteEsimMetadata("p_demo_home01");
    await api.cloneWanWifiClientMac({ client_id: "cli_1" });
    await api.getConfigProfiles();
    await api.createConfigProfile({ name: "Hotel Travel" });
    await api.restoreConfigProfile("hotel-travel");
    await api.deleteConfigProfile("hotel-travel");
    await api.exportConfigBackup();
    await api.restoreConfigBackup({
      backup: {
        schema_version: 1,
        exported_at: "2026-12-20T08:00:00.000Z",
        device_name: "LA7-5G",
        snapshot: {},
        profiles: [],
      },
      restore_settings: true,
      import_profiles: true,
    });
    await api.getRouterAlerts();
    await api.updateRouterAlerts(readFixture<RouterAlertsResponse>("services-alerts.json").config);
    await api.testRouterAlert({ kind: "wan_failover" });
    await api.getSmsForwardingQueue();
    await api.getTelemetryHistory("24h");
    await api.getTelemetryHistory("7d");
    await api.runSpeedtest({ duration_s: 6 });

    expect(seen).toEqual([
      { method: "GET", url: "http://127.0.0.1:9090/api/esim/auto-policy" },
      { method: "PUT", url: "http://127.0.0.1:9090/api/esim/auto-policy" },
      { method: "GET", url: "http://127.0.0.1:9090/api/esim/metadata" },
      { method: "PUT", url: "http://127.0.0.1:9090/api/esim/metadata/p_demo_home01" },
      { method: "DELETE", url: "http://127.0.0.1:9090/api/esim/metadata/p_demo_home01" },
      { method: "POST", url: "http://127.0.0.1:9090/api/wan/wifi/clone-client-mac" },
      { method: "GET", url: "http://127.0.0.1:9090/api/config/profiles" },
      { method: "POST", url: "http://127.0.0.1:9090/api/config/profiles" },
      { method: "POST", url: "http://127.0.0.1:9090/api/config/profiles/hotel-travel/restore" },
      { method: "DELETE", url: "http://127.0.0.1:9090/api/config/profiles/hotel-travel" },
      { method: "GET", url: "http://127.0.0.1:9090/api/config/backup" },
      { method: "POST", url: "http://127.0.0.1:9090/api/config/restore" },
      { method: "GET", url: "http://127.0.0.1:9090/api/services/alerts" },
      { method: "PUT", url: "http://127.0.0.1:9090/api/services/alerts" },
      { method: "POST", url: "http://127.0.0.1:9090/api/services/alerts/test" },
      { method: "GET", url: "http://127.0.0.1:9090/api/services/sms-forwarding/queue" },
      { method: "GET", url: "http://127.0.0.1:9090/api/telemetry/history?window=24h" },
      { method: "GET", url: "http://127.0.0.1:9090/api/telemetry/history?window=7d" },
      { method: "POST", url: "http://127.0.0.1:9090/api/diagnostics/speedtest" },
    ]);

    expect(resolveRequestTimeoutMs({ method: "POST", url: "/api/diagnostics/speedtest" })).toBe(60_000);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "/api/services/alerts/test" })).toBe(30_000);
  });
});
