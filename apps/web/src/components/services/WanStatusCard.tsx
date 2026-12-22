import { skipToken, useQuery } from "@tanstack/react-query";
import { AlertTriangle, Cable, Globe, Signal, Wifi } from "lucide-react";
import type { BootstrapSnapshot, RouterStatus, WanSource, WanStatus } from "@/api/types";
import { StatusBadge } from "@/components/shared";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  formatBandLabel,
  formatConcurrencyMode,
  formatWanActiveFullLabel,
  formatWanHealth,
  WAN_SOURCE_META,
} from "@/lib/wan";

function WanSourceIcon({ source, className }: { source: WanSource | "none"; className?: string }) {
  switch (source) {
    case "ethernet":
      return <Cable className={className} strokeWidth={1.75} aria-hidden="true" />;
    case "wifi":
      return <Wifi className={className} strokeWidth={1.75} aria-hidden="true" />;
    case "cellular":
      return <Signal className={className} strokeWidth={1.75} aria-hidden="true" />;
    case "none":
      return <Globe className={className} strokeWidth={1.75} aria-hidden="true" />;
  }
}

export function WanStatusCard({ status }: { status: WanStatus }) {
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const networkMode = statusQuery.data?.network_mode ?? bootstrapQuery.data?.status.network_mode ?? null;
  const activeSource = status.active_wan === "none" ? null : status.sources[status.active_wan];
  const activeHealth = activeSource
    ? formatWanHealth(activeSource.health)
    : { label: "Offline", tone: "bad" as const };
  const concurrency = formatConcurrencyMode(status.wifi.concurrency);
  const activeLabel = formatWanActiveFullLabel(status.active_wan, networkMode);
  const activeDetail =
    status.active_wan === "wifi" && status.wifi.connected_ssid
      ? `${status.wifi.connected_ssid} · ${formatBandLabel(status.wifi.band)}`
      : status.active_iface
        ? `Interface ${status.active_iface}`
        : "No upstream interface active";

  return (
    <Card>
      <CardHeader className="gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <span
            className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-primary/12 text-primary-text"
            aria-hidden="true"
          >
            <WanSourceIcon source={status.active_wan} className="size-5" />
          </span>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle>{activeLabel}</CardTitle>
              <StatusBadge tone={activeHealth.tone} label={activeHealth.label} />
              {activeSource?.quality_degraded && <StatusBadge tone="warn" label="Quality Degraded" />}
              {status.failover_active && <StatusBadge tone="warn" label="Failover Active" />}
            </div>
            <p className="mt-1 truncate text-[0.8125rem] text-muted-foreground">{activeDetail}</p>
          </div>
        </div>
        <div className="text-left text-[0.8125rem] sm:text-right">
          <div className="text-muted-foreground">Active IP</div>
          <div className="font-semibold text-foreground tabular-nums">{activeSource?.ip ?? "--"}</div>
        </div>
      </CardHeader>

      <CardContent className="space-y-4">
        {status.wifi.ap_drifted && (
          <div
            role="status"
            className="flex items-start gap-2.5 rounded-lg border border-status-warn/30 bg-status-warn-soft px-4 py-3 text-[0.8125rem] text-status-warn"
          >
            <AlertTriangle className="mt-0.5 size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
            <span>
              Same-band Wi-Fi join moved your local hotspot to channel{" "}
              <span className="font-semibold tabular-nums">{status.wifi.ap_channel ?? "--"}</span>. Joining a
              2.4 GHz network uses dual-band mode and avoids channel drift.
            </span>
          </div>
        )}

        <dl className="grid grid-cols-2 gap-4 border-t border-border pt-4 text-[0.8125rem] sm:grid-cols-4">
          <div>
            <dt className="text-muted-foreground">Probe RTT / Loss</dt>
            <dd className="mt-0.5 font-semibold text-foreground tabular-nums">
              {activeSource?.rolling_rtt_ms != null
                ? `${activeSource.rolling_rtt_ms} ms`
                : activeSource?.probe_rtt_ms != null
                  ? `${activeSource.probe_rtt_ms} ms`
                  : "--"}
              {activeSource?.probe_loss_pct != null
                ? ` · ${activeSource.probe_loss_pct.toFixed(1)}% loss`
                : ""}
            </dd>
          </div>
          <div>
            <dt className="text-muted-foreground">DNS Servers</dt>
            <dd className="mt-0.5 font-semibold text-foreground tabular-nums">
              {activeSource?.dns_count ?? 0}
            </dd>
          </div>
          <div>
            <dt className="text-muted-foreground">HTTP Proxy</dt>
            <dd className="mt-0.5 font-semibold text-foreground">
              {activeSource?.has_http_proxy ? "Detected" : "None"}
            </dd>
          </div>
          <div>
            <dt className="text-muted-foreground">Wi-Fi Concurrency</dt>
            <dd className="mt-0.5 flex flex-wrap items-baseline gap-x-1.5 gap-y-0.5">
              <span
                className={
                  concurrency.tone === "good"
                    ? "font-semibold text-status-good"
                    : concurrency.tone === "warn"
                      ? "font-semibold text-status-warn"
                      : "font-semibold text-foreground"
                }
              >
                {concurrency.label}
              </span>
              <span className="text-muted-foreground">{concurrency.detail}</span>
            </dd>
          </div>
        </dl>

        <div className="divide-y divide-border border-t border-border">
          {status.priority.map((sourceKey, idx) => {
            const src = status.sources[sourceKey];
            const meta = WAN_SOURCE_META[sourceKey];
            const health = formatWanHealth(src.health);
            const isActive = status.active_wan === sourceKey;
            const details = [
              src.iface ?? "No iface",
              src.ip ?? null,
              src.rolling_rtt_ms != null
                ? `${src.rolling_rtt_ms} ms avg`
                : src.probe_rtt_ms !== null
                  ? `${src.probe_rtt_ms} ms`
                  : null,
              src.probe_loss_pct != null ? `${src.probe_loss_pct.toFixed(1)}% loss` : null,
              `${src.dns_count} DNS`,
              src.has_http_proxy ? "Proxy" : null,
              src.consecutive_fails > 0 ? `${src.consecutive_fails} fails` : null,
            ]
              .filter(Boolean)
              .join(" · ");

            return (
              <div key={sourceKey} className="flex flex-wrap items-center justify-between gap-3 py-3">
                <div className="flex min-w-0 items-center gap-3">
                  <span className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-muted text-[0.8125rem] font-semibold text-muted-foreground tabular-nums">
                    {idx + 1}
                  </span>
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2 text-sm font-medium text-foreground">
                      <span>{meta.label}</span>
                      {isActive && (
                        <span className="text-[0.8125rem] font-medium text-primary-text">Active</span>
                      )}
                      {src.quality_degraded && <StatusBadge tone="warn" label="Quality Degraded" />}
                    </div>
                    <div className="break-words text-[0.8125rem] text-muted-foreground tabular-nums">
                      {details}
                    </div>
                  </div>
                </div>
                <StatusBadge tone={health.tone} label={health.label} />
              </div>
            );
          })}
        </div>
      </CardContent>
    </Card>
  );
}
