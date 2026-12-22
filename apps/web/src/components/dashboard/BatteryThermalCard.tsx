import { BatteryCharging, ChevronRight, Flame } from "lucide-react";
import type { PowerChargingStatus, PowerThermalsStatus, RouterStatus, SectionId } from "@/api/types";
import { StatusBadge, type StatusTone } from "@/components/status";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

function chargeStateBadge(chargeState: string, enableSc: boolean): { label: string; tone: StatusTone } {
  switch (chargeState) {
    case "Charging":
      return { label: "Charging", tone: "good" };
    case "Capped":
      return { label: "Capped", tone: "accent" };
    case "Full":
      return { label: "Full", tone: "good" };
    default:
      return enableSc ? { label: "Battery Care", tone: "neutral" } : { label: "On Battery", tone: "neutral" };
  }
}

function thermalSeverityTone(severity: string): StatusTone {
  const lower = severity.toLowerCase();
  if (lower === "hot") return "bad";
  if (lower === "elevated") return "warn";
  if (lower === "normal") return "good";
  return "neutral";
}

export function computeThermalBarPct(tempC: number | null, hotC?: number | null): number {
  if (tempC === null || !Number.isFinite(tempC)) return 0;
  const minC = 20;
  if (typeof hotC !== "number" || !Number.isFinite(hotC) || hotC <= minC) return 0;
  return Math.max(6, Math.min(100, Math.round(((tempC - minC) / (hotC - minC)) * 100)));
}

export function BatteryThermalCard({
  status,
  charging,
  thermals,
  navigate,
  onPrefetchSection,
}: {
  status: RouterStatus;
  charging?: PowerChargingStatus;
  thermals?: PowerThermalsStatus;
  navigate: (path: string) => void;
  onPrefetchSection?: (section: SectionId, sub?: string) => void;
}) {
  const paZone = thermals?.zones.find((z) => z.key === "mtktsbtsnrpa") ?? thermals?.zones[0];
  const paLabel = paZone?.label || "Modem PA";
  const paTemp = paZone ? paZone.temp_c : (thermals?.highest_temp_c ?? null);
  const paHotC = paZone?.hot_c ?? thermals?.thresholds.hot_c ?? null;
  const paSeverity = paZone
    ? safeEnumLabel(paZone.severity)
    : thermals?.overall_severity
      ? safeEnumLabel(thermals.overall_severity)
      : "--";
  const paTone = thermalSeverityTone(paSeverity);
  const paPct = computeThermalBarPct(paTemp, paHotC);

  const batteryPct = Math.max(0, Math.min(100, charging?.battery_pct ?? status.battery_pct));
  const drawWatts = charging?.router_watts ?? status.router_watts;
  const chargeState = charging?.charging_state ?? status.charging_state;
  const chargeWatts = charging?.charging_watts ?? null;
  const enableSc = charging?.enable_sc ?? status.enable_sc;
  const capPct = Math.max(50, Math.min(100, charging?.sc_tuisoc ?? status.sc_tuisoc));
  const powerBadge = chargeStateBadge(chargeState, enableSc);
  const batteryBarFill =
    chargeState === "Charging" || batteryPct >= 40
      ? "bg-status-good-fill"
      : batteryPct >= 20
        ? "bg-status-warn-fill"
        : "bg-status-bad";
  const thermalBarFill =
    paTone === "bad"
      ? "bg-status-bad"
      : paTone === "warn"
        ? "bg-status-warn-fill"
        : paTone === "good"
          ? "bg-status-good-fill"
          : "bg-muted-foreground/40";
  const thermalStageSuffix =
    status.thermal_stage && status.thermal_stage !== "normal"
      ? ` · ${safeEnumLabel(status.thermal_stage)}`
      : "";

  return (
    <Card className="h-full">
      <CardHeader>
        <div className="flex items-center gap-2">
          <BatteryCharging
            className="size-4 shrink-0 text-primary-text"
            strokeWidth={1.75}
            aria-hidden="true"
          />
          <CardTitle className="text-balance">Battery &amp; Thermal Health</CardTitle>
        </div>
        <StatusBadge tone={powerBadge.tone} label={powerBadge.label} />
      </CardHeader>

      <CardContent className="flex-1 space-y-4">
        <div className="space-y-2.5">
          <div className="flex items-baseline justify-between gap-2 tabular-nums" aria-live="off">
            <span className="text-[1.75rem] leading-tight font-semibold tracking-[-0.02em] text-foreground">
              {batteryPct}%
            </span>
            <span className="text-[0.8125rem] text-muted-foreground">
              {enableSc ? `Desk Cap ${capPct}%` : "Uncapped Charge"}
            </span>
          </div>

          <div className="relative h-2.5 w-full rounded-full bg-muted" aria-hidden="true">
            <div
              className={cn("h-full rounded-full transition-[width] duration-200 ease-out", batteryBarFill)}
              style={{ width: `${batteryPct}%` }}
            />
            {enableSc && capPct < 100 && (
              <span
                style={{ left: `${capPct}%` }}
                className="pointer-events-none absolute -top-0.5 h-3.5 w-0.5 -translate-x-1/2 rounded-full bg-foreground/70"
              />
            )}
          </div>

          <dl className="grid grid-cols-3 gap-3 pt-0.5 text-[0.8125rem] tabular-nums">
            <div>
              <dt className="text-muted-foreground">Draw</dt>
              <dd className="mt-0.5 font-semibold text-foreground">
                {drawWatts != null ? `${drawWatts.toFixed(1)} W` : "--"}
              </dd>
            </div>
            <div>
              <dt className="text-muted-foreground">Charge</dt>
              <dd className="mt-0.5 font-semibold text-foreground">
                {chargeState === "Charging"
                  ? chargeWatts !== null
                    ? `+${chargeWatts.toFixed(1)} W`
                    : "--"
                  : "0.0 W"}
              </dd>
            </div>
            <div>
              <dt className="text-muted-foreground">Smart Cap</dt>
              <dd className="mt-0.5 font-semibold text-foreground">{enableSc ? `${capPct}%` : "Off"}</dd>
            </div>
          </dl>
        </div>

        <div className="space-y-2 border-t border-border pt-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-muted-foreground">
              <Flame className="size-3.5 shrink-0" strokeWidth={1.75} aria-hidden="true" />
              <span>
                {paLabel}
                {thermalStageSuffix}
              </span>
            </div>
            <div className="flex items-center gap-2 tabular-nums">
              <span className="text-sm font-semibold text-foreground">
                {paTemp !== null ? `${paTemp.toFixed(1)}°C` : "--"}
              </span>
              <StatusBadge tone={paTone} label={paSeverity} />
            </div>
          </div>
          <div className="h-2 w-full overflow-hidden rounded-full bg-muted" aria-hidden="true">
            <div
              className={cn("h-full rounded-full transition-[width] duration-200 ease-out", thermalBarFill)}
              style={{ width: `${paPct}%` }}
            />
          </div>
        </div>
      </CardContent>

      <CardFooter className="pt-3">
        <button
          type="button"
          onClick={() => navigate("/settings/battery")}
          onMouseEnter={() => onPrefetchSection?.("settings", "battery")}
          onFocus={() => onPrefetchSection?.("settings", "battery")}
          onTouchStart={() => onPrefetchSection?.("settings", "battery")}
          className="-mx-2 flex min-h-11 w-[calc(100%+1rem)] items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-[0.8125rem] font-medium text-foreground transition-colors hover:bg-muted/50 hover:text-primary-text active:scale-[0.995] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8"
        >
          <span>Battery &amp; Thermals</span>
          <ChevronRight
            className="size-4 shrink-0 text-muted-foreground"
            strokeWidth={1.75}
            aria-hidden="true"
          />
        </button>
      </CardFooter>
    </Card>
  );
}
