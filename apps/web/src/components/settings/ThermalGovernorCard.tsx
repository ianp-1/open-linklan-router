import { useQuery } from "@tanstack/react-query";
import { Thermometer } from "lucide-react";
import { routerApi } from "@/api/client";
import type { CooldownStage, PowerChargingStatus, PowerProfile } from "@/api/types";
import { KeyValueGrid, SectionCard, StatusBadge, type StatusTone } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";

const PROFILE_OPTIONS: ReadonlyArray<{ id: PowerProfile; label: string }> = [
  { id: "auto", label: "Auto" },
  { id: "performance", label: "Performance" },
  { id: "balanced", label: "Balanced" },
  { id: "eco", label: "Eco" },
];

const STAGE_META: Record<CooldownStage, { tone: StatusTone; label: string }> = {
  normal: { tone: "good", label: "Normal" },
  stage1: { tone: "warn", label: "Stage 1" },
  stage2: { tone: "warn", label: "Stage 2" },
  stage3: { tone: "bad", label: "Stage 3" },
};

const fmtMhz = (khz: number | null | undefined) =>
  khz == null ? "Uncapped" : `${(khz / 1000).toFixed(0)} MHz`;

export function ThermalGovernorCard({
  charging,
  onToast,
}: {
  charging?: PowerChargingStatus;
  onToast: (msg: string) => void;
}) {
  const govQuery = useQuery({
    queryKey: ["power-thermal-governor"],
    queryFn: routerApi.getThermalGovernor,
    refetchInterval: 10_000,
  });
  const chargingQuery = useQuery({
    queryKey: ["power-charging"],
    queryFn: routerApi.getPowerCharging,
    staleTime: Number.POSITIVE_INFINITY,
  });

  const updateMut = useApiMutation({
    mutationFn: routerApi.updateThermalGovernor,
    cacheKey: ["power-thermal-governor"],
    invalidate: [["status"]],
    onSuccess: (res) => onToast(`Thermal governor profile set to ${res.configured_profile}.`),
    onToast,
    errorFallback: "Failed to update thermal governor profile.",
  });

  const g = govQuery.data;
  const stage = g ? STAGE_META[g.stage] : STAGE_META.normal;
  const liveCharging = chargingQuery.data ?? charging;
  const showChargingPaused = Boolean(
    g?.charging_paused &&
      liveCharging?.charging_state !== "Charging" &&
      liveCharging?.charging_state !== "Discharging",
  );
  const showThermalChargeCap = Boolean(
    !showChargingPaused &&
      g &&
      g.stage !== "normal" &&
      liveCharging?.charging_state === "Charging" &&
      (liveCharging.thermal_cap_active ?? (liveCharging.enable_sc && liveCharging.sc_tuisoc <= 50)),
  );

  return (
    <SectionCard
      icon={Thermometer}
      title="Unified Thermal Governor"
      hint="Coordinates RAM-only CPU frequency caps, Stage-1 charging pause, Stage-2 NR SCG shedding, and Stage-3 LCD dimming under heavy thermal load."
      headerRight={<StatusBadge tone={stage.tone} label={stage.label} />}
      query={govQuery}
      loadingLabel="Loading thermal governor state…"
      errorLabel="Unable to load thermal governor status."
    >
      {g && (
        <>
          <div className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
              <span className="font-medium text-foreground">Power Profile</span>
              <span className="text-muted-foreground">
                Effective:{" "}
                <span className="font-medium capitalize text-foreground">{g.effective_profile}</span>
              </span>
            </div>
            <div className="flex flex-wrap gap-2">
              {PROFILE_OPTIONS.map((opt) => (
                <Button
                  key={opt.id}
                  type="button"
                  size="sm"
                  variant={g.configured_profile === opt.id ? "default" : "outline"}
                  disabled={updateMut.isPending}
                  onClick={() => updateMut.mutate({ profile: opt.id })}
                >
                  {opt.label}
                </Button>
              ))}
            </div>
          </div>

          {g.trigger_reason && (
            <div className="rounded-lg border border-status-warn/30 bg-status-warn-soft px-3.5 py-2.5 text-[0.8125rem] font-medium text-status-warn tabular-nums">
              {g.trigger_reason} (dwell {g.cooldown_dwell_elapsed_s}s / {g.cooldown_dwell_required_s}s)
            </div>
          )}

          {(showChargingPaused || showThermalChargeCap || g.nr_scg_shed || g.lcd_dimmed) && (
            <div className="flex flex-wrap items-center gap-2 border-t border-border pt-3">
              {showChargingPaused && <StatusBadge tone="warn" label="Charging Paused" />}
              {showThermalChargeCap && <StatusBadge tone="warn" label="Charge Cap 50%" />}
              {g.nr_scg_shed && <StatusBadge tone="warn" label="NR SCG Shed" />}
              {g.lcd_dimmed && <StatusBadge tone="warn" label="LCD Dimmed" />}
            </div>
          )}

          <TechnicalDisclosure
            title="CPU Caps & Modem Throttle"
            summary={
              g.ppm_thermal_cur_power_mw != null
                ? `${(g.ppm_thermal_cur_power_mw / 1000).toFixed(2)} W`
                : fmtMhz(g.cpu_caps.big_max_khz)
            }
          >
            <div className="space-y-4">
              <KeyValueGrid
                items={[
                  { label: "LITTLE Cap", value: fmtMhz(g.cpu_caps.little_max_khz), nums: true },
                  { label: "BIG Cap", value: fmtMhz(g.cpu_caps.big_max_khz), nums: true },
                  {
                    label: "LITTLE / BIG Live",
                    value: `${g.little_cluster.cur_khz != null ? Math.round(g.little_cluster.cur_khz / 1000) : "--"} / ${g.big_cluster.cur_khz != null ? `${Math.round(g.big_cluster.cur_khz / 1000)} MHz` : "--"}`,
                    nums: true,
                  },
                  {
                    label: "PPM Power Budget",
                    value:
                      g.ppm_thermal_cur_power_mw != null
                        ? `${(g.ppm_thermal_cur_power_mw / 1000).toFixed(2)} W`
                        : "--",
                    nums: true,
                  },
                ]}
              />
              <KeyValueGrid
                className="grid grid-cols-2 gap-3 border-t border-border pt-3 text-[0.8125rem] sm:grid-cols-4"
                items={[
                  { label: "LTE TX Backoff", value: `${g.clmutt.tx_backoff_lte_db} dB`, nums: true },
                  { label: "NR TX Backoff", value: `${g.clmutt.tx_backoff_nr_db} dB`, nums: true },
                  {
                    label: "CA / PA Throttled",
                    value: g.clmutt.ca_throttled || g.clmutt.pa_throttled ? "Yes" : "No",
                  },
                  {
                    label: "Cooler Level (L/N)",
                    value: `${g.clmutt.cooler_level_lte} / ${g.clmutt.cooler_level_nr}`,
                    nums: true,
                  },
                ]}
              />
            </div>
          </TechnicalDisclosure>
        </>
      )}
    </SectionCard>
  );
}
