import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import type { ChartMetric, TelemetryHistoryWindow, TelemetrySample } from "@/api/types";
import { buildAreaPath, buildMonotonePath, computeChartLayout } from "@/components/dashboard/chartLayout";
import { SegmentedControl } from "@/components/shared";
import { formatTimeShort } from "@/lib/sse";

const CHART_HEIGHT = 224;
const DEFAULT_WIDTH = 560;

export function formatBucketTime(iso: string, windowName: TelemetryHistoryWindow): string {
  if (windowName === "7d") {
    const d = new Date(iso);
    if (!Number.isNaN(d.getTime())) {
      return `${String(d.getMonth() + 1).padStart(2, "0")}/${String(d.getDate()).padStart(2, "0")} ${String(d.getHours()).padStart(2, "0")}h`;
    }
  }
  return formatTimeShort(iso);
}

export function useChartWidth(ref: React.RefObject<HTMLDivElement | null>): number {
  const [width, setWidth] = useState(DEFAULT_WIDTH);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const update = () => {
      const next = Math.round(el.getBoundingClientRect().width);
      if (next >= 200) setWidth(next);
    };
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const next = Math.round(entries[0]?.contentRect.width ?? 0);
      if (next >= 200) setWidth(next);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref]);
  return width;
}

export interface ChartFrameProps {
  containerRef: React.RefObject<HTMLDivElement | null>;
  count: number;
  width: number;
  height: number;
  padLeft: number;
  padRight: number;
  padTop: number;
  plotW: number;
  baselineY: number;
  ariaLabel: string;
  ariaValueText?: string;
  emptyText: string;
  gradPrefix: string;
  yTicks: ReadonlyArray<{ value: number; y: number; label: string }>;
  xLabels: ReadonlyArray<{ key: string; x: number; text: string; anchor: string }>;
  hoveredIdx: number | null;
  onHoverChange: (idx: number | null) => void;
  hoveredPrimary?: { x: number; y: number } | null;
  hoveredSecondary?: { x: number; y: number } | null;
  tooltipLeft?: number;
  svgExtra?: ReactNode;
  overlayExtra?: ReactNode;
  tooltipContent?: ReactNode;
}

export function ChartFrame({
  containerRef,
  count,
  width,
  height,
  padLeft,
  padRight,
  padTop,
  plotW,
  baselineY,
  ariaLabel,
  ariaValueText,
  emptyText,
  gradPrefix,
  yTicks,
  xLabels,
  hoveredIdx,
  onHoverChange,
  hoveredPrimary,
  hoveredSecondary,
  tooltipLeft = 0,
  svgExtra,
  overlayExtra,
  tooltipContent,
}: ChartFrameProps) {
  const activeHover = hoveredIdx !== null && hoveredIdx < count ? hoveredIdx : null;
  return (
    <div
      ref={containerRef}
      role="slider"
      tabIndex={0}
      aria-label={ariaLabel}
      aria-valuemin={0}
      aria-valuemax={Math.max(0, count - 1)}
      aria-valuenow={activeHover ?? Math.max(0, count - 1)}
      aria-valuetext={ariaValueText}
      onPointerMove={(e) => {
        if (count === 0) return;
        const rect = e.currentTarget.getBoundingClientRect();
        const ratio = (e.clientX - rect.left - padLeft) / plotW;
        onHoverChange(Math.round(Math.min(1, Math.max(0, ratio)) * (count - 1)));
      }}
      onPointerLeave={() => onHoverChange(null)}
      onKeyDown={(e) => {
        if (count === 0) return;
        if (e.key === "ArrowRight") {
          e.preventDefault();
          onHoverChange(hoveredIdx === null ? count - 1 : Math.min(count - 1, hoveredIdx + 1));
        } else if (e.key === "ArrowLeft") {
          e.preventDefault();
          onHoverChange(hoveredIdx === null ? count - 1 : Math.max(0, hoveredIdx - 1));
        } else if (e.key === "Home") {
          e.preventDefault();
          onHoverChange(0);
        } else if (e.key === "End") {
          e.preventDefault();
          onHoverChange(count - 1);
        } else if (e.key === "Escape") {
          onHoverChange(null);
        }
      }}
      style={{ height: `${height}px`, touchAction: "pan-y" }}
      className="relative w-full cursor-crosshair select-none rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      {count === 0 ? (
        <div className="flex h-full items-center justify-center text-[0.8125rem] text-muted-foreground">
          {emptyText}
        </div>
      ) : (
        <>
          <svg
            width={width}
            height={height}
            viewBox={`0 0 ${width} ${height}`}
            className="block"
            aria-hidden="true"
          >
            <defs>
              <linearGradient id={`${gradPrefix}-p`} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor="var(--chart-dl)" stopOpacity="0.24" />
                <stop offset="100%" stopColor="var(--chart-dl)" stopOpacity="0" />
              </linearGradient>
              <linearGradient id={`${gradPrefix}-s`} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor="var(--chart-ul)" stopOpacity="0.18" />
                <stop offset="100%" stopColor="var(--chart-ul)" stopOpacity="0" />
              </linearGradient>
            </defs>
            {yTicks.map((t) => (
              <line
                key={t.value}
                x1={padLeft}
                y1={t.y}
                x2={width - padRight}
                y2={t.y}
                className="stroke-border"
                strokeWidth="1"
                strokeDasharray="3 3"
              />
            ))}
            {svgExtra}
            {hoveredPrimary && hoveredSecondary && (
              <g>
                <line
                  x1={hoveredPrimary.x}
                  y1={padTop}
                  x2={hoveredPrimary.x}
                  y2={baselineY}
                  className="stroke-foreground/30"
                  strokeWidth="1"
                />
                <circle
                  cx={hoveredPrimary.x}
                  cy={hoveredPrimary.y}
                  r="4.5"
                  fill="var(--chart-dl)"
                  stroke="var(--card)"
                  strokeWidth="2"
                />
                <circle
                  cx={hoveredSecondary.x}
                  cy={hoveredSecondary.y}
                  r="4"
                  fill="var(--chart-ul)"
                  stroke="var(--card)"
                  strokeWidth="2"
                />
              </g>
            )}
          </svg>
          <div className="pointer-events-none absolute inset-0" aria-hidden="true">
            {yTicks.map((t) => (
              <span
                key={t.value}
                style={{ top: `${t.y}px`, width: `${padLeft - 8}px` }}
                className="absolute left-0 -translate-y-1/2 whitespace-nowrap text-right text-[0.8125rem] leading-none text-muted-foreground tabular-nums"
              >
                {t.label}
              </span>
            ))}
            {overlayExtra}
            {xLabels.map((lbl) => (
              <span
                key={lbl.key}
                style={{
                  left: `${lbl.x}px`,
                  bottom: "4px",
                  transform:
                    lbl.anchor === "start"
                      ? "none"
                      : lbl.anchor === "end"
                        ? "translateX(-100%)"
                        : "translateX(-50%)",
                }}
                className="absolute whitespace-nowrap text-[0.8125rem] leading-none text-muted-foreground tabular-nums"
              >
                {lbl.text}
              </span>
            ))}
            {tooltipContent && hoveredPrimary && (
              <div
                style={{ left: `${tooltipLeft}px`, top: "4px" }}
                className="smooth-shadow-ring-sm absolute z-10 flex flex-col gap-0.5 rounded-lg bg-popover/95 px-2.5 py-1.5 text-[0.8125rem] leading-snug text-popover-foreground tabular-nums"
              >
                {tooltipContent}
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
}

export function ThroughputSignalChart({
  samples,
  metric,
  onMetricChange,
  dlMbps,
  ulMbps,
  rsrp,
  sinr,
  airplaneMode,
  showTitle = true,
}: {
  samples: TelemetrySample[];
  metric: ChartMetric;
  onMetricChange: (metric: ChartMetric) => void;
  dlMbps: number;
  ulMbps: number;
  rsrp: number;
  sinr: number;
  airplaneMode: boolean;
  showTitle?: boolean;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const containerWidth = useChartWidth(containerRef);
  const [hoveredIdx, setHoveredIdx] = useState<number | null>(null);

  const layout = useMemo(
    () => computeChartLayout({ samples, metric, width: containerWidth, height: CHART_HEIGHT, airplaneMode }),
    [samples, metric, containerWidth, airplaneMode],
  );

  const isThroughput = metric === "throughput";
  const baselineY = layout.padTop + layout.plotH;
  const activeHover = hoveredIdx !== null && samples[hoveredIdx] ? hoveredIdx : null;
  const inspected = activeHover !== null ? samples[activeHover] : null;
  const hoveredPrimary = activeHover !== null ? layout.primaryPts[activeHover] : null;
  const hoveredSecondary = activeHover !== null ? layout.secondaryPts[activeHover] : null;

  const dlDisplay = (inspected ? (airplaneMode ? 0 : inspected.dl_mbps) : dlMbps).toFixed(1);
  const ulDisplay = (inspected ? (airplaneMode ? 0 : inspected.ul_mbps) : ulMbps).toFixed(1);
  const rsrpDisplay = (inspected ? inspected.rsrp : rsrp).toFixed(0);
  const sinrDisplay = (inspected ? inspected.sinr : sinr).toFixed(1);

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5">
          {showTitle && (
            <h2 className="text-base font-semibold tracking-[-0.01em] text-foreground">
              Live Throughput &amp; Signal
            </h2>
          )}
          <div
            className="flex flex-wrap items-center gap-3 text-[0.8125rem] font-medium tabular-nums"
            aria-live="off"
          >
            <span className="inline-flex items-center gap-1.5 text-chart-dl-text">
              <span className="size-2 rounded-full bg-chart-dl" aria-hidden="true" />
              {isThroughput ? `↓ ${dlDisplay} Mbps` : `RSRP ${rsrpDisplay} dBm`}
            </span>
            <span className="inline-flex items-center gap-1.5 text-chart-ul-text">
              <span className="size-2 rounded-full bg-chart-ul" aria-hidden="true" />
              {isThroughput ? `↑ ${ulDisplay} Mbps` : `SINR ${sinrDisplay} dB`}
            </span>
          </div>
        </div>
        <SegmentedControl<ChartMetric>
          ariaLabel="Chart metric"
          value={metric}
          onChange={onMetricChange}
          options={[
            { id: "throughput", label: "Throughput" },
            { id: "rf", label: "RF Signal" },
          ]}
        />
      </div>

      <ChartFrame
        containerRef={containerRef}
        count={samples.length}
        width={layout.width}
        height={layout.height}
        padLeft={layout.padLeft}
        padRight={layout.padRight}
        padTop={layout.padTop}
        plotW={layout.plotW}
        baselineY={baselineY}
        ariaLabel={isThroughput ? "Throughput sample scrubber" : "RF signal sample scrubber"}
        ariaValueText={
          isThroughput
            ? `${dlDisplay} Mbps down, ${ulDisplay} Mbps up`
            : `RSRP ${rsrpDisplay} dBm, SINR ${sinrDisplay} dB`
        }
        emptyText="Waiting for telemetry samples..."
        gradPrefix="dl-area"
        yTicks={layout.yTicks}
        xLabels={layout.xLabels.map((l) => ({
          key: `${l.index}-${l.text}`,
          x: l.x,
          text: l.text,
          anchor: l.anchor,
        }))}
        hoveredIdx={hoveredIdx}
        onHoverChange={setHoveredIdx}
        hoveredPrimary={hoveredPrimary}
        hoveredSecondary={hoveredSecondary}
        tooltipLeft={
          hoveredPrimary ? Math.max(layout.padLeft, Math.min(layout.width - 172, hoveredPrimary.x - 80)) : 0
        }
        svgExtra={
          <>
            {layout.gapIndices.map((idx) => {
              const pt = layout.primaryPts[idx];
              return pt ? (
                <line
                  key={`gap-${idx}`}
                  x1={pt.x}
                  y1={layout.padTop}
                  x2={pt.x}
                  y2={baselineY}
                  className="stroke-status-warn/65"
                  strokeWidth="2"
                  strokeDasharray="2 3"
                />
              ) : null;
            })}
            {layout.markers.map((m) => (
              <line
                key={`marker-${m.index}`}
                x1={m.x}
                y1={layout.padTop}
                x2={m.x}
                y2={baselineY}
                className="stroke-muted-foreground/45"
                strokeWidth="1"
                strokeDasharray="4 4"
              />
            ))}
            {layout.primaryRuns.map((run, idx) => {
              const d = buildMonotonePath(run);
              return (
                <g key={`dl-run-${idx}`}>
                  {run.length > 1 && <path d={buildAreaPath(d, run, baselineY)} fill="url(#dl-area-p)" />}
                  <path d={d} fill="none" stroke="var(--chart-dl)" strokeWidth="2.5" strokeLinecap="round" />
                </g>
              );
            })}
            {layout.secondaryRuns.map((run, idx) => {
              const d = buildMonotonePath(run);
              return (
                <g key={`ul-run-${idx}`}>
                  {run.length > 1 && <path d={buildAreaPath(d, run, baselineY)} fill="url(#dl-area-s)" />}
                  <path d={d} fill="none" stroke="var(--chart-ul)" strokeWidth="2.25" strokeLinecap="round" />
                </g>
              );
            })}
          </>
        }
        overlayExtra={layout.markers
          .filter((m) => m.showLabel)
          .map((m) => (
            <span
              key={`marker-label-${m.index}`}
              style={{ left: `${m.labelX}px`, top: `${Math.max(2, layout.padTop - 16)}px` }}
              className="absolute truncate rounded bg-card/90 px-1 text-[0.8125rem] font-medium leading-tight text-muted-foreground"
            >
              {m.label}
            </span>
          ))}
        tooltipContent={
          inspected && (
            <>
              <div className="font-medium text-muted-foreground">{formatTimeShort(inspected.timestamp)}</div>
              <div className="flex items-center gap-2.5 font-medium">
                <span className="text-chart-dl-text">
                  {isThroughput ? `↓ ${dlDisplay}` : `${rsrpDisplay} dBm`}
                </span>
                <span className="text-chart-ul-text">
                  {isThroughput ? `↑ ${ulDisplay}` : `${sinrDisplay} dB`}
                </span>
              </div>
              {inspected.event_marker && (
                <div className="text-muted-foreground">{inspected.event_marker}</div>
              )}
            </>
          )
        }
      />

      <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem] text-muted-foreground tabular-nums">
        <span>
          {samples.length} live samples
          {layout.isCompact ? ` · ${isThroughput ? "Mbps" : "dBm"}` : ""}
          {layout.gapIndices.length > 0 ? ` · ${layout.gapIndices.length} stream gap` : ""}
        </span>
        {inspected?.event_marker ? (
          <span>Marker: {inspected.event_marker}</span>
        ) : layout.markers.length > 0 && layout.isCompact ? (
          <span>{layout.markers[layout.markers.length - 1]?.label}</span>
        ) : null}
      </div>
    </div>
  );
}
