import { describe, expect, test } from "bun:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import type {
  DohStatus,
  RfAutoResponse,
  RfDiagnosticsResponse,
  RouterStatus,
  SimSlotStatus,
  SmsForwardingConfig,
  SoftApConfig,
  TrafficSummary,
} from "@/api/types";
import { SignalOptimizationSection } from "@/components/cellular/AutoPilotRfCard";
import { BandsRfTab } from "@/components/cellular/BandsRfTab";
import { EsimAutoFailoverCard } from "@/components/cellular/EsimAutoFailoverCard";
import { EsimSimTab } from "@/components/cellular/EsimSimTab";
import { RfDiagnosticsSummary } from "@/components/cellular/RfDiagnosticsSummary";
import { SmsComposeForm } from "@/components/cellular/SmsComposeForm";
import { SmsForwardingRetryQueue } from "@/components/cellular/SmsForwardingRetryQueue";
import { SmsForwardingSection } from "@/components/cellular/SmsForwardingSection";
import { TopologyTab } from "@/components/clients/TopologyTab";
import { WifiApTab } from "@/components/clients/WifiApTab";
import { WifiQrCard } from "@/components/clients/WifiQrCard";
import { TooltipProvider } from "@/components/ui/tooltip";
import { readFixture } from "./test-helpers";

function renderWithClient(qc: QueryClient, node: React.ReactElement): string {
  return renderToStaticMarkup(
    <QueryClientProvider client={qc}>
      <TooltipProvider>{node}</TooltipProvider>
    </QueryClientProvider>,
  );
}

describe("TopologyTab live telemetry binding", () => {
  test("does not leak hardcoded IPs, ports, WAN names, device name, or 5G when unloaded", () => {
    const qc = new QueryClient();
    const html = renderWithClient(qc, <TopologyTab />);
    expect(html).toContain("Core Gateway");
    expect(html).not.toContain("LA7-5G");
    expect(html).not.toContain("192.168.43.1");
    expect(html).not.toContain("192.168.42.1");
    expect(html).not.toContain(":5354");
    expect(html).not.toContain("ccmni");
    expect(html).not.toContain("ap0");
    expect(html).not.toContain("rndis0");
    expect(html).not.toContain("tailscale0");
    expect(html).not.toContain("5G Cellular WAN");
  });

  test("renders live status, traffic WAN interfaces, and DoH listen address", () => {
    const qc = new QueryClient();
    const status = {
      ...readFixture<RouterStatus>("status.json"),
      device_name: "FieldBox-9",
      lan_ip: "10.77.0.1",
      usb_ip: "10.88.0.1",
      network_mode: "LTE-A",
      doh_enabled: true,
    };
    const traffic: TrafficSummary = {
      ...readFixture<TrafficSummary>("traffic.json"),
      interfaces: [
        {
          interface: "ccmni0",
          role: "wan",
          rx_bytes: 1000,
          tx_bytes: 500,
          rx_packets: 10,
          tx_packets: 5,
          rx_mbps: 12.5,
          tx_mbps: 3.1,
        },
      ],
    };
    const doh: DohStatus = {
      ...readFixture<DohStatus>("services-doh.json"),
      listen_addr: "127.0.0.1:6354",
    };
    qc.setQueryData(["traffic"], traffic);
    qc.setQueryData(["doh"], doh);

    const html = renderWithClient(qc, <TopologyTab status={status} />);
    expect(html).toContain("Cellular WAN (ccmni0)");
    expect(html).toContain("FieldBox-9 Core Gateway");
    expect(html).toContain("SoftAP: 10.77.0.1");
    expect(html).toContain("USB RNDIS: 10.88.0.1");
    expect(html).toContain("DoH (127.0.0.1:6354): Active");
    expect(html).toContain("LTE-A");
  });
});

describe("WifiApTab and WifiQrCard live SSID handling", () => {
  test("does not fall back to hardcoded OpenLinklan SSID before config loads", () => {
    const qc = new QueryClient();
    const tabHtml = renderWithClient(qc, <WifiApTab onRequestConfirm={() => {}} onToast={() => {}} />);
    expect(tabHtml).not.toContain("OpenLinklan");

    const qrHtml = renderToStaticMarkup(
      <WifiQrCard
        ssid=""
        securityType="wpa2"
        txPowerDbmLabel={null}
        isOpen={false}
        canRenderQr={false}
        wifiQrPayload=""
        onToast={() => {}}
      />,
    );
    expect(qrHtml).toContain("--");
    expect(qrHtml).not.toContain("OpenLinklan");
  });

  test("renders live SSID and QR payload when loaded", () => {
    const qc = new QueryClient();
    const softAp: SoftApConfig = {
      ...readFixture<SoftApConfig>("wifi-softap.json"),
      ssid: "CustomTravelAP",
    };
    qc.setQueryData(["wifi-softap"], softAp);
    const html = renderWithClient(qc, <WifiApTab onRequestConfirm={() => {}} onToast={() => {}} />);
    expect(html).toContain("CustomTravelAP");
  });
});

describe("Cellular components live API binding", () => {
  test("BandsRfTab omits guessed summaries before bands/diagnostics/status load", () => {
    const qc = new QueryClient();
    const html = renderWithClient(qc, <BandsRfTab onRequestConfirm={() => {}} onToast={() => {}} />);
    expect(html).not.toContain("0 visible");
    expect(html).not.toContain("All Bands");
    expect(html).not.toContain("Unlocked");
    expect(html).toContain("Loading…");
  });

  test("RfDiagnosticsSummary distinguishes 5G SA, NSA, LTE Only, and unloaded diagnostics", () => {
    const baseDiag = readFixture<RfDiagnosticsResponse>("modem-rf-diagnostics.json");
    const unloadedHtml = renderToStaticMarkup(
      <TooltipProvider>
        <RfDiagnosticsSummary
          status={{ ...readFixture<RouterStatus>("status.json"), network_mode: "LTE", rf_score: 75 }}
        />
      </TooltipProvider>,
    );
    expect(unloadedHtml).toContain("LTE");
    expect(unloadedHtml).not.toContain("LTE / Ready");

    const saHtml = renderToStaticMarkup(
      <TooltipProvider>
        <RfDiagnosticsSummary
          diagnostics={{
            ...baseDiag,
            lte_anchor: null,
            nr_leg: { rsrp: -85, rsrq: -9, sinr: 16, rssi: -60, band: "n78" },
            nr_restricted: false,
            endc_deactivated: false,
          }}
        />
      </TooltipProvider>,
    );
    expect(saHtml).toContain("5G SA Active");
    expect(saHtml).not.toContain("NSA Active");

    const nsaHtml = renderToStaticMarkup(
      <TooltipProvider>
        <RfDiagnosticsSummary
          diagnostics={{
            ...baseDiag,
            lte_anchor: { rsrp: -90, rsrq: -10, sinr: 12, rssi: -65, band: "B28" },
            nr_leg: { rsrp: -88, rsrq: -9, sinr: 15, rssi: -62, band: "n78" },
            nr_restricted: false,
            endc_deactivated: false,
          }}
        />
      </TooltipProvider>,
    );
    expect(nsaHtml).toContain("NSA Active");

    const lteOnlyHtml = renderToStaticMarkup(
      <TooltipProvider>
        <RfDiagnosticsSummary
          diagnostics={{
            ...baseDiag,
            lte_anchor: { rsrp: -90, rsrq: -10, sinr: 12, rssi: -65, band: "B3" },
            nr_leg: null,
            nr_restricted: false,
            endc_deactivated: false,
          }}
        />
      </TooltipProvider>,
    );
    expect(lteOnlyHtml).toContain("LTE Only");
  });

  test("SignalOptimizationSection avoids hardcoded /3 hr CFUN reset cap", () => {
    const qc = new QueryClient();
    const base = readFixture<RfAutoResponse>("modem-rf-auto.json");
    const data: RfAutoResponse = {
      ...base,
      status: { ...base.status, cfun_resets_1h: 2 },
    };
    const html = renderWithClient(
      qc,
      <SignalOptimizationSection
        data={data}
        isPending={false}
        isError={false}
        onRetry={() => {}}
        onRequestConfirm={() => {}}
        onToast={() => {}}
      />,
    );
    expect(html).toContain("(2 in 1h)");
    expect(html).not.toContain("/3 hr");
  });

  test("EsimSimTab hides active slot badge while loading and shows live Slot 0 when loaded", () => {
    const loadingQc = new QueryClient();
    const loadingHtml = renderWithClient(
      loadingQc,
      <EsimSimTab onRequestConfirm={() => {}} onToast={() => {}} />,
    );
    expect(loadingHtml).not.toContain("Slot 1 Active");

    const loadedQc = new QueryClient();
    const slot0: SimSlotStatus = {
      slot: 0,
      active_slot_label: "physical_sim_0",
      physical_sim_present: true,
      euicc_present: false,
      telephony_sub_id: 2,
    };
    loadedQc.setQueryData(["modem-sim-slot"], slot0);
    const loadedHtml = renderWithClient(
      loadedQc,
      <EsimSimTab onRequestConfirm={() => {}} onToast={() => {}} />,
    );
    expect(loadedHtml).toContain("Slot 0 Active");
    expect(loadedHtml).toContain("SIM Inserted");
    expect(loadedHtml).toContain("Unavailable");
  });

  test("EsimAutoFailoverCard renders server max_switches_per_hour", () => {
    const qc = new QueryClient();
    qc.setQueryData(["esim-auto-policy"], {
      config: {
        enabled: true,
        failover_on_dead_wan: true,
        failover_on_quota_pct: 90,
        failover_on_poor_rf: false,
        poor_rf_rsrp_dbm: -120,
        poor_rf_sinr_db: 0,
        poor_rf_dwell_s: 300,
        country_mcc_auto_switch: false,
        country_mcc_dwell_s: 600,
        roaming_guard_enabled: true,
        dwell_s: 1800,
        max_switches_per_hour: 1,
      },
      status: {
        active_slot: 1,
        active_profile_key: "p_home",
        serving_mcc: "310",
        switches_last_hour: 0,
        dwell_remaining_s: 0,
        paused_by_esim_lock: false,
        last_switch_reason: null,
        last_switch_at: null,
        self_heal_exhausted: false,
      },
    });
    const html = renderWithClient(
      qc,
      <EsimAutoFailoverCard onRequestConfirm={() => {}} onToast={() => {}} />,
    );
    expect(html).toContain("0 / 1");
  });

  test("SMS forwarding queue and compose form avoid hardcoded 50-entry and Slot 1 fallbacks", () => {
    const emptyQueueHtml = renderToStaticMarkup(
      <SmsForwardingRetryQueue isFetching={false} onRefresh={() => {}} />,
    );
    expect(emptyQueueHtml).toContain("Offline Retry Queue");
    expect(emptyQueueHtml).not.toContain("/ 50");

    const loadedQueueHtml = renderToStaticMarkup(
      <SmsForwardingRetryQueue
        queue={{ max_entries: 50, pending_count: 3, entries: [] }}
        isFetching={false}
        onRefresh={() => {}}
      />,
    );
    expect(loadedQueueHtml).toContain("Offline Retry Queue (3 / 50)");

    const qc = new QueryClient();
    const fwdUnloaded = renderWithClient(qc, <SmsForwardingSection onToast={() => {}} />);
    expect(fwdUnloaded).not.toContain("Retry Queue: 0/50");
    expect(fwdUnloaded).not.toContain("50-entry");

    const fwdFixture = readFixture<SmsForwardingConfig>("sms-forwarding.json");
    qc.setQueryData(["sms-forwarding"], fwdFixture);
    const fwdLoaded = renderWithClient(qc, <SmsForwardingSection onToast={() => {}} />);
    expect(fwdLoaded).toContain(
      `Retry Queue: ${fwdFixture.retry_queue.pending_count}/${fwdFixture.retry_queue.max_entries}`,
    );

    const composeUnloaded = renderToStaticMarkup(
      <SmsComposeForm
        body=""
        slot={null}
        isSending={false}
        onBodyChange={() => {}}
        onSlotChange={() => {}}
        onSubmit={() => {}}
      />,
    );
    expect(composeUnloaded).toContain("Active SIM");
  });
});
