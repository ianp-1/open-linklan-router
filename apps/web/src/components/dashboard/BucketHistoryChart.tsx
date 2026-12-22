import { useMemo, useRef, useState } from "react";
import type { TelemetryHistoryBucket, TelemetryHistoryWindow } from "@/api/types";
import { buildAreaPath, buildMonotonePath } from "@/components/dashboard/chartLayout";
import { ChartFrame, formatBucketTime, useChartWidth } from "@/components/dashboard/ThroughputSignalChart";

export type BucketMetric = "rf" | "score_ca" | "wan";
export { formatBucketTime };

const CHART_HEIGHT = 200;

export function BucketHistoryChart({
  buckets,
  windowName,
  metric,
}: {
  buckets: readonly TelemetryHistoryBucket[];
  windowName: TelemetryHistoryWindow;
  metric: BucketMetric;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const width = useChartWidth(containerRef);
  const [hoveredIdx, setHoveredIdx] = useState<number | null>(null);

  const layout = useMemo(() => {
    const safeW = Math.max(240, width);
    const isCompact = safeW < 440;
    const [padLeft, padRight, padTop, padBottom] = [isCompact ? 46 : 68, 14, 18, 28];
    const plotW = Math.max(80, safeW - padLeft - padRight);
    const plotH = Math.max(80, CHART_HEIGHT - padTop - padBottom);
    const count = Math.max(buckets.length, 2);

    const maxRtt = Math.max(
      100,
      Math.ceil(buckets.reduce((m, b) => Math.max(m, b.rtt_ms ?? 0), 80) / 50) * 50,
    );
    const maxCa = Math.max(
      100,
      Math.ceil(buckets.reduce((m, b) => Math.max(m, b.ca_bandwidth_mhz), 100) / 40) * 40,
    );
    const pRange =
      metric === "rf"
        ? { min: -120, max: -70 }
        : metric === "score_ca"
          ? { min: 0, max: 100 }
          : { min: 0, max: maxRtt };
    const sRange =
      metric === "rf"
        ? { min: -5, max: 30 }
        : metric === "score_ca"
          ? { min: 0, max: maxCa }
          : { min: 0, max: 25 };

    const xAt = (i: number) => padLeft + (i / (count - 1)) * plotW;
    const yAt = (val: number, min: number, max: number) =>
      padTop + plotH - ((Math.min(max, Math.max(min, val)) - min) / (max - min)) * plotH;

    const primaryPts = buckets.map((b, i) => ({
      x: xAt(i),
      y: yAt(
        metric === "rf" ? b.rsrp : metric === "score_ca" ? b.rf_score : (b.rtt_ms ?? 0),
        pRange.min,
        pRange.max,
      ),
    }));
    const secondaryPts = buckets.map((b, i) => ({
      x: xAt(i),
      y: yAt(
        metric === "rf" ? b.sinr : metric === "score_ca" ? b.ca_bandwidth_mhz : (b.loss_pct ?? 0),
        sRange.min,
        sRange.max,
      ),
    }));

    const yVals =
      metric === "rf"
        ? [-120, -95, -70]
        : metric === "score_ca"
          ? [0, 50, 100]
          : [0, Math.round(maxRtt / 2), maxRtt];
    const unit = metric === "rf" ? "dBm" : metric === "score_ca" ? "pts" : "ms";
    const yTicks = yVals.map((v) => ({
      value: v,
      y: yAt(v, pRange.min, pRange.max),
      label: isCompact ? `${v}` : `${v} ${unit}`,
    }));

    const xIndices =
      buckets.length <= 1
        ? buckets.map((_, i) => i)
        : [...new Set([0, Math.floor((buckets.length - 1) / 2), buckets.length - 1])];
    const xLabels = xIndices.map((idx, pos) => ({
      key: `${idx}-${buckets[idx].timestamp}`,
      x: xAt(idx),
      text: formatBucketTime(buckets[idx].timestamp, windowName),
      anchor: pos === 0 ? "start" : pos === xIndices.length - 1 ? "end" : "middle",
    }));

    const markerPts = buckets
      .map((b, idx) => (b.event_marker ? { idx, x: xAt(idx), label: b.event_marker } : null))
      .filter((m): m is { idx: number; x: number; label: string } => m !== null);

    return {
      width: safeW,
      padLeft,
      padRight,
      padTop,
      plotW,
      baselineY: padTop + plotH,
      primaryPts,
      secondaryPts,
      yTicks,
      xLabels,
      markerPts,
    };
  }, [buckets, metric, width, windowName]);

  const activeHover = hoveredIdx !== null && buckets[hoveredIdx] ? hoveredIdx : null;
  const inspected = activeHover !== null ? buckets[activeHover] : null;
  const hoveredP = activeHover !== null ? layout.primaryPts[activeHover] : null;
  const hoveredS = activeHover !== null ? layout.secondaryPts[activeHover] : null;
  const pPath = buildMonotonePath(layout.primaryPts);
  const sPath = buildMonotonePath(layout.secondaryPts);

  return (
    <ChartFrame
      containerRef={containerRef}
      count={buckets.length}
      width={layout.width}
      height={CHART_HEIGHT}
      padLeft={layout.padLeft}
      padRight={layout.padRight}
      padTop={layout.padTop}
      plotW={layout.plotW}
      baselineY={layout.baselineY}
      ariaLabel={`Historical ${windowName} telemetry scrubber`}
      emptyText="No historical buckets recorded yet for this window."
      gradPrefix="hist"
      yTicks={layout.yTicks}
      xLabels={layout.xLabels}
      hoveredIdx={hoveredIdx}
      onHoverChange={setHoveredIdx}
      hoveredPrimary={hoveredP}
      hoveredSecondary={hoveredS}
      tooltipLeft={hoveredP ? Math.max(layout.padLeft, Math.min(layout.width - 188, hoveredP.x - 86)) : 0}
      svgExtra={
        <>
          {layout.markerPts.map((m) => (
            <line
              key={`hist-m-${m.idx}`}
              x1={m.x}
              y1={layout.padTop}
              x2={m.x}
              y2={layout.baselineY}
              className="stroke-status-warn/65"
              strokeWidth="1.5"
              strokeDasharray="4 3"
            />
          ))}
          {layout.primaryPts.length > 1 && (
            <path d={buildAreaPath(pPath, layout.primaryPts, layout.baselineY)} fill="url(#hist-p)" />
          )}
          <path d={pPath} fill="none" stroke="var(--chart-dl)" strokeWidth="2.25" strokeLinecap="round" />
          {layout.secondaryPts.length > 1 && (
            <path d={buildAreaPath(sPath, layout.secondaryPts, layout.baselineY)} fill="url(#hist-s)" />
          )}
          <path d={sPath} fill="none" stroke="var(--chart-ul)" strokeWidth="2" strokeLinecap="round" />
        </>
      }
      tooltipContent={
        inspected && (
          <>
            <div className="font-medium text-muted-foreground">
              {formatBucketTime(inspected.timestamp, windowName)}
            </div>
            <div className="flex items-center gap-2.5 font-medium">
              <span className="text-chart-dl-text">
                {metric === "rf"
                  ? `${inspected.rsrp.toFixed(0)} dBm`
                  : metric === "score_ca"
                    ? `RF ${inspected.rf_score}/100`
                    : inspected.rtt_ms != null
                      ? `${inspected.rtt_ms.toFixed(1)} ms`
                      : "--"}
              </span>
              <span className="text-chart-ul-text">
                {metric === "rf"
                  ? `${inspected.sinr.toFixed(1)} dB`
                  : metric === "score_ca"
                    ? `${inspected.ca_bandwidth_mhz.toFixed(0)} MHz`
                    : inspected.loss_pct != null
                      ? `${inspected.loss_pct.toFixed(1)}% loss`
                      : "--"}
              </span>
            </div>
            {inspected.event_marker && <div className="text-muted-foreground">{inspected.event_marker}</div>}
          </>
        )
      }
    />
  );
}
