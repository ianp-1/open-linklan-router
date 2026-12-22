import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, BatteryCharging, Zap } from "lucide-react";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { DeskChargePreset, PowerChargingStatus } from "@/api/types";
import { SwitchRow, TextField } from "@/components/form-primitives";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import { Slider } from "@/components/ui/slider";
import { useApiMutation } from "@/hooks/useApiMutation";
import { clampInt, formatDurationShort } from "@/lib/format";
import { inferDeskChargePreset, safeEnumLabel } from "@/lib/sse";

export const DESK_PRESETS: ReadonlyArray<{
  id: DeskChargePreset;
  label: string;
  soc?: number;
  enableSc?: boolean;
}> = [
  { id: "off", label: "Off", soc: 100, enableSc: false },
  { id: "desk_50", label: "Desk 50%", soc: 50, enableSc: true },
  { id: "desk_60", label: "Desk 60%", soc: 60, enableSc: true },
  { id: "daily_80", label: "Daily 80%", soc: 80, enableSc: true },
  { id: "custom", label: "Custom", enableSc: true },
];

export function DeskBatteryCard({
  charging: initialCharging,
  onToast,
}: {
  charging?: PowerChargingStatus;
  onToast: (msg: string) => void;
}) {
  const chargingQuery = useQuery({
    queryKey: ["power-charging"],
    queryFn: routerApi.getPowerCharging,
    staleTime: Number.POSITIVE_INFINITY,
  });

  const [d, setD] = useState(() => ({
    enableSc: initialCharging?.enable_sc ?? false,
    scTuisoc: initialCharging?.sc_tuisoc ?? 80,
    deskPreset: (initialCharging
      ? (initialCharging.desk_preset ??
        inferDeskChargePreset(initialCharging.enable_sc, initialCharging.sc_tuisoc))
      : "custom") as DeskChargePreset,
    ibatLimit: initialCharging ? String(initialCharging.sc_ibat_limit) : "",
    isDirty: false,
  }));

  const syncForm = useCallback((c: PowerChargingStatus) => {
    setD({
      enableSc: c.enable_sc,
      scTuisoc: c.sc_tuisoc,
      deskPreset: c.desk_preset ?? inferDeskChargePreset(c.enable_sc, c.sc_tuisoc),
      ibatLimit: String(c.sc_ibat_limit),
      isDirty: false,
    });
  }, []);

  useEffect(() => {
    const c = chargingQuery.data;
    if (c && !d.isDirty) syncForm(c);
  }, [chargingQuery.data, d.isDirty, syncForm]);

  const saveCharging = useApiMutation({
    mutationFn: routerApi.updatePowerCharging,
    cacheKey: ["power-charging"],
    invalidate: [["status"]],
    onSuccess: (updated) => {
      syncForm(updated);
      onToast(
        updated.thermal_cap_active
          ? "Smart Charging policy saved. Thermal Protection will keep charging capped at 50% until cooled."
          : "Smart Charging configuration saved.",
      );
    },
    onToast,
    errorFallback: "Failed to save Smart Charging settings.",
  });

  const topUpMut = useApiMutation({
    mutationFn: routerApi.setPowerTopUp,
    cacheKey: ["power-charging"],
    invalidate: [["status"]],
    onSuccess: (updated, vars) => {
      syncForm(updated);
      onToast(
        vars.enabled
          ? "Top-Up to 100% started. Desk cap will auto-restore when full."
          : "Top-Up cancelled. Desk Battery Care cap restored.",
      );
    },
    onToast,
    errorFallback: "Failed to update Top-Up 100% mode.",
  });

  const c = chargingQuery.data ?? initialCharging;
  const fullMah = c ? Math.round(c.charge_full_uah / 1000) : 0;
  const topUpActive = Boolean(c?.top_up_active);

  const handleSave = (e: FormEvent) => {
    e.preventDefault();
    if (!c) return;
    const snappedSoc = Math.min(100, Math.max(50, Math.round(d.scTuisoc / 5) * 5));
    saveCharging.mutate({
      enable_sc: d.enableSc,
      sc_tuisoc: snappedSoc,
      sc_ibat_limit: clampInt(d.ibatLimit, 500, 5000, c.sc_ibat_limit),
      desk_preset: d.deskPreset === "custom" ? "custom" : inferDeskChargePreset(d.enableSc, snappedSoc),
    });
  };

  return (
    <SectionCard
      icon={BatteryCharging}
      title={
        <span className="inline-flex flex-wrap items-center gap-2">
          <span>Battery &amp; Smart Charging</span>
          {c?.pd_ready && <StatusBadge tone="good" label="USB-PD" />}
        </span>
      }
      headerRight={
        <StatusBadge
          tone={c?.underpowered_hub ? "warn" : "good"}
          label={c ? `${c.battery_pct}% · ${safeEnumLabel(c.charging_state)}` : "--"}
          className="tabular-nums"
        />
      }
      query={chargingQuery}
      hasData={Boolean(c)}
      errorLabel="Unable to load battery telemetry."
    >
      {c?.underpowered_hub && (
        <div
          role="alert"
          className="flex items-start gap-2.5 rounded-lg border border-status-warn/30 bg-status-warn-soft px-3.5 py-2.5 text-[0.8125rem] text-status-warn"
        >
          <AlertTriangle className="mt-0.5 size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
          <div>
            <div className="font-semibold">Underpowered 500 mA USB Hub Detected</div>
            <div>
              {c.underpowered_hub_reason ??
                "Input current is capped below sustained router load. Use a 15 W+ USB-C PD adapter."}
            </div>
          </div>
        </div>
      )}

      {c?.thermal_cap_active && (
        <div
          role="status"
          className="rounded-lg border border-status-warn/30 bg-status-warn-soft px-3.5 py-2.5 text-[0.8125rem] text-status-warn"
        >
          <span className="font-semibold">Thermal Protection active:</span> charging is temporarily held at
          50% while cooling. Your saved policy applies automatically once temperatures return to normal.
        </div>
      )}

      <dl className="grid grid-cols-2 gap-4 text-[0.8125rem] sm:grid-cols-4">
        <div>
          <dt className="text-muted-foreground">Device Draw</dt>
          <dd className="font-semibold text-foreground tabular-nums">
            {c?.router_watts != null ? `${c.router_watts.toFixed(2)} W` : "--"}
          </dd>
        </div>
        <div>
          <dt className="text-muted-foreground">Charging Speed</dt>
          <dd className="font-medium text-foreground tabular-nums">
            {c
              ? `${c.charging_state === "Charging" && c.charging_watts > 0 ? "+" : ""}${c.charging_watts.toFixed(1)} W · ${c.pdc_max_watts.toFixed(0)} W PD`
              : "--"}
          </dd>
        </div>
        <div>
          <dt className="text-muted-foreground">Pack Temp / Cycles</dt>
          <dd className="font-medium text-foreground tabular-nums">
            {c ? `${c.temp_c.toFixed(1)}°C · ${c.cycle_count} cycles` : "--"}
          </dd>
        </div>
        <div>
          <dt className="flex items-center gap-1 text-muted-foreground">
            <span>Battery Health</span>
            {c?.charge_full_design_anomaly && (
              <InfoHint
                label="battery health"
                text={`Verified full capacity (${fullMah} mAh); raw kernel design ratio ignored safely.`}
              />
            )}
          </dt>
          <dd className="font-medium text-foreground tabular-nums">
            {c
              ? c.charge_full_design_anomaly
                ? `${c.health} (${fullMah} mAh)`
                : `${c.health} · ${c.design_ratio_pct?.toFixed(0) ?? "--"}%`
              : "--"}
          </dd>
        </div>
      </dl>

      <div className="flex flex-wrap items-center justify-between gap-3 border-y border-border py-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-1.5 text-sm font-medium text-foreground">
            <span>Top-Up 100% Before Travel</span>
            <InfoHint
              label="Top-Up 100% Before Travel"
              text="Temporarily lifts your Desk Battery Care cap to 100%, then automatically restores your desk cap once full."
            />
            {topUpActive && <StatusBadge tone="good" label="Top-Up Active" />}
          </div>
          {topUpActive && (
            <p className="text-[0.8125rem] text-muted-foreground tabular-nums">
              Charging to 100%
              {c?.top_up_remaining_s != null
                ? ` · Auto-restores in ${formatDurationShort(c.top_up_remaining_s)}`
                : ""}
            </p>
          )}
        </div>
        <Button
          type="button"
          variant="outline"
          disabled={topUpMut.isPending}
          onClick={() => topUpMut.mutate({ enabled: !topUpActive })}
        >
          {!topUpActive && <Zap className="size-4 text-primary-text" strokeWidth={1.75} aria-hidden="true" />}
          <span>
            {topUpActive
              ? topUpMut.isPending
                ? "Cancelling…"
                : "Cancel Top-Up"
              : topUpMut.isPending
                ? "Starting…"
                : "Top-Up 100%"}
          </span>
        </Button>
      </div>

      <form onSubmit={handleSave} className="space-y-4">
        <div className="space-y-2">
          <div className="text-[0.8125rem] font-medium text-foreground">Desk Battery Care Preset</div>
          <div className="flex flex-wrap gap-2">
            {DESK_PRESETS.map((preset) => (
              <Button
                key={preset.id}
                type="button"
                size="sm"
                variant={d.deskPreset === preset.id ? "default" : "outline"}
                onClick={() =>
                  setD((p) => ({
                    ...p,
                    isDirty: true,
                    deskPreset: preset.id,
                    enableSc: preset.enableSc ?? p.enableSc,
                    scTuisoc: preset.soc ?? p.scTuisoc,
                  }))
                }
                className="tabular-nums"
              >
                {preset.label}
              </Button>
            ))}
          </div>
        </div>

        <div className="divide-y divide-border border-y border-border">
          <SwitchRow
            id="sc-enable-bypass"
            label="Enable Smart Charging Bypass"
            hint="Holds the battery at your charge cap while powered over USB-C (50% to 100%)."
            checked={d.enableSc}
            onCheckedChange={(enableSc) =>
              setD((p) => ({
                ...p,
                isDirty: true,
                enableSc,
                deskPreset: inferDeskChargePreset(enableSc, p.scTuisoc),
              }))
            }
          />
          <div className="space-y-2 py-3.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-sm font-medium text-foreground">Charge Cap Target</span>
              <span className="text-sm font-semibold text-primary-text tabular-nums">{d.scTuisoc}%</span>
            </div>
            <Slider
              id="sc-soc-slider"
              min={50}
              max={100}
              step={5}
              value={d.scTuisoc}
              onValueChange={(scTuisoc) =>
                setD((p) => ({
                  ...p,
                  isDirty: true,
                  scTuisoc,
                  deskPreset: inferDeskChargePreset(p.enableSc, scTuisoc),
                }))
              }
              aria-label="Smart Charging SoC Cap"
              className="py-3"
            />
            <div className="flex justify-between text-[0.8125rem] text-muted-foreground tabular-nums">
              {["50%", "60%", "80%", "100%"].map((t) => (
                <span key={t}>{t}</span>
              ))}
            </div>
          </div>
        </div>

        <TechnicalDisclosure title="Electrical & Current Details">
          <div className="space-y-3">
            {c && (
              <KeyValueGrid
                items={[
                  {
                    label: "USB-C Input",
                    value:
                      c.vbus_mv != null
                        ? `${(c.vbus_mv / 1000).toFixed(2)} V · ${((c.vbus_mv * Math.max(0, c.ibus_ma ?? 0)) / 1_000_000).toFixed(2)} W`
                        : "--",
                    nums: true,
                  },
                  {
                    label: "VSYS Rail",
                    value: c.vsys_mv != null ? `${(c.vsys_mv / 1000).toFixed(2)} V` : "--",
                    nums: true,
                  },
                  { label: "IBUS Current", value: c.ibus_ma != null ? `${c.ibus_ma} mA` : "--", nums: true },
                  {
                    label: "Pack V / I",
                    value: `${(c.voltage_mv / 1000).toFixed(2)} V · ${c.current_ma} mA`,
                    nums: true,
                  },
                ]}
              />
            )}
            <TextField
              id="sc-ibat-limit"
              label="Charge Current Limit (mA)"
              hint="Caps maximum fast-charge current in milliamps (500 to 5000 mA)."
              fieldClassName="w-full sm:max-w-[240px]"
              type="number"
              min={500}
              max={5000}
              step={100}
              value={d.ibatLimit}
              onChange={(e) => setD((p) => ({ ...p, isDirty: true, ibatLimit: e.target.value }))}
              className="tabular-nums"
            />
          </div>
        </TechnicalDisclosure>

        <div className="flex justify-end">
          <Button type="submit" disabled={saveCharging.isPending} className="px-5">
            {saveCharging.isPending ? "Saving…" : "Save Charging Policy"}
          </Button>
        </div>
      </form>
    </SectionCard>
  );
}
