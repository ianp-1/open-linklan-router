import { useQueryClient } from "@tanstack/react-query";
import { ScanSearch, Trash2 } from "lucide-react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, RfAutoConfig, RfAutoResponse, RfPreset } from "@/api/types";
import { SwitchRow } from "@/components/form-primitives";
import { KeyValueGrid, QueryState, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatRfEventKind, formatSelfHealStage, RF_PRESET_OPTIONS, rfPresetLabel } from "@/lib/rf";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

const RF_TOGGLES: ReadonlyArray<
  readonly [
    keyof Pick<RfAutoConfig, "auto_band_sweep" | "auto_self_heal" | "auto_ca_verify" | "rf_map_enabled">,
    string,
    string,
    string,
  ]
> = [
  [
    "auto_band_sweep",
    "rf-auto-band-sweep",
    "Background Band Tuning",
    "Tests better bands automatically while the connection is idle.",
  ],
  [
    "auto_self_heal",
    "rf-auto-self-heal",
    "Automatic Drop Recovery",
    "Reconnects automatically if cellular data stalls.",
  ],
  [
    "auto_ca_verify",
    "rf-auto-ca-verify",
    "Multi-Band Speed Boost",
    "Keeps carrier aggregation active for faster speeds.",
  ],
  [
    "rf_map_enabled",
    "rf-auto-map-enabled",
    "Remember Best Towers",
    "Remembers which bands performed best at each tower.",
  ],
];

export function SignalOptimizationSection({
  data,
  isPending,
  isError,
  airplaneMode = false,
  onRetry,
  onRequestConfirm,
  onToast,
}: {
  data?: RfAutoResponse;
  isPending: boolean;
  isError: boolean;
  airplaneMode?: boolean;
  onRetry: () => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();

  const configMut = useApiMutation({
    mutationFn: routerApi.updateRfAuto,
    cacheKey: ["rf-auto"],
    invalidate: [["status"]],
    onSuccess: (res) =>
      onToast(
        res.config.enabled
          ? "Signal optimization settings updated."
          : "Automatic signal optimization turned off.",
      ),
    onToast,
    errorFallback: "Failed to update signal optimization settings.",
  });

  const presetMut = useApiMutation({
    mutationFn: (preset: RfPreset) => routerApi.applyRfPreset({ preset }),
    cacheKey: ["rf-auto"],
    invalidate: [["status"], ["rf-diagnostics"], ["modem-bands"]],
    onSuccess: (res) => onToast(`Signal priority switched to ${rfPresetLabel(res.status.active_preset)}.`),
    onToast,
    errorFallback: "Failed to apply signal priority.",
  });

  const sweepMut = useApiMutation({
    mutationFn: routerApi.triggerRfSweep,
    invalidate: [["rf-auto"], ["rf-diagnostics"], ["status"]],
    onSuccess: (res) => {
      queryClient.setQueryData<RfAutoResponse>(["rf-auto"], (prev) =>
        prev ? { ...prev, status: res.status } : prev,
      );
      onToast(res.message);
    },
    onToast,
    errorFallback: "Signal optimization could not be started.",
  });

  const clearMapMut = useApiMutation({
    mutationFn: routerApi.clearRfMap,
    cacheKey: ["rf-auto"],
    onSuccess: () => onToast("Learned towers reset."),
    onToast,
    errorFallback: "Failed to reset learned towers.",
  });

  const patchConfig = (patch: Partial<RfAutoConfig>) =>
    data && configMut.mutate({ ...data.config, ...patch });
  const anyMutPending =
    configMut.isPending || presetMut.isPending || sweepMut.isPending || clearMapMut.isPending;

  return (
    <QueryState
      isPending={isPending}
      isError={isError}
      hasData={Boolean(data)}
      loadingLabel="Loading signal optimization settings…"
      errorLabel="Unable to load signal optimization status."
      onRetry={onRetry}
    >
      {data && (
        <div className="space-y-4">
          <SwitchRow
            id="rf-auto-master-switch"
            label="Automatic Signal Optimization"
            hint="Recommended on. Automatically tunes bands, recovers stalls, and reverts unsafe changes."
            checked={data.config.enabled}
            disabled={configMut.isPending}
            onCheckedChange={(checked) => patchConfig({ enabled: checked })}
            className="border-b border-border pt-0 pb-3"
          />

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2 text-[0.8125rem]">
              <span className="font-medium text-foreground">Signal Priority</span>
              <span className="text-muted-foreground">
                Active: {rfPresetLabel(data.status.active_preset)}
              </span>
            </div>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              {RF_PRESET_OPTIONS.map((preset) => {
                const active = data.status.active_preset === preset.id;
                return (
                  <button
                    key={preset.id}
                    type="button"
                    aria-pressed={active}
                    disabled={presetMut.isPending || airplaneMode}
                    onClick={() => presetMut.mutate(preset.id)}
                    className={cn(
                      "flex min-h-11 flex-col items-start justify-center gap-0.5 rounded-lg border px-3 py-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring active:scale-[0.98] disabled:opacity-50",
                      active
                        ? "border-primary bg-accent text-accent-foreground"
                        : "border-border bg-card text-foreground hover:bg-muted/50",
                    )}
                  >
                    <span className="text-[0.8125rem] font-semibold">{preset.label}</span>
                    <span
                      className={cn(
                        "line-clamp-2 text-[0.8125rem]",
                        active ? "text-accent-foreground/85" : "text-muted-foreground",
                      )}
                    >
                      {preset.description}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Button type="button" disabled={anyMutPending || airplaneMode} onClick={() => sweepMut.mutate()}>
              <ScanSearch className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>{sweepMut.isPending ? "Optimizing…" : "Re-optimize Now"}</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={anyMutPending || data.status.rf_map_entries === 0}
              onClick={() =>
                onRequestConfirm({
                  title: "Reset Learned Towers?",
                  description: `Removes ${data.status.rf_map_entries} learned tower ${data.status.rf_map_entries === 1 ? "entry" : "entries"} so future optimizations start fresh.`,
                  confirmLabel: "Reset Learned Towers",
                  destructive: true,
                  onConfirm: async () => {
                    await clearMapMut.mutateAsync();
                  },
                })
              }
            >
              <Trash2 className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>Reset Learned Towers</span>
            </Button>
          </div>

          <div className="divide-y divide-border border-y border-border">
            {RF_TOGGLES.map(([key, id, label, hint]) => (
              <SwitchRow
                key={key}
                id={id}
                label={label}
                hint={hint}
                checked={data.config[key]}
                disabled={!data.config.enabled || configMut.isPending}
                onCheckedChange={(checked) => patchConfig({ [key]: checked })}
              />
            ))}
          </div>

          <KeyValueGrid
            className="grid grid-cols-2 gap-x-4 gap-y-3 border-b border-border pb-3 text-[0.8125rem] tabular-nums sm:grid-cols-4"
            items={[
              {
                label: "Movement",
                value: (
                  <StatusBadge
                    tone={data.status.mobility_state === "mobile" ? "warn" : "good"}
                    label={data.status.mobility_state === "mobile" ? "Moving" : "Stationary"}
                  />
                ),
              },
              {
                label: "Recovery",
                value: `${formatSelfHealStage(data.status.self_heal_stage)}${data.status.cfun_resets_1h > 0 ? ` (${data.status.cfun_resets_1h} in 1h)` : ""}`,
                nums: true,
              },
              {
                label: "Learned Towers",
                value: `${data.status.rf_map_entries} ${data.status.rf_map_entries === 1 ? "tower" : "towers"}${data.status.current_tower_hash_prefix ? ` · ${data.status.current_tower_hash_prefix}` : ""}`,
                nums: true,
              },
              {
                label: "Active Controller",
                value: data.status.arbitrator_owner ? safeEnumLabel(data.status.arbitrator_owner) : "Idle",
              },
            ]}
          />

          {data.status.recent_events.length > 0 && (
            <div className="space-y-2">
              <div className="text-[0.8125rem] font-medium text-muted-foreground">Recent Activity</div>
              <ul className="divide-y divide-border text-[0.8125rem]">
                {data.status.recent_events.slice(0, 5).map((ev, idx) => (
                  <li
                    key={`${ev.timestamp}-${ev.kind}-${idx}`}
                    className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5 py-1.5"
                  >
                    <span className="font-medium text-foreground">
                      {formatRfEventKind(ev.kind)}:{" "}
                      <span className="font-normal text-muted-foreground">{ev.detail}</span>
                    </span>
                    <span className="shrink-0 text-muted-foreground tabular-nums">
                      {formatTimeShort(ev.timestamp)}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </QueryState>
  );
}
