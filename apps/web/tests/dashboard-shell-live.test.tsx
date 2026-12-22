import { describe, expect, test } from "bun:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PowerChargingStatus, PowerThermalsStatus, RouterStatus } from "@/api/types";
import { formatAuthDialogTitle } from "@/components/AuthDialog";
import { BatteryThermalCard, computeThermalBarPct } from "@/components/dashboard/BatteryThermalCard";
import { NetworkTopologyStrip, SignalSpectrumGauge } from "@/components/dashboard/DashboardVisuals";
import { FreshnessBanner } from "@/components/FreshnessBanner";
import { SidebarNav } from "@/components/SidebarNav";
import { TopHeader } from "@/components/TopHeader";
import { readFixture } from "./test-helpers";

describe("Dashboard and shell live telemetry bindings", () => {
  const baseStatus = readFixture<RouterStatus>("status.json");
  const baseCharging = readFixture<PowerChargingStatus>("power-charging.json");
  const baseThermals = readFixture<PowerThermalsStatus>("power-thermals.json");

  test("BatteryThermalCard uses live zone label and hot_c threshold scale", () => {
    expect(computeThermalBarPct(null, 80)).toBe(0);
    expect(computeThermalBarPct(60, null)).toBe(0);
    expect(computeThermalBarPct(60, undefined)).toBe(0);
    expect(computeThermalBarPct(50, 80)).toBe(50);
    expect(computeThermalBarPct(80, 80)).toBe(100);
    expect(computeThermalBarPct(60, 100)).toBe(50);

    const customThermals: PowerThermalsStatus = {
      ...baseThermals,
      thresholds: { elevated_c: 55, hot_c: 70 },
      zones: [
        {
          zone_id: 2,
          key: "mtktsbtsnrpa",
          label: "NR Sub-6 PA",
          temp_c: 45,
          elevated_c: 55,
          hot_c: 70,
          severity: "normal",
          highlight: true,
        },
      ],
    };
    const htmlWithZone = renderToStaticMarkup(
      createElement(BatteryThermalCard, {
        status: baseStatus,
        charging: baseCharging,
        thermals: customThermals,
        navigate: () => {},
      }),
    );
    expect(htmlWithZone).toContain("NR Sub-6 PA");
    expect(htmlWithZone).not.toContain("5G NR PA");
    expect(htmlWithZone).toContain("width:50%");

    const htmlMissing = renderToStaticMarkup(
      createElement(BatteryThermalCard, {
        status: baseStatus,
        charging: undefined,
        thermals: undefined,
        navigate: () => {},
      }),
    );
    expect(htmlMissing).toContain("Modem PA");
    expect(htmlMissing).not.toContain("5G NR PA");
    expect(htmlMissing).not.toContain("0.0°C");
    expect(htmlMissing).toContain("--");
  });

  test("DashboardVisuals derive signal and tower labels from networkMode", () => {
    const lteGauge = renderToStaticMarkup(
      createElement(SignalSpectrumGauge, {
        rsrp: -96,
        signalQuality: "fair",
        airplaneMode: false,
        freshness: "live",
        networkMode: "4G LTE",
      }),
    );
    expect(lteGauge).toContain("4G LTE Signal Quality");
    expect(lteGauge).not.toContain("5G Signal Quality");

    const fallbackGauge = renderToStaticMarkup(
      createElement(SignalSpectrumGauge, {
        rsrp: -96,
        signalQuality: "fair",
        airplaneMode: false,
        freshness: "live",
      }),
    );
    expect(fallbackGauge).toContain("Cellular Signal Quality");

    const lteTopology = renderToStaticMarkup(
      createElement(NetworkTopologyStrip, {
        primaryBand: "B66",
        rsrp: -96,
        deviceName: "Pocket-X",
        lanIp: "10.0.0.1",
        clientCount: 2,
        dlMbps: 55.2,
        airplaneMode: false,
        freshness: "live",
        networkMode: "LTE",
      }),
    );
    expect(lteTopology).toContain("LTE Tower");
    expect(lteTopology).not.toContain("5G Tower");
  });

  test("SidebarNav, TopHeader, FreshnessBanner, and AuthDialog use live metadata", () => {
    const sidebarHtml = renderToStaticMarkup(
      createElement(SidebarNav, {
        activeSection: "dashboard",
        freshness: "restarting",
        deviceName: "TravelBox-9",
        trialSecondsRemaining: 42,
        batteryPct: 77,
        paTempC: 41.2,
        mobileOpen: false,
        onCloseMobile: () => {},
        onNavigateSection: () => {},
        onSignOut: () => {},
      }),
    );
    expect(sidebarHtml).toContain("TravelBox-9 Local Router");
    expect(sidebarHtml).toContain("Restarting (42s)");
    expect(sidebarHtml).not.toContain("LA7-5G");

    const sidebarFallbackHtml = renderToStaticMarkup(
      createElement(SidebarNav, {
        activeSection: "dashboard",
        freshness: "stale",
        batteryPct: null,
        paTempC: null,
        mobileOpen: false,
        onCloseMobile: () => {},
        onNavigateSection: () => {},
        onSignOut: () => {},
      }),
    );
    expect(sidebarFallbackHtml).toContain("Router Local Router");
    expect(sidebarFallbackHtml).toContain("Stale (&gt;5s)");
    expect(sidebarFallbackHtml).not.toContain("LA7-5G");

    const headerHtml = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(TopHeader, {
          activeSection: "dashboard",
          freshness: "stale",
          theme: "light",
          onOpenMobileNav: () => {},
          onToggleTheme: () => {},
          onNavigate: () => {},
          onToast: () => {},
        }),
      ),
    );
    expect(headerHtml).toContain("Stale (&gt;5s)");

    const offlineWithIps = renderToStaticMarkup(
      createElement(FreshnessBanner, {
        freshness: "offline",
        usbIp: "10.10.42.1",
        lanIp: "10.10.43.1",
      }),
    );
    expect(offlineWithIps).toContain("10.10.42.1");
    expect(offlineWithIps).toContain("10.10.43.1");
    expect(offlineWithIps).not.toContain("192.168.");

    const offlineWithoutIps = renderToStaticMarkup(createElement(FreshnessBanner, { freshness: "offline" }));
    expect(offlineWithoutIps).not.toContain("192.168.");

    const restartingLive = renderToStaticMarkup(
      createElement(FreshnessBanner, { freshness: "restarting", trialSecondsRemaining: 27 }),
    );
    expect(restartingLive).toContain("27s OTA health trial active");

    const restartingUnknown = renderToStaticMarkup(
      createElement(FreshnessBanner, { freshness: "restarting" }),
    );
    expect(restartingUnknown).not.toContain("60s");

    expect(formatAuthDialogTitle("login", "FieldRouter-2")).toBe("Sign In to FieldRouter-2");
    expect(formatAuthDialogTitle("login", null)).toBe("Sign In to LA7-5G");
    expect(formatAuthDialogTitle("setup", "FieldRouter-2")).toBe("Set Router Password");
    expect(formatAuthDialogTitle("reauth", "FieldRouter-2")).toBe("Session Expired");
  });
});
