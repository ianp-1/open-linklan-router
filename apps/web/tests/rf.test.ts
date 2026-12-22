import { afterEach, describe, expect, test } from "bun:test";
import { QueryClient } from "@tanstack/react-query";
import { createRouterApi, resolveRequestTimeoutMs } from "@/api/client";
import type { RfAutoResponse, RfDiagnosticsResponse, RouterStatus } from "@/api/types";
import { applySseEventToCache } from "@/hooks/sseCacheReducer";
import {
  formatCaCarriers,
  formatCountdownClock,
  formatRfEventKind,
  formatSelfHealStage,
  formatSignalDelta,
  isRfAutoActionable,
  isThermalThrottled,
  normalizeCellLockRat,
  rfAutoStateMeta,
  rfPresetLabel,
  rfScoreLabel,
  rfScoreTone,
  thermalThrottleReasons,
  thermalThrottleSeverity,
} from "@/lib/rf";
import { readFixture } from "./test-helpers";

const origFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = origFetch;
});

describe("Autonomous RF API client & timeouts", () => {
  test("dispatches all 7 RF endpoints with expected methods, paths, and payloads", async () => {
    const diagFixture = readFixture<RfDiagnosticsResponse>("modem-rf-diagnostics.json");
    const autoFixture = readFixture<RfAutoResponse>("modem-rf-auto.json");
    const calls: { method: string; url: string; body: string | null }[] = [];

    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(input, init);
      const method = req.method;
      const url = req.url;
      const body = method === "GET" || method === "DELETE" ? null : await req.text();
      calls.push({ method, url, body });

      if (url.endsWith("/api/modem/rf-diagnostics")) {
        return new Response(JSON.stringify(diagFixture), { status: 200 });
      }
      if (url.endsWith("/api/modem/rf-auto/sweep")) {
        return new Response(
          JSON.stringify({ ok: true, message: "Sweep complete", status: autoFixture.status }),
          { status: 200 },
        );
      }
      if (url.endsWith("/api/modem/signal-finder")) {
        return new Response(JSON.stringify({ active: true, expires_s: 120, cadence_hz: 2 }), { status: 200 });
      }
      return new Response(JSON.stringify(autoFixture), { status: 200 });
    }) as typeof fetch;

    const api = createRouterApi("http://127.0.0.1:9090");

    const diag = await api.getRfDiagnostics();
    expect(diag.rf_score).toBe(diagFixture.rf_score);
    expect(diag.cells.length).toBeGreaterThanOrEqual(2);

    const rfAuto = await api.getRfAuto();
    expect(rfAuto.config.mode).toBe("auto");

    await api.updateRfAuto({ ...autoFixture.config, auto_band_sweep: false });
    await api.applyRfPreset({ preset: "5g_midband" });
    const sweep = await api.triggerRfSweep();
    expect(sweep.ok).toBe(true);
    await api.clearRfMap();
    const finder = await api.setSignalFinder({ enabled: true, duration_s: 120 });
    expect(finder.cadence_hz).toBe(2);

    expect(calls.map((c) => `${c.method} ${new URL(c.url).pathname}`)).toEqual([
      "GET /api/modem/rf-diagnostics",
      "GET /api/modem/rf-auto",
      "PUT /api/modem/rf-auto",
      "POST /api/modem/rf-auto/preset",
      "POST /api/modem/rf-auto/sweep",
      "DELETE /api/modem/rf-auto/map",
      "POST /api/modem/signal-finder",
    ]);
    expect(JSON.parse(calls[3]?.body ?? "{}")).toEqual({ preset: "5g_midband" });
    expect(JSON.parse(calls[6]?.body ?? "{}")).toEqual({ enabled: true, duration_s: 120 });

    expect(resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/modem/rf-auto/sweep" })).toBe(
      30_000,
    );
    expect(
      resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/modem/rf-auto/preset" }),
    ).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "GET", url: "http://127.0.0.1/api/modem/rf-diagnostics" })).toBe(
      10_000,
    );
  });
});

describe("SSE Telemetry additive RF cache updates", () => {
  test("patches status and rf-diagnostics caches with additive RF fields", () => {
    const qc = new QueryClient();
    const statusFixture = readFixture<RouterStatus>("status.json");
    const diagFixture = readFixture<RfDiagnosticsResponse>("modem-rf-diagnostics.json");

    qc.setQueryData(["status"], statusFixture);
    qc.setQueryData(["rf-diagnostics"], diagFixture);

    applySseEventToCache(qc, {
      type: "Telemetry",
      data: {
        timestamp: "2026-12-20T12:05:00.000Z",
        dl_mbps: 210.4,
        ul_mbps: 45.1,
        rsrp: -82.5,
        sinr: 14.5,
        rsrq: -9.0,
        rssi: -61,
        signal_quality: "strong",
        ca_summary: "B28 + n78",
        primary_band: "B28",
        carrier_name: "TestCarrier 5G",
        network_mode: "5G NSA",
        event_marker: "band_sweep",
        rf_score: 78,
        ca_bandwidth_mhz: 110,
        lte_rsrp: -82.5,
        nr_rsrp: -91.0,
      },
    });

    const nextStatus = qc.getQueryData<RouterStatus>(["status"]);
    const nextDiag = qc.getQueryData<RfDiagnosticsResponse>(["rf-diagnostics"]);
    expect(nextStatus?.rf_score).toBe(78);
    expect(nextStatus?.ca_bandwidth_mhz).toBe(110);
    expect(nextDiag?.rf_score).toBe(78);
    expect(nextDiag?.ca_bandwidth_mhz).toBe(110);
    expect(nextDiag?.lte_anchor?.rsrp).toBe(-82.5);
    expect(nextDiag?.nr_leg?.rsrp).toBe(-91.0);
  });
});

describe("RF formatting and classification helpers", () => {
  test("classifies RF score, thermal throttling, RAT normalization, and deltas", () => {
    expect(rfScoreTone(82)).toBe("good");
    expect(rfScoreLabel(82)).toBe("Excellent");
    expect(rfScoreTone(55)).toBe("warn");
    expect(rfScoreLabel(55)).toBe("Fair");
    expect(rfScoreTone(30)).toBe("bad");
    expect(rfScoreLabel(30)).toBe("Poor");

    const cool = {
      tx_backoff_lte_db: 0,
      tx_backoff_nr_db: 0,
      ca_throttled: false,
      scg_off: false,
      cooler_level_lte: 0,
      cooler_level_nr: 0,
      pa_throttled: false,
    };
    expect(isThermalThrottled(cool)).toBe(false);
    expect(thermalThrottleSeverity(cool)).toBeNull();
    expect(thermalThrottleReasons(cool)).toEqual([]);

    const mild = { ...cool, tx_backoff_nr_db: 3, ca_throttled: true };
    expect(isThermalThrottled(mild)).toBe(true);
    expect(thermalThrottleSeverity(mild)).toBe("warn");
    expect(thermalThrottleReasons(mild)).toEqual(["CA Throttled", "NR TX -3 dB"]);

    const severe = { ...cool, pa_throttled: true, scg_off: true };
    expect(thermalThrottleSeverity(severe)).toBe("bad");
    expect(thermalThrottleReasons(severe)).toEqual(["PA Throttled", "NR SCG Disabled"]);

    expect(normalizeCellLockRat("LTE")).toBe("LTE");
    expect(normalizeCellLockRat("5G_NR")).toBe("NR");
    expect(normalizeCellLockRat("GSM")).toBeNull();

    expect(rfPresetLabel("auto")).toBe("Automatic");
    expect(rfPresetLabel("5g_midband")).toBe("Fastest 5G");
    expect(rfPresetLabel("long_range")).toBe("Best Range");
    expect(rfPresetLabel("cool_lte")).toBe("Cooler Operation");
    expect(rfAutoStateMeta("disabled")).toEqual({ label: "Off", tone: "neutral" });
    expect(rfAutoStateMeta("monitoring")).toEqual({ label: "Active", tone: "good" });
    expect(rfAutoStateMeta("sweeping")).toEqual({ label: "Optimizing", tone: "accent" });
    expect(rfAutoStateMeta("healing")).toEqual({ label: "Recovering", tone: "warn" });
    expect(rfAutoStateMeta("rollback_pending")).toEqual({ label: "Testing Change", tone: "warn" });
    expect(rfAutoStateMeta("paused_mobile")).toEqual({ label: "Paused (Moving)", tone: "neutral" });
    expect(rfAutoStateMeta("paused_esim")).toEqual({ label: "Paused (eSIM)", tone: "neutral" });
    expect(isRfAutoActionable("sweeping")).toBe(true);
    expect(isRfAutoActionable("healing")).toBe(true);
    expect(isRfAutoActionable("rollback_pending")).toBe(true);
    expect(isRfAutoActionable("monitoring")).toBe(false);
    expect(isRfAutoActionable("disabled")).toBe(false);
    expect(isRfAutoActionable("paused_mobile")).toBe(false);
    expect(isRfAutoActionable("paused_esim")).toBe(false);
    expect(isRfAutoActionable(null)).toBe(false);
    expect(isRfAutoActionable(undefined)).toBe(false);
    expect(formatSelfHealStage(0)).toBe("Idle");
    expect(formatSelfHealStage(1)).toBe("Step 1 · 5G Reset");
    expect(formatSelfHealStage(2)).toBe("Step 2 · Data Reconnect");
    expect(formatSelfHealStage(3)).toBe("Step 3 · Radio Restart");
    expect(formatSelfHealStage(4)).toBe("Step 4");
    expect(formatCaCarriers([10, 20], 30)).toBe("30 MHz (2 CC: 10 + 20)");
    expect(formatCaCarriers([], 0)).toBe("Single Carrier");
    expect(formatSignalDelta(-81.5, -85.0, " dB", 1)).toEqual({ label: "+3.5 dB", tone: "good" });
    expect(formatSignalDelta(-90.0, -86.0, " dB", 1)).toEqual({ label: "-4.0 dB", tone: "bad" });
    expect(formatSignalDelta(-86.0, -86.0, " dB", 1)).toEqual({ label: "0.0 dB", tone: "neutral" });
    expect(formatCountdownClock(95)).toBe("01:35");
    expect(formatRfEventKind("ca_verify")).toBe("Multi-Band Boost");
    expect(formatRfEventKind("rf_map_cleared")).toBe("Towers Reset");
    expect(formatRfEventKind("band_sweep")).toBe("Signal Optimization");
    expect(formatRfEventKind("sweep")).toBe("Signal Optimization");
    expect(formatRfEventKind("preset_applied")).toBe("Priority Changed");
    expect(formatRfEventKind("preset")).toBe("Priority Changed");
    expect(formatRfEventKind("config_updated")).toBe("Settings Updated");
    expect(formatRfEventKind("self_heal")).toBe("Drop Recovery");
    expect(formatRfEventKind("rollback")).toBe("Auto-Revert");
    expect(formatRfEventKind("rollback_armed")).toBe("Testing Change");
    expect(formatRfEventKind("rollback_disarmed")).toBe("Change Verified");
  });
});
