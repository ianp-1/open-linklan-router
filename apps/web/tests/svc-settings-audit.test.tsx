import { describe, expect, test } from "bun:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import type {
  ControlsState,
  ObservabilityStatus,
  OtaStatus,
  PowerChargingStatus,
  ThermalGovernorResponse,
} from "@/api/types";
import { TailscaleConfigCard } from "@/components/services/TailscaleConfigCard";
import { TailscaleExitNodeCard } from "@/components/services/TailscalePeersSection";
import { deriveLanSlash24 } from "@/components/services/TailscaleTab";
import { DESK_PRESETS, DeskBatteryCard } from "@/components/settings/DeskBatteryCard";
import { La7RouterDiagram } from "@/components/settings/La7RouterDiagram";
import { ObservabilityCard } from "@/components/settings/ObservabilityCard";
import { ThermalGovernorCard } from "@/components/settings/ThermalGovernorCard";
import { UpdatesTab } from "@/components/settings/UpdatesTab";
import { TooltipProvider } from "@/components/ui/tooltip";
import { inferDeskChargePreset } from "@/lib/sse";
import { readFixture } from "./test-helpers";

describe("services & settings hardcoded-value audit", () => {
  test("deriveLanSlash24 derives /24 from live router lan_ip and rejects invalid input", () => {
    expect(deriveLanSlash24("192.168.43.1")).toBe("192.168.43.0/24");
    expect(deriveLanSlash24("10.20.30.1")).toBe("10.20.30.0/24");
    expect(deriveLanSlash24("192.168.999.1")).toBeNull();
    expect(deriveLanSlash24("")).toBeNull();
    expect(deriveLanSlash24(null)).toBeNull();
  });

  test("La7RouterDiagram avoids demo telemetry defaults and renders live preview data", () => {
    const controls = readFixture<ControlsState>("controls.json");
    const neutralHtml = renderToStaticMarkup(
      <La7RouterDiagram
        selectedHotspot="power"
        onSelectHotspot={() => {}}
        bindings={controls.bindings}
        interceptPowerButton={true}
        lcdPage={0}
      />,
    );
    expect(neutralHtml).not.toContain("13:14");
    expect(neutralHtml).not.toContain("148 Mbps");
    expect(neutralHtml).not.toContain("n78 · -84 dBm");
    expect(neutralHtml).toContain("-- Mbps");

    const livePage0 = renderToStaticMarkup(
      <La7RouterDiagram
        selectedHotspot="power"
        onSelectHotspot={() => {}}
        bindings={controls.bindings}
        interceptPowerButton={true}
        lcdPage={0}
        preview={{
          clockText: "09:42",
          networkBadge: "LTE-A",
          throughputText: "72 Mbps",
          bandRsrpText: "B66 · -91 dBm",
        }}
      />,
    );
    expect(livePage0).toContain("09:42");
    expect(livePage0).toContain("LTE-A");
    expect(livePage0).toContain("72 Mbps");
    expect(livePage0).toContain("B66 · -91 dBm");

    const neutralPage3 = renderToStaticMarkup(
      <La7RouterDiagram
        selectedHotspot="side"
        onSelectHotspot={() => {}}
        bindings={controls.bindings}
        interceptPowerButton={false}
        lcdPage={3}
      />,
    );
    expect(neutralPage3).not.toContain("38.2°C");
    expect(neutralPage3).not.toContain("80% Cap");
    expect(neutralPage3).toContain("-- Cap");
  });

  test("ObservabilityCard renders disabled OTLP state with empty endpoint", () => {
    const qc = new QueryClient();
    const obs: ObservabilityStatus = {
      enabled: false,
      endpoint: "",
      service_name: "linklan-agent",
      traces_enabled: true,
      logs_enabled: true,
      metrics_enabled: true,
      log_level: "info",
      metrics_interval_s: 60,
      headers_configured: false,
      header_keys: [],
      exported_spans: 0,
      exported_logs: 0,
      exported_metrics: 0,
      dropped_items: 0,
      env_override: false,
    };
    qc.setQueryData(["observability-settings"], obs);
    const html = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <TooltipProvider>
          <ObservabilityCard onToast={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    expect(html).toContain("OpenTelemetry (OTLP)");
    expect(html).toContain("Off");
  });

  test("DeskBatteryCard renders live charging state cleanly", () => {
    const qc = new QueryClient();
    const charging: PowerChargingStatus = {
      enable_sc: true,
      sc_tuisoc: 60,
      sc_ibat_limit: 1500,
      battery_pct: 58,
      charging_state: "Not charging",
      voltage_mv: 3890,
      current_ma: 0,
      charging_watts: 0,
      pdc_max_watts: 15,
      temp_c: 31.2,
      cycle_count: 14,
      health: "Good",
      charge_full_uah: 4_800_000,
      charge_full_design: 5_000_000,
      charge_full_design_anomaly: false,
      design_ratio_pct: 96,
      desk_preset: "desk_60",
      top_up_active: false,
    };
    qc.setQueryData(["power-charging"], charging);
    const html = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <TooltipProvider>
          <DeskBatteryCard charging={charging} onToast={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    expect(html).toContain("58%");
    expect(html).toContain("60%");
    expect(html).not.toContain("5G router load");
  });

  test("Custom desk preset enables smart charging from Off and preserves custom on slider move", () => {
    const customPreset = DESK_PRESETS.find((p) => p.id === "custom");
    expect(customPreset?.enableSc).toBe(true);
    const nextEnableSc = customPreset?.enableSc ?? false;
    expect(inferDeskChargePreset(nextEnableSc, 75)).toBe("custom");
  });

  test("DeskBatteryCard shows thermal protection notice and preserves saved cap when thermal_cap_active is true", () => {
    const qc = new QueryClient();
    const charging: PowerChargingStatus = {
      enable_sc: true,
      sc_tuisoc: 80,
      sc_ibat_limit: 1500,
      battery_pct: 72,
      charging_state: "Capped",
      voltage_mv: 3980,
      current_ma: 0,
      charging_watts: 0,
      pdc_max_watts: 15,
      temp_c: 42.1,
      cycle_count: 14,
      health: "Good",
      charge_full_uah: 4_800_000,
      charge_full_design: 5_000_000,
      charge_full_design_anomaly: false,
      design_ratio_pct: 96,
      desk_preset: "daily_80",
      top_up_active: false,
      thermal_cap_active: true,
    };
    qc.setQueryData(["power-charging"], charging);
    const html = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <TooltipProvider>
          <DeskBatteryCard charging={charging} onToast={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    expect(html).toContain('role="status"');
    expect(html).toContain("Thermal Protection");
    expect(html).toContain("50%");
    expect(html).toContain("80%");
  });

  test("ThermalGovernorCard renders Charge Cap 50% when thermal_cap_active is true even if sc_tuisoc is 80", () => {
    const qc = new QueryClient();
    const gov = readFixture<ThermalGovernorResponse>("power-thermal-governor.json");
    qc.setQueryData(["power-thermal-governor"], {
      ...gov,
      stage: "stage1",
      charging_paused: true,
      nr_scg_shed: false,
      lcd_dimmed: false,
    });
    const charging: PowerChargingStatus = {
      ...readFixture<PowerChargingStatus>("power-charging.json"),
      charging_state: "Charging",
      enable_sc: true,
      sc_tuisoc: 80,
      thermal_cap_active: true,
    };
    qc.setQueryData(["power-charging"], charging);
    const html = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <TooltipProvider>
          <ThermalGovernorCard charging={charging} onToast={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    expect(html).toContain("Charge Cap 50%");
  });

  test("TailscaleConfigCard uses live lanSubnet and TailscaleExitNodeCard uses neutral Direct label", () => {
    const withSubnet = renderToStaticMarkup(
      <TooltipProvider>
        <TailscaleConfigCard
          enabled={true}
          subnetRoute={true}
          lanSubnet="10.42.0.0/24"
          ipv6Protection={true}
          serverMode="cloud"
          loginServerUrl=""
          serverError={null}
          extraRoutes=""
          tetherOffloadDisabled={true}
          loginPending={false}
          savePending={false}
          onEnabledChange={() => {}}
          onSubnetRouteChange={() => {}}
          onIpv6ProtectionChange={() => {}}
          onServerModeChange={() => {}}
          onLoginServerUrlChange={() => {}}
          onExtraRoutesChange={() => {}}
          onRequestLogin={() => {}}
          onSave={() => {}}
        />
      </TooltipProvider>,
    );
    expect(withSubnet).toContain("Advertise LAN Subnet");
    expect(withSubnet).toContain('id="ts-subnet-route"');
    expect(withSubnet).not.toContain("192.168.43.0/24");
    expect(withSubnet).not.toContain("192.168.42.0/24");

    const openWithFallback = renderToStaticMarkup(
      <TooltipProvider>
        <TailscaleConfigCard
          enabled={true}
          subnetRoute={true}
          lanSubnet="10.42.0.0/24"
          ipv6Protection={true}
          serverMode="custom"
          loginServerUrl=""
          serverError={null}
          extraRoutes=""
          tetherOffloadDisabled={true}
          loginPending={false}
          savePending={false}
          onEnabledChange={() => {}}
          onSubnetRouteChange={() => {}}
          onIpv6ProtectionChange={() => {}}
          onServerModeChange={() => {}}
          onLoginServerUrlChange={() => {}}
          onExtraRoutesChange={() => {}}
          onRequestLogin={() => {}}
          onSave={() => {}}
        />
      </TooltipProvider>,
    );
    expect(openWithFallback).toContain("198.51.100.0/24");
    expect(openWithFallback).not.toContain("192.168.42.0/24");

    const withoutSubnet = renderToStaticMarkup(
      <TooltipProvider>
        <TailscaleConfigCard
          enabled={true}
          subnetRoute={false}
          lanSubnet={null}
          ipv6Protection={true}
          serverMode="cloud"
          loginServerUrl=""
          serverError={null}
          extraRoutes=""
          tetherOffloadDisabled={true}
          loginPending={false}
          savePending={false}
          onEnabledChange={() => {}}
          onSubnetRouteChange={() => {}}
          onIpv6ProtectionChange={() => {}}
          onServerModeChange={() => {}}
          onLoginServerUrlChange={() => {}}
          onExtraRoutesChange={() => {}}
          onRequestLogin={() => {}}
          onSave={() => {}}
        />
      </TooltipProvider>,
    );
    expect(withoutSubnet).not.toContain("Advertise LAN Subnet");

    const exitHtml = renderToStaticMarkup(
      <TooltipProvider>
        <TailscaleExitNodeCard
          peers={[]}
          exitNodeEnabled={false}
          exitNodeId={null}
          running={true}
          disabled={false}
          onSelectExitNode={() => {}}
        />
      </TooltipProvider>,
    );
    expect(exitHtml).toContain("None (Direct)");
    expect(exitHtml).not.toContain("Direct 5G");
  });

  test("UpdatesTab omits fake v1.0.0 fallback when version is not yet loaded", () => {
    const qc = new QueryClient();
    const html = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <TooltipProvider>
          <UpdatesTab ota={undefined as unknown as OtaStatus} onToast={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    expect(html).not.toContain("v1.0.0");
  });
});
