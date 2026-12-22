import { AlertTriangle } from "lucide-react";
import type { RfDiagnosticsResponse, RouterStatus } from "@/api/types";
import { StatusBadge } from "@/components/status";
import { InfoHint } from "@/components/ui/info-hint";
import {
  formatCaCarriers,
  isThermalThrottled,
  rfScoreLabel,
  rfScoreTone,
  thermalThrottleReasons,
  thermalThrottleSeverity,
} from "@/lib/rf";
import { cn } from "@/lib/utils";

function LegMetricColumn({
  title,
  band,
  rsrp,
  sinr,
  rsrq,
  rssi,
  emptyLabel,
}: {
  title: string;
  band?: string;
  rsrp?: number;
  sinr?: number;
  rsrq?: number;
  rssi?: number;
  emptyLabel?: string;
}) {
  return (
    <div className="space-y-2 py-2 sm:py-0">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[0.8125rem] font-semibold text-foreground">{title}</span>
        <span className="text-[0.8125rem] font-medium text-muted-foreground tabular-nums">
          {band ?? emptyLabel ?? "Inactive"}
        </span>
      </div>
      {rsrp !== undefined ? (
        <dl className="grid grid-cols-2 gap-x-4 gap-y-2 text-[0.8125rem] tabular-nums">
          <div>
            <dt className="text-muted-foreground">RSRP</dt>
            <dd className="font-semibold text-foreground">{rsrp.toFixed(1)} dBm</dd>
          </div>
          <div>
            <dt className="text-muted-foreground">SINR</dt>
            <dd className="font-semibold text-foreground">
              {sinr !== undefined ? `${sinr.toFixed(1)} dB` : "--"}
            </dd>
          </div>
          <div>
            <dt className="text-muted-foreground">RSRQ</dt>
            <dd className="font-semibold text-foreground">
              {rsrq !== undefined ? `${rsrq.toFixed(1)} dB` : "--"}
            </dd>
          </div>
          <div>
            <dt className="text-muted-foreground">RSSI</dt>
            <dd className="font-semibold text-foreground">
              {rssi !== undefined ? `${rssi.toFixed(0)} dBm` : "--"}
            </dd>
          </div>
        </dl>
      ) : (
        <p className="text-[0.8125rem] text-muted-foreground">
          {emptyLabel ?? "No active secondary 5G NR carrier."}
        </p>
      )}
    </div>
  );
}

export function RfDiagnosticsSummary({
  status,
  diagnostics,
  hideThermalBanner = false,
}: {
  status?: RouterStatus;
  diagnostics?: RfDiagnosticsResponse;
  hideThermalBanner?: boolean;
}) {
  const rfScore = diagnostics?.rf_score ?? status?.rf_score ?? null;
  const caBandwidthMhz = diagnostics?.ca_bandwidth_mhz ?? status?.ca_bandwidth_mhz ?? null;
  const throttled = isThermalThrottled(diagnostics?.thermal_throttle);
  const throttleSeverity = thermalThrottleSeverity(diagnostics?.thermal_throttle);
  const throttleReasons = thermalThrottleReasons(diagnostics?.thermal_throttle);
  const endcDeactivated = Boolean(diagnostics?.endc_deactivated ?? status?.endc_deactivated);
  const nrRestricted = Boolean(diagnostics?.nr_restricted);
  const hasDualLeg = Boolean(diagnostics?.lte_anchor || diagnostics?.nr_leg);

  const fallbackStats = [
    {
      label: "SINR",
      hint: "Signal-to-Noise Ratio: higher dB means cleaner throughput (above 13 dB is strong).",
      val: status ? `${status.sinr.toFixed(1)} dB` : "--",
    },
    {
      label: "RSRQ",
      hint: "Signal quality under load: closer to 0 dB indicates less tower congestion.",
      val: status ? `${status.rsrq.toFixed(1)} dB` : "--",
    },
    {
      label: "RSSI",
      hint: "Total received cellular signal power including nearby interference.",
      val: status ? `${status.rssi.toFixed(0)} dBm` : "--",
    },
  ];

  return (
    <div className="space-y-3">
      {!hideThermalBanner && throttled && throttleSeverity && (
        <div
          role="alert"
          className={cn(
            "flex flex-wrap items-start gap-2.5 rounded-lg px-3 py-2.5 text-[0.8125rem]",
            throttleSeverity === "bad"
              ? "bg-status-bad-soft text-status-bad"
              : "bg-status-warn-soft text-status-warn",
          )}
        >
          <AlertTriangle className="mt-0.5 size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
          <div className="min-w-0 flex-1 space-y-0.5">
            <div className="font-semibold">Modem Thermal Throttling Active</div>
            <div className="tabular-nums">{throttleReasons.join(" · ")}</div>
          </div>
        </div>
      )}

      {(rfScore !== null || caBandwidthMhz !== null || diagnostics) && (
        <dl
          className={cn(
            "grid grid-cols-2 gap-x-4 gap-y-3 text-[0.8125rem] tabular-nums sm:grid-cols-4",
            !hideThermalBanner && "border-t border-border pt-3",
          )}
        >
          <div>
            <dt className="flex items-center gap-1 text-muted-foreground">
              <span>RF Score</span>
              <InfoHint
                label="RF Score"
                text="Composite 0 to 100 radio health score combining signal strength, SINR, carrier aggregation bandwidth, latency, and thermal state."
              />
            </dt>
            <dd className="mt-1 flex flex-wrap items-center gap-1.5">
              {rfScore !== null ? (
                <StatusBadge
                  tone={rfScoreTone(rfScore)}
                  label={`${rfScore}/100 · ${rfScoreLabel(rfScore)}`}
                />
              ) : (
                <span className="font-semibold text-foreground">--</span>
              )}
            </dd>
          </div>

          <div>
            <dt className="text-muted-foreground">Carrier Aggregation</dt>
            <dd className="mt-1 font-semibold text-foreground">
              {diagnostics
                ? formatCaCarriers(diagnostics.ca_carriers_mhz, diagnostics.ca_bandwidth_mhz)
                : caBandwidthMhz !== null
                  ? `${caBandwidthMhz.toFixed(0)} MHz`
                  : "--"}
            </dd>
          </div>

          <div>
            <dt className="text-muted-foreground">5G NR Status</dt>
            <dd className="mt-1 flex flex-wrap items-center gap-1.5">
              {endcDeactivated ? (
                <StatusBadge tone="warn" label="EN-DC Deactivated" />
              ) : nrRestricted ? (
                <StatusBadge tone="warn" label="NR Restricted" />
              ) : diagnostics ? (
                <StatusBadge
                  tone={diagnostics.nr_leg ? "good" : "neutral"}
                  label={
                    diagnostics.nr_leg
                      ? diagnostics.lte_anchor
                        ? "NSA Active"
                        : "5G SA Active"
                      : diagnostics.lte_anchor
                        ? "LTE Only"
                        : status?.network_mode || "No NR Leg"
                  }
                />
              ) : (
                <span className="font-semibold text-foreground">{status?.network_mode || "--"}</span>
              )}
              {diagnostics?.ca_switch_enabled === false && (
                <StatusBadge tone="warn" label="CA Off" dot={false} />
              )}
            </dd>
          </div>

          <div>
            <dt className="text-muted-foreground">Latency / Est. Link</dt>
            <dd className="mt-1 font-semibold text-foreground">
              {diagnostics?.rtt_ms != null ? `${diagnostics.rtt_ms} ms` : "--"}
              {diagnostics?.lce_kbps != null ? ` · ${(diagnostics.lce_kbps / 1000).toFixed(1)} Mbps` : ""}
            </dd>
          </div>
        </dl>
      )}

      {hasDualLeg && diagnostics ? (
        <div className="grid grid-cols-1 divide-y divide-border border-y border-border py-2 sm:grid-cols-2 sm:divide-x sm:divide-y-0 sm:py-3 [&>div:first-child]:sm:pr-4 [&>div:last-child]:sm:pl-4">
          <LegMetricColumn
            title="LTE Anchor"
            band={diagnostics.lte_anchor?.band}
            rsrp={diagnostics.lte_anchor?.rsrp}
            sinr={diagnostics.lte_anchor?.sinr}
            rsrq={diagnostics.lte_anchor?.rsrq}
            rssi={diagnostics.lte_anchor?.rssi}
            emptyLabel="Standalone 5G"
          />
          <LegMetricColumn
            title="5G NR SCG"
            band={diagnostics.nr_leg?.band}
            rsrp={diagnostics.nr_leg?.rsrp}
            sinr={diagnostics.nr_leg?.sinr}
            rsrq={diagnostics.nr_leg?.rsrq}
            rssi={diagnostics.nr_leg?.rssi}
            emptyLabel={
              endcDeactivated
                ? "EN-DC Deactivated"
                : nrRestricted
                  ? "NR Restricted by Carrier"
                  : "No 5G NR Leg"
            }
          />
        </div>
      ) : (
        <dl className="grid grid-cols-3 gap-4 border-y border-border py-3 text-[0.8125rem] tabular-nums">
          {fallbackStats.map((s) => (
            <div key={s.label}>
              <dt className="flex items-center gap-1 text-muted-foreground">
                <span>{s.label}</span>
                <InfoHint label={s.label} text={s.hint} />
              </dt>
              <dd className="mt-0.5 font-semibold text-foreground">{s.val}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}
