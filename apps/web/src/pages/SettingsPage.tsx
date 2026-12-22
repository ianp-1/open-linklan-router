import { useQuery, useQueryClient } from "@tanstack/react-query";
import { BatteryCharging, Cpu, FileText, Gauge, KeyRound, Monitor, RefreshCw, Sliders } from "lucide-react";
import { routerApi } from "@/api/client";
import type {
  ConfirmPrompt,
  LcdSettings,
  OtaStatus,
  PowerChargingStatus,
  PowerThermalsStatus,
  RouterStatus,
} from "@/api/types";
import { SubSectionTabs } from "@/components/SubSectionTabs";
import { ChangePasswordCard, DeviceIdentityCard } from "@/components/settings/AccountSecurityCards";
import { ActiveDiagnosticsCard } from "@/components/settings/ActiveDiagnosticsCard";
import { AgentHealthPowerCard } from "@/components/settings/AgentHealthPowerCard";
import { BatteryThermalsTab } from "@/components/settings/BatteryThermalsTab";
import { CompanionPairingCard } from "@/components/settings/CompanionPairingCard";
import { ConfigProfilesCard } from "@/components/settings/ConfigProfilesCard";
import { ControlsRemapTab } from "@/components/settings/ControlsRemapTab";
import { formatControlsPresetBadge } from "@/components/settings/controlsCatalog";
import { DiagnosticsBundleCard } from "@/components/settings/DiagnosticsBundleCard";
import { FrontLcdCard } from "@/components/settings/FrontLcdCard";
import { NetPlaneInspectorCard } from "@/components/settings/NetPlaneInspectorCard";
import { ObservabilityCard } from "@/components/settings/ObservabilityCard";
import { SpeedtestCard } from "@/components/settings/SpeedtestCard";
import { SystemCleanupTab } from "@/components/settings/SystemCleanupTab";
import { UpdatesTab } from "@/components/settings/UpdatesTab";
import { Card, CardContent } from "@/components/ui/card";
import { TooltipProvider } from "@/components/ui/tooltip";
import { isSettingsSub, SETTINGS_GROUPS, SETTINGS_ITEMS, type SettingsSub } from "@/lib/navigation";
import { prefetchSection } from "@/lib/prefetch";
import { cn } from "@/lib/utils";

const SETTINGS_ICONS: Readonly<Record<SettingsSub, typeof Sliders>> = {
  general: Sliders,
  battery: BatteryCharging,
  hardware: Monitor,
  security: KeyRound,
  updates: RefreshCw,
  cleanup: Cpu,
  tools: Gauge,
  logs: FileText,
};

export function SettingsPage({
  activeSub,
  status,
  charging,
  thermals,
  lcd,
  ota,
  navigate,
  onRequestConfirm,
  onRebooting,
  onToast,
}: {
  activeSub?: string;
  status?: RouterStatus;
  charging?: PowerChargingStatus;
  thermals?: PowerThermalsStatus;
  lcd?: LcdSettings;
  ota?: OtaStatus;
  navigate: (path: string) => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onRebooting: (rebooting: boolean) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const controlsQuery = useQuery({
    queryKey: ["controls"],
    queryFn: routerApi.getControls,
    staleTime: 60_000,
    retry: false,
  });

  const current: SettingsSub = isSettingsSub(activeSub) ? activeSub : "general";

  const resolveMeta = (id: SettingsSub, defaultMeta: string): string => {
    switch (id) {
      case "general":
        return status?.device_name || defaultMeta;
      case "battery":
        return charging
          ? `${charging.battery_pct}% · ${thermals?.highest_temp_c.toFixed(0) ?? "--"}°C`
          : defaultMeta;
      case "hardware":
        return lcd?.stealth ? "LCD Stealth" : formatControlsPresetBadge(controlsQuery.data?.preset);
      case "updates":
        return ota ? `v${ota.current_version}` : defaultMeta;
      case "security":
      case "cleanup":
      case "tools":
      case "logs":
        return defaultMeta;
    }
  };

  return (
    <TooltipProvider delayDuration={150}>
      <div className="space-y-5">
        <div className="lg:hidden">
          <SubSectionTabs
            ariaLabel="Settings sub-sections"
            items={SETTINGS_ITEMS}
            activeId={current}
            onSelect={(id) => navigate(`/settings/${id}`)}
            onPrefetch={(id) => prefetchSection(queryClient, "settings", id)}
          />
        </div>
        <div className="grid grid-cols-1 gap-5 lg:grid-cols-[240px_minmax(0,1fr)] lg:items-start">
          <Card className="hidden gap-0 overflow-hidden p-2 lg:flex">
            <CardContent
              className="flex flex-col gap-3"
              role="tablist"
              aria-label="Settings sections"
              aria-orientation="vertical"
            >
              {SETTINGS_GROUPS.map((group, groupIdx) => (
                <div
                  key={group.id}
                  className={cn("flex flex-col gap-0.5", groupIdx > 0 && "border-t border-border pt-3")}
                >
                  <div
                    role="presentation"
                    className="px-3 pb-1 text-[0.8125rem] font-semibold uppercase tracking-wider text-muted-foreground"
                  >
                    {group.label}
                  </div>
                  {group.items.map((item) => {
                    const Icon = SETTINGS_ICONS[item.id];
                    const selected = item.id === current;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        role="tab"
                        aria-selected={selected}
                        onClick={() => navigate(`/settings/${item.id}`)}
                        onMouseEnter={() => prefetchSection(queryClient, "settings", item.id)}
                        onFocus={() => prefetchSection(queryClient, "settings", item.id)}
                        onTouchStart={() => prefetchSection(queryClient, "settings", item.id)}
                        className={cn(
                          "flex min-h-12 w-full items-center gap-3 rounded-lg px-3 py-2 text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring active:scale-[0.99]",
                          selected ? "bg-accent text-accent-foreground" : "text-foreground hover:bg-muted/60",
                        )}
                      >
                        <Icon className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-sm font-medium leading-snug">
                            {item.label}
                          </span>
                          <span className="block truncate text-[0.8125rem] text-muted-foreground tabular-nums">
                            {resolveMeta(item.id, item.defaultMeta)}
                          </span>
                        </span>
                      </button>
                    );
                  })}
                </div>
              ))}
            </CardContent>
          </Card>
          <div className="min-w-0">
            {current === "general" && (
              <div className="space-y-5">
                <DeviceIdentityCard onToast={onToast} />
                <ConfigProfilesCard onRequestConfirm={onRequestConfirm} onToast={onToast} />
                <AgentHealthPowerCard
                  onRequestConfirm={onRequestConfirm}
                  onRebooting={onRebooting}
                  onToast={onToast}
                />
              </div>
            )}
            {current === "battery" && (
              <BatteryThermalsTab charging={charging} thermals={thermals} onToast={onToast} />
            )}
            {current === "hardware" && (
              <div className="space-y-5">
                <FrontLcdCard
                  lcd={lcd}
                  stockLcdMode={status?.stock_lcd_mode}
                  onRequestConfirm={onRequestConfirm}
                  onToast={onToast}
                />
                <ControlsRemapTab onRequestConfirm={onRequestConfirm} onToast={onToast} />
              </div>
            )}
            {current === "security" && (
              <div className="grid grid-cols-1 items-stretch gap-5 lg:grid-cols-2">
                <ChangePasswordCard onToast={onToast} />
                <CompanionPairingCard onRequestConfirm={onRequestConfirm} onToast={onToast} />
              </div>
            )}
            {current === "updates" && <UpdatesTab ota={ota} onToast={onToast} />}
            {current === "cleanup" && (
              <SystemCleanupTab onRequestConfirm={onRequestConfirm} onToast={onToast} />
            )}
            {current === "tools" && (
              <div className="space-y-5">
                <SpeedtestCard onToast={onToast} />
                <ActiveDiagnosticsCard onToast={onToast} />
                <NetPlaneInspectorCard />
              </div>
            )}
            {current === "logs" && (
              <div className="space-y-5">
                <DiagnosticsBundleCard onToast={onToast} />
                <ObservabilityCard onToast={onToast} />
              </div>
            )}
          </div>
        </div>
      </div>
    </TooltipProvider>
  );
}

export default SettingsPage;
