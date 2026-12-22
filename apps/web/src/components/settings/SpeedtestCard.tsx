import { ArrowDown, ArrowUp, Gauge, Play } from "lucide-react";
import { type FormEvent, useState } from "react";
import { routerApi } from "@/api/client";
import type { BufferbloatGrade } from "@/api/types";
import { SelectField, TextField } from "@/components/form-primitives";
import { KeyValueGrid, SectionCard, StatusBadge, type StatusTone } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes } from "@/lib/format";
import { formatTimeShort } from "@/lib/sse";

export function bufferbloatGradeTone(grade: BufferbloatGrade): StatusTone {
  return grade === "A+" || grade === "A" ? "good" : grade === "B" || grade === "C" ? "warn" : "bad";
}

export function SpeedtestCard({ onToast }: { onToast: (msg: string) => void }) {
  const [targetUrl, setTargetUrl] = useState("");
  const [durationS, setDurationS] = useState("6");

  const speedtestMut = useApiMutation({
    mutationFn: routerApi.runSpeedtest,
    onSuccess: (res) =>
      onToast(
        res.ok
          ? `Speedtest complete: ${res.dl_mbps.toFixed(1)} down / ${res.ul_mbps.toFixed(1)} up Mbps (Grade ${res.grade}).`
          : res.error || "Speedtest did not complete.",
      ),
    onToast,
    errorFallback: "Speedtest request failed.",
  });

  const handleRun = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = targetUrl.trim();
    if (trimmed && !(trimmed.startsWith("http://") || trimmed.startsWith("https://"))) {
      return onToast("Custom target URL must start with http:// or https://.");
    }
    speedtestMut.mutate({ target_url: trimmed || null, duration_s: Number.parseInt(durationS, 10) || 6 });
  };

  const res = speedtestMut.data;

  return (
    <SectionCard
      icon={Gauge}
      title="Speedtest & Bufferbloat"
      hintLabel="On-demand speedtest"
      hint="Runs a bounded on-demand HTTP throughput and loaded-latency bufferbloat probe directly from the router. Zero background traffic."
      headerRight={
        res ? (
          <StatusBadge
            tone={res.ok ? bufferbloatGradeTone(res.grade) : "bad"}
            label={res.ok ? `Bufferbloat Grade ${res.grade}` : "Failed"}
          />
        ) : undefined
      }
    >
      <form onSubmit={handleRun} className="flex flex-col gap-3 sm:flex-row sm:items-end">
        <TextField
          id="speedtest-target-url"
          label="Target Endpoint (optional)"
          fieldClassName="min-w-0 flex-1"
          type="url"
          inputMode="url"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          value={targetUrl}
          onChange={(e) => setTargetUrl(e.target.value)}
          placeholder="Default router speedtest endpoint"
          className="tabular-mono"
        />
        <SelectField
          id="speedtest-duration"
          label="Duration"
          fieldClassName="sm:w-32"
          value={durationS}
          onChange={(e) => setDurationS(e.target.value)}
        >
          <option value="6">6 seconds</option>
          <option value="10">10 seconds</option>
          <option value="15">15 seconds</option>
        </SelectField>
        <Button type="submit" disabled={speedtestMut.isPending} className="shrink-0 gap-1.5 px-5">
          <Play className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
          <span>{speedtestMut.isPending ? "Testing..." : "Run Speedtest"}</span>
        </Button>
      </form>

      {res && (
        <>
          <Separator />
          {res.error && (
            <p
              role="alert"
              className="rounded-lg border border-status-bad/30 bg-status-bad-soft px-3 py-2 text-[0.8125rem] font-medium text-status-bad"
            >
              {res.error}
            </p>
          )}
          <div className="flex flex-wrap items-baseline gap-x-8 gap-y-3 tabular-nums">
            {[
              [
                ArrowDown,
                res.dl_mbps,
                "Mbps Down",
                "bg-chart-dl/12 text-chart-dl-text",
                "text-chart-dl-text",
              ],
              [ArrowUp, res.ul_mbps, "Mbps Up", "bg-chart-ul/12 text-chart-ul-text", "text-chart-ul-text"],
            ].map(([Icon, val, unit, bg, txt]) => {
              const Arrow = Icon as typeof ArrowDown;
              return (
                <div key={String(unit)} className="flex items-baseline gap-2">
                  <span
                    className={`inline-flex size-7 items-center justify-center self-center rounded-lg ${bg}`}
                  >
                    <Arrow className="size-4" strokeWidth={2.25} aria-hidden="true" />
                  </span>
                  <span className={`text-[1.75rem] leading-tight font-semibold tracking-[-0.02em] ${txt}`}>
                    {(val as number).toFixed(1)}
                  </span>
                  <span className={`text-sm font-semibold ${txt}`}>{String(unit)}</span>
                </div>
              );
            })}
          </div>
          <KeyValueGrid
            className="grid grid-cols-2 gap-4 border-t border-border pt-4 text-[0.8125rem] tabular-nums sm:grid-cols-4"
            items={[
              { label: "Idle RTT", value: `${res.idle_rtt_ms.toFixed(1)} ms` },
              { label: "Loaded RTT", value: `${res.loaded_rtt_ms.toFixed(1)} ms` },
              { label: "Bufferbloat", value: `+${res.bloat_ms.toFixed(1)} ms (${res.grade})` },
              {
                label: "Transferred / Time",
                value: `${formatBytes(res.bytes_downloaded + res.bytes_uploaded)} · ${(res.duration_ms / 1000).toFixed(1)}s`,
              },
            ]}
          />
          <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem] text-muted-foreground tabular-nums">
            <span className="truncate tabular-mono">Target: {res.target}</span>
            <span>Measured {formatTimeShort(res.timestamp)}</span>
          </div>
        </>
      )}
    </SectionCard>
  );
}
