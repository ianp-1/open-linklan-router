import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { Lock, Play, RotateCcw, SlidersHorizontal } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type {
  BootstrapSnapshot,
  ConfirmPrompt,
  ControlAction,
  ControlBindings,
  ControlsPreset,
  ControlsState,
  ControlTrigger,
  PowerThermalsStatus,
  RouterStatus,
  SseControlsEventData,
} from "@/api/types";
import { SwitchRow } from "@/components/form-primitives";
import { ControlsTimingDisclosure } from "@/components/settings/ControlsTimingDisclosure";
import {
  ACTION_META_BY_ID,
  ACTIONS_BY_CATEGORY,
  type ControlHotspotId,
  getPresetDefaults,
  HOTSPOT_BY_ID,
  inferControlsPreset,
  isControlsDirty,
  SELECTABLE_PRESETS,
  STOCK_BINDINGS,
  type TimingDraft,
  timingToDraft,
  triggerToHotspot,
  validateTimingDraft,
} from "@/components/settings/controlsCatalog";
import {
  La7RouterDiagram,
  type LcdPreviewPage,
  type LcdPreviewTelemetry,
} from "@/components/settings/La7RouterDiagram";
import { QueryState, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { InfoHint } from "@/components/ui/info-hint";
import { Select } from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatTimeShort } from "@/lib/sse";
import { cn } from "@/lib/utils";

const DEFAULT_TIMING_DRAFT: TimingDraft = {
  holdMs: "1200",
  doubleTapMs: "320",
  chordWindowMs: "240",
  poweroffHoldMs: "4000",
};

function applyLcdActionPreview(
  action: ControlAction,
  prevPage: LcdPreviewPage,
  prevSleeping: boolean,
): { page: LcdPreviewPage; sleeping: boolean } {
  switch (action) {
    case "nav_next":
      return { page: ((prevPage + 1) % 4) as LcdPreviewPage, sleeping: false };
    case "nav_prev":
      return { page: ((prevPage + 3) % 4) as LcdPreviewPage, sleeping: false };
    case "nav_home":
      return { page: 0, sleeping: false };
    case "cycle_wifi_qr":
      return { page: 1, sleeping: false };
    case "toggle_signal_finder":
      return { page: prevPage === 2 ? 0 : 2, sleeping: false };
    case "cycle_charge_preset":
    case "toggle_top_up":
      return { page: 3, sleeping: false };
    case "screen_sleep":
    case "toggle_lcd_stealth":
      return { page: prevPage, sleeping: !prevSleeping };
    default:
      return { page: prevPage, sleeping: false };
  }
}

export function ControlsRemapTab({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const controlsQuery = useQuery<ControlsState>({
    queryKey: ["controls"],
    queryFn: routerApi.getControls,
  });
  const lastEventQuery = useQuery<SseControlsEventData | null>({
    queryKey: ["controls-last-event"],
    queryFn: () => queryClient.getQueryData<SseControlsEventData>(["controls-last-event"]) ?? null,
    staleTime: Number.POSITIVE_INFINITY,
    enabled: false,
  });

  const [selectedHotspot, setSelectedHotspot] = useState<ControlHotspotId>("power");
  const [interceptPower, setInterceptPower] = useState(
    () => controlsQuery.data?.intercept_power_button ?? true,
  );
  const [bindings, setBindings] = useState<ControlBindings>(() =>
    controlsQuery.data ? { ...controlsQuery.data.bindings } : STOCK_BINDINGS,
  );
  const [timingDraft, setTimingDraft] = useState<TimingDraft>(() =>
    controlsQuery.data ? timingToDraft(controlsQuery.data.timing) : DEFAULT_TIMING_DRAFT,
  );
  const [lastSelectedPreset, setLastSelectedPreset] = useState<Exclude<ControlsPreset, "custom">>(() =>
    controlsQuery.data && controlsQuery.data.preset !== "custom"
      ? controlsQuery.data.preset
      : "two_button_nav",
  );
  const [pulsingHotspot, setPulsingHotspot] = useState<ControlHotspotId | null>(null);
  const [lcdPreview, setLcdPreview] = useState<{ page: LcdPreviewPage; sleeping: boolean }>({
    page: 0,
    sleeping: false,
  });
  const [lcdFeedback, setLcdFeedback] = useState<string | null>(null);
  const pulseTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    const data = controlsQuery.data;
    if (!data) return;
    setInterceptPower(data.intercept_power_button);
    setBindings({ ...data.bindings });
    setTimingDraft(timingToDraft(data.timing));
    if (data.preset !== "custom") {
      setLastSelectedPreset(data.preset);
    }
  }, [controlsQuery.data]);

  const triggerPulse = useCallback((hotspot: ControlHotspotId, feedback: string | null) => {
    setPulsingHotspot(hotspot);
    setLcdFeedback(feedback);
    if (pulseTimerRef.current) clearTimeout(pulseTimerRef.current);
    pulseTimerRef.current = setTimeout(() => {
      setPulsingHotspot(null);
      setLcdFeedback(null);
    }, 2400);
  }, []);

  useEffect(() => {
    return () => {
      if (pulseTimerRef.current) clearTimeout(pulseTimerRef.current);
    };
  }, []);

  useEffect(() => {
    const ev = lastEventQuery.data;
    if (!ev?.trigger) return;
    triggerPulse(triggerToHotspot(ev.trigger), ev.feedback ?? ev.command ?? null);
    if (ev.action) {
      const nextAction = ev.action;
      setLcdPreview((prev) => applyLcdActionPreview(nextAction, prev.page, prev.sleeping));
    }
  }, [lastEventQuery.data, triggerPulse]);

  const saveMut = useApiMutation({
    mutationFn: routerApi.updateControls,
    cacheKey: ["controls"],
    onSuccess: (updated) => {
      const label =
        updated.preset === "custom"
          ? "Custom bindings"
          : (SELECTABLE_PRESETS.find((p) => p.id === updated.preset)?.title ?? updated.preset);
      onToast(`Hardware controls saved (${label}).`);
    },
    onToast,
    errorFallback: "Failed to save hardware controls.",
  });

  const simulateMut = useApiMutation({
    mutationFn: routerApi.simulateControl,
    onSuccess: (res) => {
      const hotspot = triggerToHotspot(res.trigger);
      triggerPulse(hotspot, res.feedback);
      setLcdPreview((prev) => applyLcdActionPreview(res.action, prev.page, prev.sleeping));
      void queryClient.invalidateQueries({ queryKey: ["controls"] });
      onToast(res.feedback);
    },
    onToast,
    errorFallback: "Failed to simulate button gesture.",
  });

  const inferredPreset = useMemo(
    () => inferControlsPreset(bindings, interceptPower),
    [bindings, interceptPower],
  );
  const timingValidation = useMemo(() => validateTimingDraft(timingDraft), [timingDraft]);

  const dirty = useMemo(() => {
    if (!timingValidation.ok) return true;
    return isControlsDirty(controlsQuery.data, {
      interceptPowerButton: interceptPower,
      bindings,
      timing: timingValidation.value,
    });
  }, [bindings, controlsQuery.data, interceptPower, timingValidation]);

  const handleSelectPreset = (presetId: Exclude<ControlsPreset, "custom">) => {
    const defaults = getPresetDefaults(presetId);
    setLastSelectedPreset(presetId);
    setInterceptPower(defaults.intercept_power_button);
    setBindings(defaults.bindings);
  };

  const handleResetPreset = () => {
    const targetPreset = inferredPreset === "custom" ? lastSelectedPreset : inferredPreset;
    const defaults = getPresetDefaults(targetPreset);
    setInterceptPower(defaults.intercept_power_button);
    setBindings(defaults.bindings);
    setTimingDraft(DEFAULT_TIMING_DRAFT);
  };

  const handleBindingChange = (trigger: ControlTrigger, action: ControlAction) => {
    setBindings((prev) => ({ ...prev, [trigger]: action }));
  };

  const handleSave = () => {
    if (!timingValidation.ok) {
      onToast(timingValidation.error);
      return;
    }
    saveMut.mutate({
      preset: inferredPreset,
      intercept_power_button: interceptPower,
      bindings,
      timing: timingValidation.value,
    });
  };

  const handleTestTrigger = (trigger: ControlTrigger) => {
    const action = bindings[trigger];
    const meta = ACTION_META_BY_ID[action];
    if (meta.destructive) {
      onRequestConfirm({
        title: `Test "${meta.label}" as Safe Dry-Run?`,
        description:
          "This binding triggers a disruptive hardware action. Running a safe dry-run verifies gesture routing without resetting the modem or rebooting the router.",
        confirmLabel: "Run Safe Dry-Run",
        destructive: true,
        onConfirm: () => {
          simulateMut.mutate({ trigger, dry_run: true });
        },
      });
      return;
    }
    simulateMut.mutate({ trigger, dry_run: false });
  };

  const data = controlsQuery.data;
  const runtime = data?.runtime;
  const activeHotspotMeta = HOTSPOT_BY_ID[selectedHotspot];
  const hotspotInactiveInStock = activeHotspotMeta.requiresPowerIntercept && !interceptPower;

  const engineBadge = !runtime
    ? { tone: "neutral" as const, label: "Loading…" }
    : !runtime.evdev_available
      ? { tone: "neutral" as const, label: "Simulator Mode" }
      : runtime.grab_active
        ? { tone: "good" as const, label: "Hardware Grab Active" }
        : { tone: "neutral" as const, label: "Stock Passthrough" };

  const poweroffSeconds = timingValidation.ok
    ? (timingValidation.value.poweroff_hold_ms / 1000).toFixed(1)
    : controlsQuery.data
      ? (controlsQuery.data.timing.poweroff_hold_ms / 1000).toFixed(1)
      : "--";

  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const thermalsQuery = useQuery<PowerThermalsStatus>({ queryKey: ["power-thermals"], queryFn: skipToken });
  const liveStatus = statusQuery.data ?? bootstrapQuery.data?.status;
  const liveThermals = thermalsQuery.data ?? bootstrapQuery.data?.thermals;
  const lcdPreviewTelemetry: LcdPreviewTelemetry | undefined =
    liveStatus || liveThermals
      ? {
          clockText: liveStatus ? formatTimeShort(liveStatus.timestamp) : undefined,
          networkBadge: liveStatus?.network_mode || undefined,
          throughputText: liveStatus ? `${Math.round(liveStatus.dl_mbps)} Mbps` : undefined,
          bandRsrpText: liveStatus
            ? `${liveStatus.primary_band} · ${Math.round(liveStatus.rsrp)} dBm`
            : undefined,
          rsrpText: liveStatus ? `${Math.round(liveStatus.rsrp)} dBm` : undefined,
          sinrText: liveStatus ? `SINR ${liveStatus.sinr.toFixed(1)} dB` : undefined,
          signalFillWidth: liveStatus ? Math.round(((liveStatus.rsrp + 125) / 55) * 68) : 0,
          chargeCapText: liveStatus ? `${liveStatus.sc_tuisoc}% Cap` : undefined,
          thermalTempText: liveThermals ? `${liveThermals.highest_temp_c.toFixed(1)}°C` : undefined,
        }
      : undefined;

  return (
    <Card>
      <CardHeader>
        <div className="flex items-center gap-2">
          <SlidersHorizontal className="size-4 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
          <CardTitle>Hardware Controls</CardTitle>
          <InfoHint
            label="Hardware Controls"
            text="Remap the LA7-5G Power and Side hardware buttons into a two-button D-Pad or one-press field shortcuts. Safety power-off stays locked."
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {inferredPreset === "custom" && <StatusBadge tone="accent" label="Custom" />}
          <StatusBadge tone={engineBadge.tone} label={engineBadge.label} />
        </div>
      </CardHeader>

      <CardContent className="space-y-5">
        <QueryState
          isPending={controlsQuery.isPending}
          isError={controlsQuery.isError}
          hasData={Boolean(data)}
          loadingLabel="Loading hardware button map…"
          errorLabel="Unable to load hardware controls."
          onRetry={() => void controlsQuery.refetch()}
        >
          {/* Mode & Preset Selector Bar */}
          <fieldset
            aria-label="Button mapping presets"
            className="flex flex-col gap-2 border-0 p-0 sm:flex-row sm:flex-wrap sm:items-stretch"
          >
            {SELECTABLE_PRESETS.map((preset) => {
              const active = inferredPreset === preset.id;
              return (
                <button
                  key={preset.id}
                  type="button"
                  aria-pressed={active}
                  data-preset-id={preset.id}
                  onClick={() => handleSelectPreset(preset.id)}
                  className={cn(
                    "flex min-h-11 items-center justify-between gap-2.5 rounded-lg border px-3.5 py-2 text-left text-[0.8125rem] font-medium outline-none transition-[color,background-color,border-color,transform] duration-150 focus-visible:ring-2 focus-visible:ring-ring active:scale-[0.98] sm:min-h-10 sm:flex-auto",
                    active
                      ? "border-primary bg-accent text-accent-foreground"
                      : "border-border bg-card text-foreground hover:bg-muted/60",
                  )}
                >
                  <span className="whitespace-nowrap">{preset.title}</span>
                  {preset.recommended && (
                    <span
                      className={cn(
                        "shrink-0 text-[0.8125rem] font-medium",
                        active ? "text-accent-foreground/85" : "text-primary-text",
                      )}
                    >
                      Recommended
                    </span>
                  )}
                </button>
              );
            })}
          </fieldset>

          <Separator />

          {/* Main 2-Column Interactive Studio */}
          <div className="grid grid-cols-1 gap-6 xl:grid-cols-[minmax(300px,1fr)_minmax(0,1.08fr)] xl:items-start">
            {/* Left Column: Interactive LA7-5G Diagram + Interception Toggle */}
            <div className="space-y-4">
              <La7RouterDiagram
                selectedHotspot={selectedHotspot}
                onSelectHotspot={setSelectedHotspot}
                bindings={bindings}
                interceptPowerButton={interceptPower}
                pulsingHotspot={pulsingHotspot}
                lcdPage={lcdPreview.page}
                lcdSleeping={lcdPreview.sleeping}
                lcdFeedback={lcdFeedback}
                preview={lcdPreviewTelemetry}
              />

              <div className="border-t border-border">
                <SwitchRow
                  id="controls-intercept-power"
                  label="Intercept Power Button for Remapping"
                  hint="Required for Two-Button D-Pad and Chord shortcuts. Turn off for stock Android Power sleep/wake."
                  checked={interceptPower}
                  disabled={saveMut.isPending}
                  onCheckedChange={setInterceptPower}
                />
              </div>
            </div>

            {/* Right Column: Selected Hotspot Inspector */}
            <div className="space-y-3 xl:border-l xl:border-border xl:pl-6">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h3 className="text-base font-semibold tracking-[-0.01em] text-foreground">
                  {activeHotspotMeta.title}
                </h3>
                <span className="text-[0.8125rem] font-mono text-muted-foreground">
                  {activeHotspotMeta.hardwareCode}
                </span>
              </div>

              {hotspotInactiveInStock && (
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-status-warn-soft px-3.5 py-2.5 text-[0.8125rem] text-status-warn">
                  <span>
                    Stock Passthrough is active. Enable Power interception to activate these bindings.
                  </span>
                  <Button type="button" variant="outline" size="sm" onClick={() => setInterceptPower(true)}>
                    Enable Interception
                  </Button>
                </div>
              )}

              <div className="divide-y divide-border border-y border-border">
                {activeHotspotMeta.triggers.map((trigger) => {
                  const selectedAction = bindings[trigger.id];
                  const actionMeta = ACTION_META_BY_ID[selectedAction];
                  const selectId = `control-trigger-${trigger.id}`;
                  const canTest =
                    selectedAction !== "none" && !simulateMut.isPending && !hotspotInactiveInStock;

                  return (
                    <div key={trigger.id} className="space-y-2 py-3">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <label htmlFor={selectId} className="text-sm font-medium text-foreground">
                            {trigger.label}
                          </label>
                          <InfoHint
                            label={`${trigger.label} gesture`}
                            text={`${trigger.gestureHint}. ${actionMeta.description}`}
                          />
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={!canTest}
                          data-test-trigger={trigger.id}
                          onClick={() => handleTestTrigger(trigger.id)}
                        >
                          <Play className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                          Test
                        </Button>
                      </div>

                      <Select
                        id={selectId}
                        value={selectedAction}
                        disabled={saveMut.isPending}
                        onChange={(e) => handleBindingChange(trigger.id, e.target.value as ControlAction)}
                      >
                        {ACTIONS_BY_CATEGORY.map((group) => (
                          <optgroup key={group.category} label={group.category}>
                            {group.actions.map((act) => (
                              <option key={act.id} value={act.id}>
                                {act.label}
                              </option>
                            ))}
                          </optgroup>
                        ))}
                      </Select>

                      {actionMeta.destructive && (
                        <p className="text-[0.8125rem] text-muted-foreground">
                          Test runs as a safe dry-run without disrupting router links.
                        </p>
                      )}
                    </div>
                  );
                })}

                {selectedHotspot === "power" && (
                  <div className="flex flex-wrap items-center justify-between gap-2 py-3">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <Lock
                        className="size-3.5 shrink-0 text-muted-foreground"
                        strokeWidth={1.75}
                        aria-hidden="true"
                      />
                      <span className="text-sm font-medium text-foreground tabular-nums">
                        Hardware Power Off ({poweroffSeconds}s Hold)
                      </span>
                      <InfoHint
                        label="Hardware Power Off"
                        text="Non-remappable failsafe. Always forwarded directly to system power-off so a screen or software fault can never trap the device. Input grab automatically releases on crash or uninstall."
                      />
                    </div>
                    <Badge className="shrink-0">Locked Safety</Badge>
                  </div>
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-end gap-2">
            <Button type="button" variant="outline" onClick={handleResetPreset} disabled={saveMut.isPending}>
              <RotateCcw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
              <span>Reset to Preset</span>
            </Button>
            <Button
              type="button"
              onClick={handleSave}
              disabled={saveMut.isPending || !dirty || !timingValidation.ok}
              className="px-5"
            >
              {saveMut.isPending ? "Saving…" : "Save Controls"}
            </Button>
          </div>

          {/* Collapsible Gesture Timing & Hardware Diagnostics */}
          <ControlsTimingDisclosure
            timingDraft={timingDraft}
            onChange={setTimingDraft}
            validation={timingValidation}
            runtime={runtime}
          />
        </QueryState>
      </CardContent>
    </Card>
  );
}
