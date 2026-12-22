import { ArrowDown, ArrowUp, SlidersHorizontal } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import type { WanMode, WanPolicyUpdateRequest, WanSource, WanStatus } from "@/api/types";
import { Field, FormError, RadioPills, SwitchRow, TextField } from "@/components/form-primitives";
import { SectionCard } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import {
  canSetWanMode,
  DEFAULT_WAN_PROBE,
  formatWanHealth,
  isWanPolicyDirty,
  isWanProbeEqual,
  movePriorityItem,
  probeToDraft,
  validateWanProbeDraft,
  WAN_MODE_OPTIONS,
  WAN_SOURCE_META,
  type WanProbeDraft,
} from "@/lib/wan";

const PROBE_BASE_FIELDS: ReadonlyArray<
  readonly [keyof Omit<WanProbeDraft, "targetsText" | "qualityDegradeEnabled">, string, string]
> = [
  ["intervalS", "wan-probe-interval", "Interval (s)"],
  ["timeoutMs", "wan-probe-timeout", "Timeout (ms)"],
  ["failThreshold", "wan-probe-fail", "Fail threshold"],
  ["recoverThreshold", "wan-probe-recover", "Recover threshold"],
];

const PROBE_QUALITY_FIELDS: ReadonlyArray<
  readonly [keyof Omit<WanProbeDraft, "targetsText" | "qualityDegradeEnabled">, string, string]
> = [
  ["maxRttMs", "wan-probe-max-rtt", "Max RTT (ms)"],
  ["maxLossPct", "wan-probe-max-loss", "Max loss (%)"],
];

export function WanPolicyCard({
  status,
  isPending,
  conflictError,
  onClearConflict,
  onSave,
}: {
  status: WanStatus;
  isPending: boolean;
  conflictError: string | null;
  onClearConflict: () => void;
  onSave: (body: WanPolicyUpdateRequest) => void;
}) {
  const [mode, setMode] = useState<WanMode>(status.mode);
  const [priority, setPriority] = useState<WanSource[]>(status.priority);
  const [autoJoin, setAutoJoin] = useState(status.auto_join_saved_wifi);
  const activeProbe = status.probe ?? DEFAULT_WAN_PROBE;
  const [probeDraft, setProbeDraft] = useState<WanProbeDraft>(() => probeToDraft(activeProbe));

  const [p0, p1, p2] = status.priority;
  const probeTargetsCsv = activeProbe.targets.join(", ");
  const probeIntervalS = activeProbe.interval_s;
  const probeTimeoutMs = activeProbe.timeout_ms;
  const probeFailThreshold = activeProbe.fail_threshold;
  const probeRecoverThreshold = activeProbe.recover_threshold;
  const probeMaxRttMs = activeProbe.max_rtt_ms ?? DEFAULT_WAN_PROBE.max_rtt_ms ?? 300;
  const probeMaxLossPct = activeProbe.max_loss_pct ?? DEFAULT_WAN_PROBE.max_loss_pct ?? 15;
  const probeQualityDegrade =
    activeProbe.quality_degrade_enabled ?? DEFAULT_WAN_PROBE.quality_degrade_enabled ?? true;
  useEffect(() => {
    setMode(status.mode);
    setPriority([p0, p1, p2].filter((s): s is WanSource => Boolean(s)));
    setAutoJoin(status.auto_join_saved_wifi);
    setProbeDraft({
      targetsText: probeTargetsCsv,
      intervalS: String(probeIntervalS),
      timeoutMs: String(probeTimeoutMs),
      failThreshold: String(probeFailThreshold),
      recoverThreshold: String(probeRecoverThreshold),
      maxRttMs: String(probeMaxRttMs),
      maxLossPct: String(probeMaxLossPct),
      qualityDegradeEnabled: probeQualityDegrade,
    });
  }, [
    status.mode,
    p0,
    p1,
    p2,
    status.auto_join_saved_wifi,
    probeTargetsCsv,
    probeIntervalS,
    probeTimeoutMs,
    probeFailThreshold,
    probeRecoverThreshold,
    probeMaxRttMs,
    probeMaxLossPct,
    probeQualityDegrade,
  ]);

  const modeOption = WAN_MODE_OPTIONS.find((opt) => opt.value === mode) ?? WAN_MODE_OPTIONS[0];
  const modeGuard = canSetWanMode(mode, status.ethernet.role);
  const probeCheck = validateWanProbeDraft(probeDraft);
  const probeDirty = !probeCheck.ok || !isWanProbeEqual(activeProbe, probeCheck.value);
  const dirty =
    isWanPolicyDirty(status, {
      mode,
      priority,
      autoJoin,
      probe: probeCheck.ok ? probeCheck.value : activeProbe,
    }) || !probeCheck.ok;
  const activeError = conflictError ?? (!modeGuard.allowed ? (modeGuard.reason ?? null) : null);

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!modeGuard.allowed || !probeCheck.ok) return;
    onSave({
      mode,
      priority,
      auto_join_saved_wifi: autoJoin,
      probe: probeDirty ? probeCheck.value : undefined,
    });
  };

  return (
    <SectionCard
      icon={SlidersHorizontal}
      title="Failover Policy"
      className="h-full"
      contentClassName="flex-1"
      footerClassName="justify-end"
      footer={
        <Button
          type="submit"
          form="wan-policy-form"
          disabled={!dirty || isPending || !modeGuard.allowed || !probeCheck.ok}
          className="w-full px-5 sm:w-auto"
        >
          {isPending ? "Saving…" : "Save Policy"}
        </Button>
      }
    >
      <form id="wan-policy-form" onSubmit={handleSubmit} className="space-y-4">
        <div className="space-y-2">
          <div className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-foreground">
            <span>WAN Mode</span>
            <InfoHint label="WAN Mode" text={modeOption.description} />
          </div>
          <RadioPills
            name="wan-routing-mode"
            legend="WAN routing mode"
            value={mode}
            options={WAN_MODE_OPTIONS}
            onChange={(next) => {
              setMode(next);
              if (conflictError) onClearConflict();
            }}
          />
        </div>

        <FormError message={activeError} banner />

        {mode === "auto_failover" && (
          <div className="space-y-2">
            <div className="text-[0.8125rem] font-medium text-foreground">Priority Order</div>
            <ol className="divide-y divide-border border-y border-border" aria-label="WAN failover priority">
              {priority.map((sourceKey, idx) => {
                const meta = WAN_SOURCE_META[sourceKey];
                const health = formatWanHealth(status.sources[sourceKey].health);
                return (
                  <li key={sourceKey} className="flex items-center justify-between gap-2 py-2.5">
                    <div className="flex min-w-0 items-center gap-3">
                      <span className="flex size-6 shrink-0 items-center justify-center rounded-md bg-muted text-[0.8125rem] font-semibold text-muted-foreground tabular-nums">
                        {idx + 1}
                      </span>
                      <div className="min-w-0">
                        <div className="truncate text-sm font-medium text-foreground">{meta.label}</div>
                        <div className="text-[0.8125rem] text-muted-foreground">{health.label}</div>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        disabled={idx === 0 || isPending}
                        aria-label={`Move ${meta.label} up`}
                        onClick={() => setPriority((prev) => movePriorityItem(prev, idx, -1))}
                      >
                        <ArrowUp className="size-4" strokeWidth={1.75} aria-hidden="true" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        disabled={idx === priority.length - 1 || isPending}
                        aria-label={`Move ${meta.label} down`}
                        onClick={() => setPriority((prev) => movePriorityItem(prev, idx, 1))}
                      >
                        <ArrowDown className="size-4" strokeWidth={1.75} aria-hidden="true" />
                      </Button>
                    </div>
                  </li>
                );
              })}
            </ol>
          </div>
        )}

        <SwitchRow
          id="wan-auto-join-wifi"
          label="Auto-join saved Wi-Fi"
          hint="Automatically connects to saved Wi-Fi networks when cellular fails or Wi-Fi ranks higher."
          checked={autoJoin}
          disabled={isPending}
          onCheckedChange={setAutoJoin}
          className="py-1"
        />

        <TechnicalDisclosure title="Health Check Probes">
          <div className="space-y-3">
            <Field
              id="wan-probe-targets"
              label="Targets (IPv4:port)"
              hint="1 to 5 IPv4 endpoints separated by commas or newlines."
            >
              <textarea
                id="wan-probe-targets"
                rows={2}
                disabled={isPending}
                value={probeDraft.targetsText}
                onChange={(e) => setProbeDraft((prev) => ({ ...prev, targetsText: e.target.value }))}
                placeholder="1.1.1.1:443, 9.9.9.9:443"
                className="flex min-h-16 w-full resize-y rounded-md border border-input bg-card px-3 py-2 text-[0.875rem] text-foreground tabular-mono outline-none placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 dark:bg-input/30"
              />
            </Field>

            <div className="grid grid-cols-2 gap-3">
              {PROBE_BASE_FIELDS.map(([key, id, label]) => (
                <TextField
                  key={key}
                  id={id}
                  label={label}
                  inputMode="numeric"
                  disabled={isPending}
                  value={probeDraft[key]}
                  onChange={(e) => setProbeDraft((prev) => ({ ...prev, [key]: e.target.value }))}
                  className="tabular-nums"
                />
              ))}
            </div>

            <SwitchRow
              id="wan-probe-quality-degrade"
              label="Quality-aware failover"
              hint="Fails over when rolling RTT or probe packet loss exceeds thresholds."
              checked={probeDraft.qualityDegradeEnabled}
              disabled={isPending}
              onCheckedChange={(checked) =>
                setProbeDraft((prev) => ({ ...prev, qualityDegradeEnabled: checked }))
              }
              className="border-t border-border"
            />

            {probeDraft.qualityDegradeEnabled && (
              <div className="grid grid-cols-2 gap-3">
                {PROBE_QUALITY_FIELDS.map(([key, id, label]) => (
                  <TextField
                    key={key}
                    id={id}
                    label={label}
                    inputMode="numeric"
                    disabled={isPending}
                    value={probeDraft[key]}
                    onChange={(e) => setProbeDraft((prev) => ({ ...prev, [key]: e.target.value }))}
                    className="tabular-nums"
                  />
                ))}
              </div>
            )}

            <FormError message={!probeCheck.ok ? probeCheck.error : null} />
          </div>
        </TechnicalDisclosure>
      </form>
    </SectionCard>
  );
}
