import { ChevronRight, Laptop, RadioTower, Router } from "lucide-react";
import type { ReactNode } from "react";
import type { FreshnessState, SignalQuality } from "@/api/types";
import { normalizeSignalQuality, signalQualityLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

function resolveNetworkPrefix(networkMode?: string | null): string {
  const trimmed = networkMode?.trim();
  if (!trimmed || trimmed.toLowerCase() === "unknown") return "Cellular";
  return trimmed;
}

export function SignalSpectrumGauge({
  rsrp,
  signalQuality,
  airplaneMode,
  freshness,
  networkMode,
}: {
  rsrp: number;
  signalQuality: SignalQuality;
  airplaneMode: boolean;
  freshness: FreshnessState;
  networkMode?: string | null;
}) {
  const disconnected = airplaneMode || freshness === "offline";
  const pct = Math.max(3, Math.min(97, ((rsrp + 120) / 50) * 100));
  const resolved = normalizeSignalQuality(rsrp, signalQuality);
  const qualityTone = disconnected
    ? "text-muted-foreground"
    : resolved === "strong" || resolved === "good"
      ? "text-status-good"
      : resolved === "fair"
        ? "text-status-warn"
        : "text-status-bad";

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-2 text-[0.8125rem]">
        <span className="font-medium text-muted-foreground">
          {resolveNetworkPrefix(networkMode)} Signal Quality
        </span>
        <span className={cn("font-semibold tabular-nums", qualityTone)} aria-live="off">
          {airplaneMode
            ? "Airplane"
            : freshness === "offline"
              ? "Offline"
              : `${rsrp.toFixed(0)} dBm · ${signalQualityLabel(resolved)}`}
        </span>
      </div>
      <div className="relative flex h-5 items-center overflow-x-clip">
        <div className={cn("signal-spectrum-bar h-2 w-full", disconnected && "opacity-35")} />
        {!disconnected && (
          <span
            style={{ transform: `translateX(${pct}%)` }}
            className="pointer-events-none absolute inset-0 flex items-center transition-transform duration-200 ease-out"
            aria-hidden="true"
          >
            <span className="size-4 -translate-x-1/2 rounded-full border-2 border-foreground bg-card ring-2 ring-card" />
          </span>
        )}
      </div>
      <div className="flex items-center justify-between text-[0.8125rem] text-muted-foreground tabular-nums">
        <span>-120</span>
        <span>-95</span>
        <span>-70 dBm</span>
      </div>
    </div>
  );
}

export function NetworkTopologyStrip({
  primaryBand,
  rsrp,
  deviceName,
  lanIp,
  clientCount,
  dlMbps,
  airplaneMode,
  freshness,
  networkMode,
}: {
  primaryBand: string;
  rsrp: number;
  deviceName: string;
  lanIp: string;
  clientCount: number;
  dlMbps: number;
  airplaneMode: boolean;
  freshness: FreshnessState;
  networkMode?: string | null;
}) {
  const disconnected = airplaneMode || freshness === "offline";
  const rateLabel = disconnected ? "0.0 Mbps" : `${dlMbps.toFixed(1)} Mbps`;
  const towerSub = airplaneMode
    ? "Radio Suspended"
    : freshness === "offline"
      ? "Link Offline"
      : `${primaryBand} · ${rsrp.toFixed(0)} dBm`;

  return (
    <div className="flex flex-col gap-4 py-1 sm:flex-row sm:items-center sm:justify-between">
      <TopologyNode
        icon={<RadioTower className="size-5" strokeWidth={1.75} aria-hidden="true" />}
        title={`${resolveNetworkPrefix(networkMode)} Tower`}
        subtitle={towerSub}
      />
      <TopologyLink />
      <TopologyNode
        icon={<Router className="size-5" strokeWidth={1.75} aria-hidden="true" />}
        title={deviceName}
        subtitle={lanIp}
        accent
        mono
      />
      <TopologyLink />
      <TopologyNode
        icon={<Laptop className="size-5" strokeWidth={1.75} aria-hidden="true" />}
        title={`${clientCount} ${clientCount === 1 ? "Client" : "Clients"}`}
        subtitle={rateLabel}
      />
    </div>
  );
}

function TopologyNode({
  icon,
  title,
  subtitle,
  accent = false,
  mono = false,
}: {
  icon: ReactNode;
  title: string;
  subtitle: string;
  accent?: boolean;
  mono?: boolean;
}) {
  return (
    <div className="flex shrink-0 items-center gap-3.5">
      <div
        className={cn(
          "flex size-10 shrink-0 items-center justify-center rounded-xl bg-secondary/75",
          accent ? "text-primary-text" : "text-muted-foreground",
        )}
      >
        {icon}
      </div>
      <div>
        <div className="text-sm font-semibold text-foreground tabular-nums">{title}</div>
        <div className={cn("text-[0.8125rem] text-muted-foreground", mono ? "tabular-mono" : "tabular-nums")}>
          {subtitle}
        </div>
      </div>
    </div>
  );
}

function TopologyLink() {
  return (
    <>
      <div className="flex items-center pl-5 sm:hidden" aria-hidden="true">
        <div className="h-3.5 w-px bg-border" />
      </div>
      <div className="hidden flex-1 items-center gap-2 px-3 sm:flex" aria-hidden="true">
        <div className="h-px flex-1 bg-border" />
        <span className="size-1.5 rounded-full bg-border" />
        <div className="h-px flex-1 bg-border" />
        <ChevronRight className="size-3.5 text-muted-foreground/60" strokeWidth={1.75} />
      </div>
    </>
  );
}
