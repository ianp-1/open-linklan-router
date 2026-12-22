import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense, useMemo, useState } from "react";
import { routerApi } from "@/api/client";
import type {
  ChartMetric,
  TelemetryHistoryBucket,
  TelemetryHistoryWindow,
  TelemetrySample,
} from "@/api/types";
import type { BucketMetric } from "@/components/dashboard/BucketHistoryChart";
import { formatBucketTime, ThroughputSignalChart } from "@/components/dashboard/ThroughputSignalChart";
import { KeyValueGrid, QueryState, SectionCard, SegmentedControl } from "@/components/shared";
import { Skeleton } from "@/components/ui/skeleton";

const LazyBucketHistoryChart = lazy(() =>
  import("@/components/dashboard/BucketHistoryChart").then((m) => ({ default: m.BucketHistoryChart })),
);

export function summarizeTelemetryBuckets(buckets: readonly TelemetryHistoryBucket[]) {
  if (buckets.length === 0) {
    return {
      avgRsrp: null,
      avgSinr: null,
      avgRfScore: null,
      peakCaMhz: null,
      avgRttMs: null,
      avgLossPct: null,
      markers: [] as TelemetryHistoryBucket[],
    };
  }
  const n = buckets.length;
  let sumRsrp = 0;
  let sumSinr = 0;
  let sumScore = 0;
  let peakCaMhz = 0;
  let sumRtt = 0;
  let nRtt = 0;
  let sumLoss = 0;
  let nLoss = 0;
  const markers: TelemetryHistoryBucket[] = [];
  for (const b of buckets) {
    sumRsrp += b.rsrp;
    sumSinr += b.sinr;
    sumScore += b.rf_score;
    if (b.ca_bandwidth_mhz > peakCaMhz) peakCaMhz = b.ca_bandwidth_mhz;
    if (b.rtt_ms !== null && Number.isFinite(b.rtt_ms)) {
      sumRtt += b.rtt_ms;
      nRtt += 1;
    }
    if (b.loss_pct !== null && Number.isFinite(b.loss_pct)) {
      sumLoss += b.loss_pct;
      nLoss += 1;
    }
    if (b.event_marker) markers.push(b);
  }
  return {
    avgRsrp: sumRsrp / n,
    avgSinr: sumSinr / n,
    avgRfScore: sumScore / n,
    peakCaMhz,
    avgRttMs: nRtt > 0 ? sumRtt / nRtt : null,
    avgLossPct: nLoss > 0 ? sumLoss / nLoss : null,
    markers,
  };
}

export function TelemetryHistoryCard({
  samples,
  metric,
  onMetricChange,
  dlMbps,
  ulMbps,
  rsrp,
  sinr,
  airplaneMode,
}: {
  samples: TelemetrySample[];
  metric: ChartMetric;
  onMetricChange: (metric: ChartMetric) => void;
  dlMbps: number;
  ulMbps: number;
  rsrp: number;
  sinr: number;
  airplaneMode: boolean;
}) {
  const [windowName, setWindowName] = useState<TelemetryHistoryWindow>("live");
  const [bucketMetric, setBucketMetric] = useState<BucketMetric>("rf");

  const historyWindowQuery = useQuery({
    queryKey: ["telemetry-history", windowName],
    queryFn: () => routerApi.getTelemetryHistory(windowName),
    enabled: windowName !== "live",
    staleTime: 60_000,
  });

  const buckets = historyWindowQuery.data?.buckets ?? [];
  const summary = useMemo(() => summarizeTelemetryBuckets(buckets), [buckets]);

  const cardTitle =
    windowName === "live"
      ? "Live Throughput & Signal"
      : windowName === "24h"
        ? "24-Hour RF & WAN History"
        : "7-Day RF & WAN History";

  return (
    <SectionCard
      className="h-full"
      contentClassName="flex-1"
      title={cardTitle}
      headerRight={
        <SegmentedControl<TelemetryHistoryWindow>
          ariaLabel="Telemetry time window"
          value={windowName}
          onChange={setWindowName}
          options={[
            { id: "live", label: "Live" },
            { id: "24h", label: "24h" },
            { id: "7d", label: "7d" },
          ]}
        />
      }
    >
      {windowName === "live" ? (
        <ThroughputSignalChart
          samples={samples}
          metric={metric}
          onMetricChange={onMetricChange}
          dlMbps={dlMbps}
          ulMbps={ulMbps}
          rsrp={rsrp}
          sinr={sinr}
          airplaneMode={airplaneMode}
          showTitle={false}
        />
      ) : (
        <QueryState
          isPending={historyWindowQuery.isPending}
          isError={historyWindowQuery.isError}
          hasData={Boolean(historyWindowQuery.data)}
          loadingLabel={`Loading ${windowName} RF and WAN history`}
          errorLabel={`Unable to load ${windowName} telemetry history.`}
          onRetry={() => void historyWindowQuery.refetch()}
        >
          <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-3 text-[0.8125rem] font-medium tabular-nums">
                <span className="inline-flex items-center gap-1.5 text-chart-dl-text">
                  <span className="size-2 rounded-full bg-chart-dl" aria-hidden="true" />
                  {bucketMetric === "rf"
                    ? `Avg RSRP ${summary.avgRsrp != null ? `${summary.avgRsrp.toFixed(0)} dBm` : "--"}`
                    : bucketMetric === "score_ca"
                      ? `Avg RF ${summary.avgRfScore != null ? `${summary.avgRfScore.toFixed(0)}/100` : "--"}`
                      : `Avg RTT ${summary.avgRttMs != null ? `${summary.avgRttMs.toFixed(1)} ms` : "--"}`}
                </span>
                <span className="inline-flex items-center gap-1.5 text-chart-ul-text">
                  <span className="size-2 rounded-full bg-chart-ul" aria-hidden="true" />
                  {bucketMetric === "rf"
                    ? `Avg SINR ${summary.avgSinr != null ? `${summary.avgSinr.toFixed(1)} dB` : "--"}`
                    : bucketMetric === "score_ca"
                      ? `Peak CA ${summary.peakCaMhz != null ? `${summary.peakCaMhz.toFixed(0)} MHz` : "--"}`
                      : `Avg Loss ${summary.avgLossPct != null ? `${summary.avgLossPct.toFixed(1)}%` : "--"}`}
                </span>
              </div>
              <SegmentedControl<BucketMetric>
                ariaLabel="Historical telemetry series"
                value={bucketMetric}
                onChange={setBucketMetric}
                options={[
                  { id: "rf", label: "RSRP / SINR" },
                  { id: "score_ca", label: "RF Score / CA" },
                  { id: "wan", label: "WAN RTT / Loss" },
                ]}
              />
            </div>

            <Suspense fallback={<Skeleton className="h-[200px] w-full rounded-lg" />}>
              <LazyBucketHistoryChart buckets={buckets} windowName={windowName} metric={bucketMetric} />
            </Suspense>

            <KeyValueGrid
              className="grid grid-cols-2 gap-3 border-t border-border pt-3 text-[0.8125rem] tabular-nums sm:grid-cols-4"
              items={[
                {
                  label: "Avg RSRP / SINR",
                  value: `${summary.avgRsrp != null ? `${summary.avgRsrp.toFixed(0)} dBm` : "--"} · ${summary.avgSinr != null ? `${summary.avgSinr.toFixed(1)} dB` : "--"}`,
                },
                {
                  label: "Avg RF Score",
                  value: summary.avgRfScore != null ? `${summary.avgRfScore.toFixed(0)} / 100` : "--",
                },
                {
                  label: "Peak CA Width",
                  value: summary.peakCaMhz != null ? `${summary.peakCaMhz.toFixed(0)} MHz` : "--",
                },
                {
                  label: "WAN RTT / Loss",
                  value: `${summary.avgRttMs != null ? `${summary.avgRttMs.toFixed(1)} ms` : "--"} · ${summary.avgLossPct != null ? `${summary.avgLossPct.toFixed(1)}%` : "--"}`,
                },
              ]}
            />

            {summary.markers.length > 0 && (
              <div className="space-y-2 border-t border-border pt-3">
                <div className="text-[0.8125rem] font-medium text-foreground">
                  Event Markers Timeline ({summary.markers.length})
                </div>
                <ol className="divide-y divide-border border-y border-border text-[0.8125rem] tabular-nums">
                  {summary.markers.map((m) => (
                    <li
                      key={`${m.timestamp}-${m.event_marker}`}
                      className="flex flex-wrap items-center justify-between gap-2 py-2"
                    >
                      <span className="font-medium text-foreground">{m.event_marker}</span>
                      <span className="text-muted-foreground">
                        {formatBucketTime(m.timestamp, windowName)} · RF {m.rf_score}
                        {m.rtt_ms != null ? ` · ${m.rtt_ms.toFixed(0)} ms` : ""}
                      </span>
                    </li>
                  ))}
                </ol>
              </div>
            )}
          </div>
        </QueryState>
      )}
    </SectionCard>
  );
}
