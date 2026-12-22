import { Sparkles } from "lucide-react";
import { useState } from "react";
import { routerApi } from "@/api/client";
import type { SoftApBand, WifiAcsResponse } from "@/api/types";
import { StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatTimeShort } from "@/lib/sse";

export function WifiChannelOptimizationSection({
  band,
  onSelectChannel,
  onToast,
}: {
  band: SoftApBand;
  onSelectChannel: (channel: number) => void;
  onToast: (msg: string) => void;
}) {
  const [result, setResult] = useState<WifiAcsResponse | null>(null);

  const acsMut = useApiMutation({
    mutationFn: routerApi.triggerWifiAcs,
    invalidate: [["wifi-softap"]],
    onSuccess: (res, vars) => {
      setResult(res);
      if (res.suppressed) {
        onToast(res.suppression_reason ?? "Channel optimization is paused while Wi-Fi repeater is active.");
      } else if (vars?.apply && res.recommended_channel != null) {
        onSelectChannel(res.recommended_channel);
        onToast(
          res.switched
            ? `Switched Wi-Fi to clearer channel ${res.recommended_channel}.`
            : `Channel ${res.recommended_channel} is already the clearest.`,
        );
      } else if (res.recommended_channel != null) {
        onToast(`Clearest channel found: Ch ${res.recommended_channel}.`);
      }
    },
    onToast,
    errorFallback: "Failed to optimize Wi-Fi channel.",
  });

  const sortedCandidates = [...(result?.candidates ?? [])].sort((a, b) => b.score - a.score);
  const summary = result?.suppressed
    ? "Paused"
    : result?.recommended_channel != null
      ? `Best: Ch ${result.recommended_channel}`
      : "Auto";

  return (
    <TechnicalDisclosure title="Wi-Fi Channel Optimization" defaultOpen={false} summary={summary}>
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-foreground">
            <span>Interference scan</span>
            <InfoHint
              label="Wi-Fi Channel Optimization"
              text="Scans nearby Wi-Fi interference and switches to the clearest channel automatically."
            />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={acsMut.isPending}
              onClick={() => acsMut.mutate({ apply: false, band })}
            >
              <span>{acsMut.isPending ? "Scanning…" : "Scan Only"}</span>
            </Button>
            <Button
              type="button"
              size="sm"
              disabled={acsMut.isPending}
              onClick={() => acsMut.mutate({ apply: true, band })}
            >
              <Sparkles className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
              <span>{acsMut.isPending ? "Optimizing…" : "Find Best Channel"}</span>
            </Button>
          </div>
        </div>

        {result && (
          <div className="space-y-3">
            {result.suppressed && (
              <div className="rounded-lg bg-status-warn-soft px-3.5 py-2.5 text-[0.8125rem] font-medium text-status-warn">
                {result.suppression_reason ??
                  "Automatic channel switching is paused while Wi-Fi repeater is active."}
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem] text-muted-foreground tabular-nums">
              <span>
                Current: {result.current_channel != null ? `Ch ${result.current_channel}` : "--"} · Best:{" "}
                <span className="font-semibold text-foreground">
                  {result.recommended_channel != null ? `Ch ${result.recommended_channel}` : "--"}
                </span>
              </span>
              <span>Scanned {formatTimeShort(result.scanned_at)}</span>
            </div>

            {sortedCandidates.length > 0 && (
              <div className="divide-y divide-border border-y border-border">
                {sortedCandidates.map((cand) => {
                  const isBest = cand.channel === result.recommended_channel;
                  const scorePct = Math.min(100, Math.max(0, cand.score));
                  return (
                    <div
                      key={`${cand.band}-${cand.channel}`}
                      className="flex flex-col gap-2 py-2.5 text-[0.8125rem] sm:flex-row sm:items-center sm:justify-between"
                    >
                      <div className="flex flex-wrap items-center gap-2.5 tabular-nums">
                        <span className="font-semibold text-foreground">Ch {cand.channel}</span>
                        <span className="text-muted-foreground">{cand.freq_mhz} MHz</span>
                        <span className="text-muted-foreground">
                          {cand.bss_count} {cand.bss_count === 1 ? "network" : "networks"}
                        </span>
                        <span className="text-muted-foreground">
                          {cand.max_rssi_dbm != null ? `Peak ${cand.max_rssi_dbm} dBm` : "Clear"}
                        </span>
                        {isBest && <StatusBadge tone="good" label="Recommended" />}
                      </div>
                      <div className="flex items-center gap-3">
                        <div className="flex items-center gap-2 tabular-nums">
                          <div className="h-2 w-20 overflow-hidden rounded-full bg-muted">
                            <div
                              className={
                                scorePct >= 80
                                  ? "h-full bg-status-good"
                                  : scorePct >= 60
                                    ? "h-full bg-status-warn"
                                    : "h-full bg-status-bad"
                              }
                              style={{ width: `${scorePct}%` }}
                            />
                          </div>
                          <span className="w-10 text-right font-semibold text-foreground">{cand.score}</span>
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          onClick={() => onSelectChannel(cand.channel)}
                        >
                          Select
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    </TechnicalDisclosure>
  );
}
