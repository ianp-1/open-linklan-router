import { useQuery } from "@tanstack/react-query";
import { Flame } from "lucide-react";
import { routerApi } from "@/api/client";
import type { PowerChargingStatus, PowerThermalsStatus } from "@/api/types";
import { DeskBatteryCard } from "@/components/settings/DeskBatteryCard";
import { PowerHardwareCard } from "@/components/settings/PowerHardwareCard";
import { ThermalGovernorCard } from "@/components/settings/ThermalGovernorCard";
import { SectionCard, StatusBadge, type StatusTone } from "@/components/shared";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Separator } from "@/components/ui/separator";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

const severityTone = (severity: string): StatusTone =>
  severity === "hot" ? "bad" : severity === "elevated" ? "warn" : "good";
const severityText = (severity: string): string =>
  severity === "hot" ? "text-status-bad" : severity === "elevated" ? "text-status-warn" : "text-foreground";

export function BatteryThermalsTab({
  charging: initialCharging,
  thermals: initialThermals,
  onToast,
}: {
  charging?: PowerChargingStatus;
  thermals?: PowerThermalsStatus;
  onToast: (msg: string) => void;
}) {
  const thermalsQuery = useQuery({
    queryKey: ["power-thermals"],
    queryFn: routerApi.getPowerThermals,
    staleTime: Number.POSITIVE_INFINITY,
  });

  const t = thermalsQuery.data ?? initialThermals;
  const zones = t?.zones ?? [];
  const priorityKeys = new Set(
    zones.filter((z) => z.highlight || z.severity === "elevated" || z.severity === "hot").map((z) => z.key),
  );
  if (priorityKeys.size < 3) {
    const rank = (k: string) => (k.includes("cpu") ? 0 : k.includes("battery") ? 1 : 2);
    for (const zone of zones
      .filter((z) => !priorityKeys.has(z.key))
      .sort((a, b) => rank(a.key) - rank(b.key) || b.temp_c - a.temp_c)) {
      if (priorityKeys.size >= 3) break;
      priorityKeys.add(zone.key);
    }
  }
  const keyZones = zones.filter((z) => priorityKeys.has(z.key));
  const extraZones = zones.filter((z) => !priorityKeys.has(z.key));

  const renderState = (sev: string) =>
    sev === "elevated" || sev === "hot" ? (
      <StatusBadge tone={severityTone(sev)} label={safeEnumLabel(sev)} />
    ) : (
      <span className="text-[0.8125rem] text-muted-foreground">{safeEnumLabel(sev)}</span>
    );

  const renderZoneList = (items: typeof zones) => (
    <>
      <div className="divide-y divide-border sm:hidden">
        {items.map((z) => (
          <div key={z.key} className="flex items-center justify-between gap-3 py-3 text-[0.8125rem]">
            <div className="flex min-w-0 items-center gap-2">
              {z.highlight && <span className="size-2 shrink-0 rounded-full bg-primary" aria-hidden="true" />}
              <span className="truncate font-medium text-foreground">{z.label}</span>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <span className={cn("font-semibold tabular-nums", severityText(z.severity))}>
                {z.temp_c.toFixed(1)}°C
              </span>
              {renderState(z.severity)}
            </div>
          </div>
        ))}
      </div>

      <div className="hidden sm:block">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Sensor</TableHead>
              <TableHead className="text-right">Temperature</TableHead>
              <TableHead className="text-right">State</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {items.map((z) => (
              <TableRow key={z.key} data-testid="thermal-zone-row">
                <TableCell className="font-medium text-foreground">
                  <span className="inline-flex items-center gap-2">
                    {z.highlight && (
                      <span className="size-2 shrink-0 rounded-full bg-primary" aria-hidden="true" />
                    )}
                    <span>{z.label}</span>
                  </span>
                </TableCell>
                <TableCell className={cn("text-right font-semibold tabular-nums", severityText(z.severity))}>
                  {z.temp_c.toFixed(1)}°C
                </TableCell>
                <TableCell className="text-right">{renderState(z.severity)}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </>
  );

  return (
    <div className="space-y-5">
      <DeskBatteryCard charging={initialCharging} onToast={onToast} />
      <ThermalGovernorCard charging={initialCharging} onToast={onToast} />
      <PowerHardwareCard />

      <SectionCard
        icon={Flame}
        title="Thermal Zones"
        hint={
          t
            ? `Elevated warning starts at ${t.thresholds.elevated_c}°C; hot throttle alert at ${t.thresholds.hot_c}°C.`
            : "Elevated and hot thermal thresholds are reported by the router monitor."
        }
        headerRight={
          <StatusBadge
            tone={severityTone(t?.overall_severity ?? "normal")}
            label={`Peak ${t ? `${t.highest_temp_c.toFixed(1)}°C` : "--"}`}
            className="tabular-nums"
          />
        }
        contentClassName="space-y-3"
        query={thermalsQuery}
        hasData={Boolean(t)}
        loadingLabel="Loading thermal zone telemetry…"
        errorLabel="Unable to load thermal zone sensors."
      >
        <Separator />
        {zones.length === 0 ? (
          <p className="py-2 text-sm text-muted-foreground">No thermal sensors reported.</p>
        ) : (
          <div className="space-y-3">
            {renderZoneList(keyZones)}
            {extraZones.length > 0 && (
              <TechnicalDisclosure title={`All Thermal Sensors (${zones.length})`}>
                {renderZoneList(extraZones)}
              </TechnicalDisclosure>
            )}
          </div>
        )}
      </SectionCard>
    </div>
  );
}
