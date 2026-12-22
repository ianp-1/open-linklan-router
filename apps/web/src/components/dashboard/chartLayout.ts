import type { ChartMetric, TelemetrySample } from "@/api/types";
import { findTelemetryGaps, formatTimeShort } from "@/lib/sse";

export interface ChartPoint {
  x: number;
  y: number;
  index: number;
}

export interface ChartTick {
  value: number;
  y: number;
  label: string;
}

export interface ChartXLabel {
  index: number;
  x: number;
  text: string;
  anchor: "start" | "middle" | "end";
}

export interface ChartMarker {
  index: number;
  x: number;
  label: string;
  labelX: number;
  showLabel: boolean;
}

export interface ChartLayoutResult {
  width: number;
  height: number;
  padLeft: number;
  padRight: number;
  padTop: number;
  padBottom: number;
  plotW: number;
  plotH: number;
  isCompact: boolean;
  primaryRange: { min: number; max: number };
  secondaryRange: { min: number; max: number };
  primaryPts: ChartPoint[];
  secondaryPts: ChartPoint[];
  primaryRuns: ChartPoint[][];
  secondaryRuns: ChartPoint[][];
  gapIndices: number[];
  yTicks: ChartTick[];
  xLabels: ChartXLabel[];
  markers: ChartMarker[];
}

function splitIntoRuns(points: ChartPoint[], gapSet: Set<number>): ChartPoint[][] {
  if (points.length === 0) return [];
  const runs: ChartPoint[][] = [];
  let current: ChartPoint[] = [];

  for (const pt of points) {
    if (gapSet.has(pt.index) && current.length > 0) {
      runs.push(current);
      current = [];
    }
    current.push(pt);
  }
  if (current.length > 0) runs.push(current);
  return runs;
}

/**
 * Fritsch-Carlson monotone cubic spline so interpolated curves pass cleanly
 * through every telemetry sample without overshooting peaks or dipping below 0.
 */
export function buildMonotonePath(points: readonly { x: number; y: number }[]): string {
  if (points.length === 0) return "";
  if (points.length === 1) return `M ${points[0].x.toFixed(1)} ${points[0].y.toFixed(1)}`;
  if (points.length === 2) {
    return `M ${points[0].x.toFixed(1)} ${points[0].y.toFixed(1)} L ${points[1].x.toFixed(1)} ${points[1].y.toFixed(1)}`;
  }

  const n = points.length;
  const dx = new Array<number>(n - 1);
  const dy = new Array<number>(n - 1);
  const slopes = new Array<number>(n - 1);

  for (let i = 0; i < n - 1; i++) {
    dx[i] = Math.max(1e-6, points[i + 1].x - points[i].x);
    dy[i] = points[i + 1].y - points[i].y;
    slopes[i] = dy[i] / dx[i];
  }

  const tangents = new Array<number>(n);
  tangents[0] = slopes[0];
  tangents[n - 1] = slopes[n - 2];

  for (let i = 1; i < n - 1; i++) {
    if (slopes[i - 1] * slopes[i] <= 0) {
      tangents[i] = 0;
    } else {
      const w1 = 2 * dx[i] + dx[i - 1];
      const w2 = dx[i] + 2 * dx[i - 1];
      tangents[i] = (w1 + w2) / (w1 / slopes[i - 1] + w2 / slopes[i]);
    }
  }

  let d = `M ${points[0].x.toFixed(1)} ${points[0].y.toFixed(1)}`;
  for (let i = 0; i < n - 1; i++) {
    const p0 = points[i];
    const p1 = points[i + 1];
    const step = dx[i] / 3;
    const cp1x = p0.x + step;
    const cp1y = p0.y + tangents[i] * step;
    const cp2x = p1.x - step;
    const cp2y = p1.y - tangents[i + 1] * step;
    d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p1.x.toFixed(1)} ${p1.y.toFixed(1)}`;
  }
  return d;
}

export function buildAreaPath(
  linePath: string,
  points: readonly { x: number; y: number }[],
  baselineY: number,
): string {
  if (!linePath || points.length < 2) return "";
  const first = points[0];
  const last = points[points.length - 1];
  return `${linePath} L ${last.x.toFixed(1)} ${baselineY.toFixed(1)} L ${first.x.toFixed(1)} ${baselineY.toFixed(1)} Z`;
}

export function computeChartLayout({
  samples,
  metric,
  width,
  height = 224,
  airplaneMode,
}: {
  samples: readonly TelemetrySample[];
  metric: ChartMetric;
  width: number;
  height?: number;
  airplaneMode: boolean;
}): ChartLayoutResult {
  const safeWidth = Math.max(240, Math.round(width));
  const isCompact = safeWidth < 440;
  const isThroughput = metric === "throughput";

  const padLeft = isCompact ? 46 : 74;
  const padRight = 14;
  const padTop = 24;
  const padBottom = 30;
  const plotW = Math.max(80, safeWidth - padLeft - padRight);
  const plotH = Math.max(80, height - padTop - padBottom);

  const count = Math.max(samples.length, 2);
  const maxDl = samples.reduce((acc, s) => Math.max(acc, s.dl_mbps), 165);
  const throughputCeil = Math.max(165, Math.ceil(maxDl / 50) * 50);
  const primaryRange = isThroughput ? { min: 0, max: throughputCeil } : { min: -120, max: -70 };
  const secondaryRange = isThroughput ? { min: 0, max: throughputCeil } : { min: 0, max: 30 };

  const xAt = (i: number) => padLeft + (i / (count - 1)) * plotW;
  const yAt = (val: number, min: number, max: number) =>
    padTop + plotH - ((Math.min(max, Math.max(min, val)) - min) / (max - min)) * plotH;

  const primaryPts: ChartPoint[] = samples.map((s, index) => ({
    index,
    x: xAt(index),
    y: yAt(isThroughput ? (airplaneMode ? 0 : s.dl_mbps) : s.rsrp, primaryRange.min, primaryRange.max),
  }));
  const secondaryPts: ChartPoint[] = samples.map((s, index) => ({
    index,
    x: xAt(index),
    y: yAt(isThroughput ? (airplaneMode ? 0 : s.ul_mbps) : s.sinr, secondaryRange.min, secondaryRange.max),
  }));

  const gapIndices = findTelemetryGaps(samples);
  const gapSet = new Set(gapIndices);
  const primaryRuns = splitIntoRuns(primaryPts, gapSet);
  const secondaryRuns = splitIntoRuns(secondaryPts, gapSet);

  const yValues = isThroughput
    ? isCompact
      ? [0, Math.round(throughputCeil / 2), throughputCeil]
      : [0, Math.round(throughputCeil / 3), Math.round((throughputCeil * 2) / 3), throughputCeil]
    : isCompact
      ? [-120, -95, -70]
      : [-120, -105, -90, -70];

  const yTicks: ChartTick[] = yValues.map((value, idx) => {
    const isTop = idx === yValues.length - 1;
    const unit = isThroughput ? "Mbps" : "dBm";
    const label = isCompact ? (isTop ? `${value}` : `${value}`) : `${value} ${unit}`;
    return {
      value,
      y: yAt(value, primaryRange.min, primaryRange.max),
      label,
    };
  });

  const targetXCount = isCompact ? 3 : 5;
  const candidateIndices =
    samples.length <= 1
      ? samples.map((_, idx) => idx)
      : Array.from({ length: targetXCount }, (_, step) =>
          Math.round((step / (targetXCount - 1)) * (samples.length - 1)),
        ).filter((val, idx, arr) => arr.indexOf(val) === idx);

  const xLabels: ChartXLabel[] = [];
  const approxLabelWidth = 62;
  let lastRight = -Infinity;

  for (let i = 0; i < candidateIndices.length; i++) {
    const index = candidateIndices[i];
    const sample = samples[index];
    if (!sample) continue;
    const x = xAt(index);
    const anchor: ChartXLabel["anchor"] =
      i === 0 ? "start" : i === candidateIndices.length - 1 ? "end" : "middle";
    const leftEdge =
      anchor === "start" ? x : anchor === "end" ? x - approxLabelWidth : x - approxLabelWidth / 2;
    const rightEdge = leftEdge + approxLabelWidth;

    if (leftEdge >= lastRight + 8 || i === candidateIndices.length - 1) {
      if (i === candidateIndices.length - 1 && leftEdge < lastRight + 8 && xLabels.length > 1) {
        xLabels.pop();
      }
      xLabels.push({
        index,
        x,
        text: formatTimeShort(sample.timestamp),
        anchor,
      });
      lastRight = rightEdge;
    }
  }

  const markers: ChartMarker[] = [];
  let lastMarkerRight = -Infinity;
  for (let idx = 0; idx < samples.length; idx++) {
    const label = samples[idx]?.event_marker;
    if (!label) continue;
    if (markers.length > 0 && idx - markers[markers.length - 1].index < 18) continue;

    const x = xAt(idx);
    const estWidth = Math.min(148, label.length * 7.4 + 12);
    const labelX = Math.max(padLeft + 4, Math.min(safeWidth - padRight - estWidth, x + 6));
    const fitsWithoutOverlap = !isCompact && labelX >= lastMarkerRight + 10;

    markers.push({
      index: idx,
      x,
      label,
      labelX,
      showLabel: fitsWithoutOverlap || (isCompact && markers.length === 0 && labelX >= lastMarkerRight + 10),
    });

    if (fitsWithoutOverlap || (isCompact && markers.length === 1)) {
      lastMarkerRight = labelX + estWidth;
    }
  }

  return {
    width: safeWidth,
    height,
    padLeft,
    padRight,
    padTop,
    padBottom,
    plotW,
    plotH,
    isCompact,
    primaryRange,
    secondaryRange,
    primaryPts,
    secondaryPts,
    primaryRuns,
    secondaryRuns,
    gapIndices,
    yTicks,
    xLabels,
    markers,
  };
}
