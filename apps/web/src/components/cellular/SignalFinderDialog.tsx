import { useQuery } from "@tanstack/react-query";
import { Compass, RotateCcw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type { RfDiagnosticsResponse, RouterStatus } from "@/api/types";
import { StatusBadge } from "@/components/status";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { formatCountdownClock, formatSignalDelta, rfScoreLabel, rfScoreTone } from "@/lib/rf";
import { classifyRsrp, signalQualityLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

const SIGNAL_FINDER_DURATION_S = 120;

interface FinderTracking {
  startRsrp: number;
  startSinr: number;
  startRsrq: number;
  startScore: number | null;
  peakRsrp: number;
  peakSinr: number;
  peakRsrq: number;
  peakScore: number | null;
  peakBand: string;
  peakPci: number | null;
}

const rsrpToPercent = (rsrp: number) => Math.max(3, Math.min(97, ((rsrp + 120) / 50) * 100));
const deltaToneClass = (tone: "good" | "bad" | "neutral") =>
  tone === "good" ? "text-status-good" : tone === "bad" ? "text-status-bad" : "text-muted-foreground";
const safeDelta = (live: number | null, start: number | null | undefined, unit: string, digits: number) =>
  live !== null
    ? formatSignalDelta(live, start ?? null, unit, digits)
    : { label: `${(0).toFixed(digits)}${unit}`, tone: "neutral" as const };

export function SignalFinderDialog({
  open,
  onOpenChange,
  status,
  onToast,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  status?: RouterStatus;
  onToast: (msg: string) => void;
}) {
  const [active, setActive] = useState(false);
  const [cadenceHz, setCadenceHz] = useState<1 | 2>(2);
  const [remainingS, setRemainingS] = useState(SIGNAL_FINDER_DURATION_S);
  const [tracking, setTracking] = useState<FinderTracking | null>(null);
  const startedRef = useRef(false);

  const diagQuery = useQuery<RfDiagnosticsResponse>({
    queryKey: ["rf-diagnostics"],
    queryFn: routerApi.getRfDiagnostics,
    enabled: open,
    refetchInterval: open && active ? 1000 : false,
  });

  const stopFinder = useCallback(() => {
    if (!startedRef.current) return;
    startedRef.current = false;
    setActive(false);
    void routerApi.setSignalFinder({ enabled: false }).catch(() => {});
  }, []);

  const startFinder = useCallback(async () => {
    startedRef.current = true;
    setTracking(null);
    setRemainingS(SIGNAL_FINDER_DURATION_S);
    try {
      const res = await routerApi.setSignalFinder({ enabled: true, duration_s: SIGNAL_FINDER_DURATION_S });
      setActive(res.active);
      setCadenceHz(res.cadence_hz);
      setRemainingS(res.expires_s > 0 ? res.expires_s : SIGNAL_FINDER_DURATION_S);
    } catch {
      startedRef.current = false;
      setActive(false);
      onToast("Unable to start Signal Finder mode.");
    }
  }, [onToast]);

  useEffect(() => {
    if (!open) return stopFinder();
    void startFinder();
    return stopFinder;
  }, [open, startFinder, stopFinder]);

  useEffect(() => {
    if (!open || !active) return;
    const timer = window.setInterval(() => {
      setRemainingS((prev) => {
        if (prev <= 1) {
          stopFinder();
          return 0;
        }
        return prev - 1;
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, [open, active, stopFinder]);

  const diag = diagQuery.data;
  const liveRsrp = diag?.nr_leg?.rsrp ?? diag?.lte_anchor?.rsrp ?? status?.rsrp ?? null;
  const liveSinr = diag?.nr_leg?.sinr ?? diag?.lte_anchor?.sinr ?? status?.sinr ?? null;
  const liveRsrq = diag?.nr_leg?.rsrq ?? diag?.lte_anchor?.rsrq ?? status?.rsrq ?? null;
  const liveScore = diag?.rf_score ?? status?.rf_score ?? null;
  const liveBand = diag?.ca_summary || status?.ca_summary || status?.primary_band || "--";
  const livePci = diag?.serving_pci ?? null;

  useEffect(() => {
    if (!open || liveRsrp === null || liveSinr === null || liveRsrq === null) return;
    setTracking((prev) => {
      if (!prev) {
        return {
          startRsrp: liveRsrp,
          startSinr: liveSinr,
          startRsrq: liveRsrq,
          startScore: liveScore,
          peakRsrp: liveRsrp,
          peakSinr: liveSinr,
          peakRsrq: liveRsrq,
          peakScore: liveScore,
          peakBand: liveBand,
          peakPci: livePci,
        };
      }
      const betterRsrp = liveRsrp > prev.peakRsrp;
      return {
        ...prev,
        peakRsrp: betterRsrp ? liveRsrp : prev.peakRsrp,
        peakSinr: Math.max(prev.peakSinr, liveSinr),
        peakRsrq: Math.max(prev.peakRsrq, liveRsrq),
        peakScore:
          liveScore !== null
            ? prev.peakScore !== null
              ? Math.max(prev.peakScore, liveScore)
              : liveScore
            : prev.peakScore,
        peakBand: betterRsrp ? liveBand : prev.peakBand,
        peakPci: betterRsrp ? livePci : prev.peakPci,
      };
    });
  }, [open, liveRsrp, liveSinr, liveRsrq, liveScore, liveBand, livePci]);

  const rsrpDelta = safeDelta(liveRsrp, tracking?.startRsrp, " dB", 1);
  const scoreDelta = safeDelta(liveScore, tracking?.startScore, " pts", 0);
  const liveQuality = liveRsrp !== null ? classifyRsrp(liveRsrp) : "weak";
  const dbMetrics = [
    {
      label: "SINR",
      live: liveSinr,
      peak: tracking?.peakSinr,
      delta: safeDelta(liveSinr, tracking?.startSinr, " dB", 1),
    },
    {
      label: "RSRQ",
      live: liveRsrq,
      peak: tracking?.peakRsrq,
      delta: safeDelta(liveRsrq, tracking?.startRsrq, " dB", 1),
    },
  ];

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <div className="flex items-center gap-2 pr-8">
            <Compass className="size-4 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
            <DialogTitle>Signal Finder</DialogTitle>
          </div>
          <DialogDescription>
            Move the router slowly near windows or elevated shelves to locate peak cellular reception.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem] tabular-nums">
            <div className="flex flex-wrap items-center gap-2">
              <StatusBadge
                tone={active ? "good" : "neutral"}
                label={active ? `${cadenceHz} Hz Live` : "Session Complete"}
              />
              <span className="font-medium text-foreground">
                {liveBand}
                {livePci !== null ? ` · PCI ${livePci}` : ""}
              </span>
            </div>
            <span className="font-semibold text-muted-foreground">{formatCountdownClock(remainingS)}</span>
          </div>

          <div className="space-y-3 border-t border-border pt-3 tabular-nums">
            <div className="flex flex-wrap items-end justify-between gap-3">
              <div>
                <div className="text-[0.8125rem] font-medium text-muted-foreground">
                  Live RSRP · {signalQualityLabel(liveQuality)}
                </div>
                <div className="text-[2.25rem] leading-tight font-semibold tracking-[-0.02em] text-foreground">
                  {liveRsrp !== null ? `${liveRsrp.toFixed(1)} dBm` : "--"}
                </div>
              </div>
              <div className="text-right text-[0.8125rem]">
                <div className="font-semibold text-foreground">
                  Peak: {tracking ? `${tracking.peakRsrp.toFixed(1)} dBm` : "--"}
                </div>
                <div className={cn("font-medium", deltaToneClass(rsrpDelta.tone))}>
                  Delta from start: {rsrpDelta.label}
                </div>
              </div>
            </div>

            <div className="space-y-1">
              <div className="relative flex h-5 items-center overflow-x-clip">
                <div className="signal-spectrum-bar h-2 w-full" />
                {tracking && (
                  <span
                    style={{ left: `${rsrpToPercent(tracking.peakRsrp)}%` }}
                    title={`Peak ${tracking.peakRsrp.toFixed(1)} dBm`}
                    className="absolute top-0.5 h-4 w-1 -translate-x-1/2 rounded-full bg-primary"
                    aria-hidden="true"
                  />
                )}
                {liveRsrp !== null && (
                  <span
                    style={{ transform: `translateX(${rsrpToPercent(liveRsrp)}%)` }}
                    className="pointer-events-none absolute inset-0 flex items-center transition-transform duration-150 ease-out"
                    aria-hidden="true"
                  >
                    <span className="size-4 -translate-x-1/2 rounded-full border-2 border-foreground bg-card ring-2 ring-card" />
                  </span>
                )}
              </div>
              <div className="flex items-center justify-between text-[0.8125rem] text-muted-foreground">
                <span>-120 dBm</span>
                <span>Peak marker in cobalt</span>
                <span>-70 dBm</span>
              </div>
            </div>
          </div>

          <dl className="grid grid-cols-3 gap-4 border-y border-border py-3 text-[0.8125rem] tabular-nums">
            {dbMetrics.map((m) => (
              <div key={m.label}>
                <dt className="text-muted-foreground">{m.label}</dt>
                <dd className="mt-0.5 space-y-0.5">
                  <div className="text-base font-semibold text-foreground">
                    {m.live !== null ? `${m.live.toFixed(1)} dB` : "--"}
                  </div>
                  <div className="text-muted-foreground">
                    Peak {m.peak != null ? m.peak.toFixed(1) : "--"}
                  </div>
                  <div className={cn("font-medium", deltaToneClass(m.delta.tone))}>{m.delta.label}</div>
                </dd>
              </div>
            ))}

            <div>
              <dt className="text-muted-foreground">RF Score</dt>
              <dd className="mt-0.5 space-y-0.5">
                <div className="flex items-center gap-1.5">
                  {liveScore !== null ? (
                    <StatusBadge
                      tone={rfScoreTone(liveScore)}
                      label={`${liveScore} · ${rfScoreLabel(liveScore)}`}
                      dot={false}
                    />
                  ) : (
                    <span className="text-base font-semibold text-foreground">--</span>
                  )}
                </div>
                <div className="text-muted-foreground">
                  Peak {tracking?.peakScore != null ? `${tracking.peakScore}` : "--"}
                </div>
                <div className={cn("font-medium", deltaToneClass(scoreDelta.tone))}>{scoreDelta.label}</div>
              </dd>
            </div>
          </dl>

          {diag?.lte_anchor && diag.nr_leg && (
            <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem] text-muted-foreground tabular-nums">
              <span>
                LTE Anchor {diag.lte_anchor.band}: {diag.lte_anchor.rsrp.toFixed(1)} dBm
              </span>
              <span>
                5G NR {diag.nr_leg.band}: {diag.nr_leg.rsrp.toFixed(1)} dBm
              </span>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div className="flex flex-wrap gap-2">
              <Button type="button" variant="outline" onClick={() => setTracking(null)} disabled={!tracking}>
                <RotateCcw className="size-4" strokeWidth={1.75} aria-hidden="true" />
                <span>Reset Peak</span>
              </Button>
              {!active && (
                <Button type="button" onClick={() => void startFinder()}>
                  <span>Restart {SIGNAL_FINDER_DURATION_S}s</span>
                </Button>
              )}
            </div>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              <span>Done</span>
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
