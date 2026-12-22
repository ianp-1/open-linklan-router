import {
  ArrowDown,
  ArrowUp,
  Cable,
  ChevronRight,
  Compass,
  CreditCard,
  Globe,
  Shield,
  Signal,
  Wifi,
} from "lucide-react";
import { useState } from "react";
import type {
  ChartMetric,
  ClientsResponse,
  FreshnessState,
  PowerChargingStatus,
  PowerThermalsStatus,
  RouterStatus,
  SectionId,
  TelemetryHistory,
} from "@/api/types";
import { ClientDeviceIcon } from "@/components/clients/ClientDeviceIcon";
import { BatteryThermalCard } from "@/components/dashboard/BatteryThermalCard";
import { SignalSpectrumGauge } from "@/components/dashboard/DashboardVisuals";
import { TelemetryHistoryCard } from "@/components/dashboard/TelemetryHistoryCard";
import { formatConnectionLabel, StatusBadge } from "@/components/status";
import { Card, CardAction, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { isSectionId } from "@/lib/navigation";
import { isRfAutoActionable, rfAutoStateMeta } from "@/lib/rf";
import { cn } from "@/lib/utils";
import { formatWanActiveLabel } from "@/lib/wan";

export function DashboardPage({
  status,
  history,
  clients,
  charging,
  thermals,
  freshness,
  navigate,
  onPrefetchSection,
}: {
  status?: RouterStatus;
  history?: TelemetryHistory;
  clients?: ClientsResponse;
  charging?: PowerChargingStatus;
  thermals?: PowerThermalsStatus;
  freshness: FreshnessState;
  navigate: (path: string) => void;
  onPrefetchSection?: (section: SectionId, sub?: string) => void;
}) {
  const [chartMetric, setChartMetric] = useState<ChartMetric>("throughput");

  if (!status) {
    return (
      <section className="flex flex-col gap-5" aria-busy="true" aria-label="Loading router telemetry">
        <div className="grid grid-cols-1 items-stretch gap-5 @4xl:grid-cols-[minmax(0,1.65fr)_minmax(340px,1fr)]">
          <Card className="h-full">
            <CardHeader>
              <Skeleton className="h-5 w-44" />
              <Skeleton className="h-6 w-24 rounded-full" />
            </CardHeader>
            <CardContent className="space-y-4">
              <Skeleton className="h-4 w-72" />
              <Skeleton className="h-9 w-56" />
              <Skeleton className="h-8 w-full" />
            </CardContent>
          </Card>
          <Card className="h-full">
            <CardHeader>
              <Skeleton className="h-5 w-48" />
              <Skeleton className="h-6 w-20 rounded-full" />
            </CardHeader>
            <CardContent className="space-y-4">
              <Skeleton className="h-9 w-24" />
              <Skeleton className="h-2.5 w-full rounded-full" />
              <Skeleton className="h-10 w-full" />
              <Skeleton className="h-10 w-full" />
            </CardContent>
          </Card>
        </div>
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          {Array.from({ length: 4 }, (_, idx) => (
            <Skeleton key={idx} className="h-[62px] rounded-xl" />
          ))}
        </div>
        <div className="grid grid-cols-1 items-stretch gap-5 @4xl:grid-cols-[minmax(0,1.65fr)_minmax(340px,1fr)]">
          <Card className="h-full">
            <CardHeader>
              <Skeleton className="h-5 w-52" />
            </CardHeader>
            <CardContent>
              <Skeleton className="h-[224px] w-full rounded-lg" />
            </CardContent>
          </Card>
          <Card className="h-full">
            <CardHeader>
              <Skeleton className="h-5 w-40" />
            </CardHeader>
            <CardContent className="space-y-3">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </CardContent>
          </Card>
        </div>
      </section>
    );
  }

  const isOffline = freshness === "offline";
  const isSuspended = status.airplane_mode || isOffline;
  const activeDl = isSuspended ? 0 : status.dl_mbps;
  const activeUl = isSuspended ? 0 : status.ul_mbps;
  const summaryLine = status.airplane_mode
    ? ["Cellular Radio Off", status.carrier_name].filter(Boolean).join(" · ")
    : isOffline
      ? ["Link Offline", status.carrier_name].filter(Boolean).join(" · ")
      : [`${status.network_mode || "Cellular"} Connected`, status.carrier_name, status.ca_summary]
          .filter(Boolean)
          .join(" · ");

  const clientRows = clients?.clients ?? [];
  const rateMetrics = [
    {
      value: activeDl,
      icon: ArrowDown,
      box: "bg-chart-dl/12 text-chart-dl-text",
      text: "text-chart-dl-text",
    },
    { value: activeUl, icon: ArrowUp, box: "bg-chart-ul/12 text-chart-ul-text", text: "text-chart-ul-text" },
  ];

  const activeWan = status.active_wan ?? (status.airplane_mode ? "none" : "cellular");
  const wanLabel = formatWanActiveLabel(activeWan, status.network_mode);
  const wanFailover = Boolean(status.wan_failover_active);
  const wanCaptive = Boolean(status.captive_portal_active);
  const WanIcon =
    activeWan === "ethernet" ? Cable : activeWan === "wifi" ? Wifi : activeWan === "none" ? Globe : Signal;
  const wanPillText = wanCaptive
    ? `${wanLabel} · Captive Portal`
    : wanFailover
      ? `${wanLabel} · Failover`
      : `WAN: ${wanLabel}`;
  const wanPillToneClass =
    activeWan === "none"
      ? "border-status-bad/30 bg-status-bad-soft text-status-bad hover:bg-status-bad-soft/80"
      : wanCaptive || wanFailover
        ? "border-status-warn/30 bg-status-warn-soft text-status-warn hover:bg-status-warn-soft/80"
        : "border-border bg-secondary/60 text-foreground hover:bg-accent hover:text-primary-text";

  const shortcuts = [
    {
      id: "esim",
      label: "eSIM",
      sub: status.carrier_name || "SIM & Profiles",
      icon: CreditCard,
      path: "/internet/esim",
      tint: "text-chart-dl-text",
    },
    {
      id: "wifi",
      label: "Wi-Fi",
      sub: "SoftAP & QR",
      icon: Wifi,
      path: "/network/wifi",
      tint: "text-chart-dl-text",
    },
    {
      id: "vpn",
      label: "VPN",
      sub:
        status.tailscale_connected || status.tailscale_ip
          ? "Tailscale On"
          : (status.active_vpn_count ?? 0) > 0
            ? `${status.active_vpn_count} VPN Active`
            : "Tailscale & WG",
      icon: Shield,
      path: "/services/vpn",
      tint: "text-chart-ul-text",
    },
    {
      id: "wan",
      label: "Multi-WAN",
      sub: wanFailover ? `${wanLabel} Failover` : `Active: ${wanLabel}`,
      icon: WanIcon,
      path: "/internet/wan",
      tint: wanFailover || wanCaptive ? "text-status-warn" : "text-primary-text",
    },
  ];

  return (
    <div className="flex flex-col gap-5">
      <div className="grid grid-cols-1 items-stretch gap-5 @4xl:grid-cols-[minmax(0,1.65fr)_minmax(340px,1fr)]">
        <Card className="h-full">
          <CardHeader>
            <CardTitle className="text-balance">Router &amp; Carrier Health</CardTitle>
            <CardAction>
              <button
                type="button"
                onClick={() => navigate("/internet/wan")}
                onMouseEnter={() => onPrefetchSection?.("internet", "wan")}
                onFocus={() => onPrefetchSection?.("internet", "wan")}
                onTouchStart={() => onPrefetchSection?.("internet", "wan")}
                aria-label={`Active WAN ${wanPillText}. Open Internet and Multi-WAN settings`}
                title={activeWan === "wifi" && status.wifi_wan_ssid ? status.wifi_wan_ssid : undefined}
                className={cn(
                  "inline-flex min-h-11 items-center gap-1.5 rounded-full border px-3 py-1 text-[0.8125rem] font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-7",
                  wanPillToneClass,
                )}
              >
                <WanIcon className="size-3.5 shrink-0" strokeWidth={1.75} aria-hidden="true" />
                <span>{wanPillText}</span>
                <ChevronRight
                  className="size-3.5 shrink-0 opacity-70"
                  strokeWidth={1.75}
                  aria-hidden="true"
                />
              </button>
              <StatusBadge
                tone={status.airplane_mode ? "warn" : isOffline ? "bad" : "good"}
                label={status.airplane_mode ? "Radio Suspended" : isOffline ? "Offline" : "Connected"}
                className="gap-2 px-3 py-1"
              />
            </CardAction>
          </CardHeader>

          <CardContent className="flex flex-1 flex-col gap-4">
            <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
              <p className="text-sm font-medium text-foreground">{summaryLine}</p>
              <span className="text-[0.8125rem] font-medium text-muted-foreground tabular-mono">
                {isSuspended ? "IP: Disconnected" : status.wan_ip ? `IP: ${status.wan_ip}` : "IP: Pending"}
              </span>
            </div>

            <div className="flex flex-wrap items-baseline gap-x-7 gap-y-2 tabular-nums" aria-live="off">
              {rateMetrics.map(({ value, icon: Icon, box, text }, idx) => (
                <div key={idx} className="flex items-baseline gap-2">
                  <span
                    className={cn(
                      "inline-flex size-7 items-center justify-center self-center rounded-lg",
                      box,
                    )}
                  >
                    <Icon className="size-4" strokeWidth={2.25} aria-hidden="true" />
                  </span>
                  <span className={cn("text-[1.75rem] leading-tight font-semibold tracking-[-0.02em]", text)}>
                    {value.toFixed(1)}
                  </span>
                  <span className={cn("text-sm font-semibold", text)}>Mbps</span>
                </div>
              ))}
            </div>

            <SignalSpectrumGauge
              rsrp={status.rsrp}
              signalQuality={status.signal_quality}
              airplaneMode={status.airplane_mode}
              freshness={freshness}
              networkMode={status.network_mode}
            />
          </CardContent>

          {!isSuspended && (
            <CardFooter className="text-[0.8125rem] tabular-nums">
              <div className="flex flex-wrap items-center gap-2 text-muted-foreground">
                {isRfAutoActionable(status.rf_auto_state) ? (
                  <StatusBadge
                    tone={rfAutoStateMeta(status.rf_auto_state).tone}
                    label={rfAutoStateMeta(status.rf_auto_state).label}
                  />
                ) : (
                  status.rf_auto_state &&
                  status.rf_auto_state !== "disabled" && <span>Automatic signal optimization on</span>
                )}
              </div>
              <button
                type="button"
                onClick={() => navigate("/internet/radio?finder=1")}
                onMouseEnter={() => onPrefetchSection?.("internet", "radio")}
                onFocus={() => onPrefetchSection?.("internet", "radio")}
                className="-ml-2 inline-flex min-h-11 items-center gap-1.5 rounded-md px-2 text-[0.8125rem] font-medium text-primary-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:ml-0 sm:min-h-8"
              >
                <Compass className="size-3.5 shrink-0" strokeWidth={1.75} aria-hidden="true" />
                <span>Signal Finder</span>
              </button>
            </CardFooter>
          )}
        </Card>

        <BatteryThermalCard
          status={status}
          charging={charging}
          thermals={thermals}
          navigate={navigate}
          onPrefetchSection={onPrefetchSection}
        />
      </div>

      <nav aria-label="Quick shortcuts" className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        {shortcuts.map(({ id, label, sub, icon: Icon, path, tint }) => {
          const [, sec, subSec] = path.split("/");
          const triggerPrefetch = () => {
            if (isSectionId(sec)) {
              onPrefetchSection?.(sec, subSec);
            }
          };
          return (
            <button
              key={id}
              type="button"
              onClick={() => navigate(path)}
              onMouseEnter={triggerPrefetch}
              onFocus={triggerPrefetch}
              onTouchStart={triggerPrefetch}
              className="group flex min-h-[60px] items-center justify-between gap-2 rounded-xl border border-border bg-card px-3 py-2.5 text-left transition-colors hover:bg-accent/50 active:scale-[0.99] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:gap-3 sm:px-4 sm:py-3"
            >
              <div className="flex min-w-0 items-center gap-2.5 sm:gap-3">
                <span
                  className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-secondary/75 sm:size-9"
                  aria-hidden="true"
                >
                  <Icon
                    className={cn("size-4 transition-transform duration-150 group-hover:scale-105", tint)}
                    strokeWidth={1.75}
                  />
                </span>
                <div className="min-w-0">
                  <div className="truncate text-sm font-medium text-foreground">{label}</div>
                  <div className="truncate text-[0.8125rem] text-muted-foreground">{sub}</div>
                </div>
              </div>
              <ChevronRight
                className="size-4 shrink-0 text-muted-foreground transition-transform duration-150 group-hover:translate-x-0.5"
                strokeWidth={1.75}
                aria-hidden="true"
              />
            </button>
          );
        })}
      </nav>

      <div className="grid grid-cols-1 items-stretch gap-5 @4xl:grid-cols-[minmax(0,1.65fr)_minmax(340px,1fr)]">
        <TelemetryHistoryCard
          samples={history?.samples ?? []}
          metric={chartMetric}
          onMetricChange={setChartMetric}
          dlMbps={activeDl}
          ulMbps={activeUl}
          rsrp={status.rsrp}
          sinr={status.sinr}
          airplaneMode={isSuspended}
        />

        <Card className="h-full">
          <CardHeader>
            <CardTitle className="text-balance">Connected Clients</CardTitle>
            <button
              type="button"
              onClick={() => navigate("/network/clients")}
              className="inline-flex min-h-11 items-center gap-0.5 rounded-md px-1.5 text-[0.8125rem] font-medium text-primary-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8"
            >
              <span>See All</span>
              <ChevronRight className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            </button>
          </CardHeader>

          <CardContent className="max-h-[280px] flex-1 divide-y divide-border overflow-y-auto pr-1">
            {clientRows.length === 0 ? (
              <div className="flex flex-col items-start gap-2 py-6 text-sm text-muted-foreground">
                <p>No active clients connected over Wi-Fi or USB RNDIS.</p>
                <button
                  type="button"
                  onClick={() => navigate("/network/wifi")}
                  className="min-h-11 text-[0.8125rem] font-medium text-primary-text hover:underline sm:min-h-9"
                >
                  Open Wi-Fi AP &amp; QR
                </button>
              </div>
            ) : (
              clientRows.map((client) => {
                const fmtRate = (v: number | null) =>
                  v === null ? "--" : `${(isSuspended || client.blocked ? 0 : v).toFixed(1)} Mbps`;
                return (
                  <div key={client.id} className="py-1 first:pt-0.5 last:pb-0">
                    <button
                      type="button"
                      onClick={() => navigate(`/network/clients?client=${encodeURIComponent(client.id)}`)}
                      className="-mx-2 flex min-h-11 w-[calc(100%+1rem)] items-center justify-between gap-3 rounded-lg px-2 py-2 text-left transition-colors hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <div className="flex min-w-0 items-center gap-3">
                        <ClientDeviceIcon
                          category={client.category}
                          icon={client.icon}
                          blocked={client.blocked}
                        />
                        <div className="min-w-0">
                          <div className="truncate text-sm font-medium text-foreground">{client.name}</div>
                          <div className="text-[0.8125rem] text-muted-foreground tabular-nums">
                            {formatConnectionLabel(client.connection, true)}
                            {client.blocked ? " · Paused" : ""}
                          </div>
                        </div>
                      </div>
                      <div
                        className="shrink-0 text-right text-[0.8125rem] leading-snug font-medium tabular-nums"
                        aria-live="off"
                      >
                        <div className="text-chart-dl-text">↓ {fmtRate(client.rx_mbps)}</div>
                        <div className="text-chart-ul-text">↑ {fmtRate(client.tx_mbps)}</div>
                      </div>
                    </button>
                  </div>
                );
              })
            )}
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
