import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import type { BootstrapSnapshot } from "@/api/types";
import { SubSectionTabs, type SubTabItem } from "@/components/SubSectionTabs";
import { DnsPrivacyTab } from "@/components/services/DnsPrivacyTab";
import { NetFirewallCard } from "@/components/services/NetFirewallCard";
import { PluginsTab } from "@/components/services/PluginsTab";
import { RouterAlertsCard } from "@/components/services/RouterAlertsCard";
import { TailscaleTab } from "@/components/services/TailscaleTab";
import { WireGuardPanel } from "@/components/services/WireGuardPanel";
import { SchedulerTab } from "@/components/settings/SchedulerTab";
import { TooltipProvider } from "@/components/ui/tooltip";
import { prefetchSection } from "@/lib/prefetch";

type ServicesSub = "vpn" | "dns" | "automation" | "plugins";

const BASE_TABS: readonly SubTabItem<ServicesSub>[] = [
  { id: "vpn", label: "VPN" },
  { id: "dns", label: "DNS & Firewall" },
  { id: "automation", label: "Automation" },
  { id: "plugins", label: "Plugins" },
];

interface ServicesPageProps {
  activeSub?: string;
  navigate: (path: string) => void;
  onToast: (msg: string) => void;
}

export function ServicesPage({ activeSub, navigate, onToast }: ServicesPageProps) {
  const queryClient = useQueryClient();
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const capabilities = bootstrapQuery.data?.capabilities;
  const showPlugins = capabilities == null || capabilities.includes("plugins");
  const tabs = showPlugins ? BASE_TABS : BASE_TABS.filter((item) => item.id !== "plugins");

  let current: ServicesSub = "vpn";
  if (activeSub === "dns" || activeSub === "automation") {
    current = activeSub;
  } else if (activeSub === "plugins" && showPlugins) {
    current = "plugins";
  }

  return (
    <TooltipProvider delayDuration={150}>
      <div className="space-y-5">
        <SubSectionTabs
          ariaLabel="Services sub-sections"
          items={tabs}
          activeId={current}
          onSelect={(id) => navigate(`/services/${id}`)}
          onPrefetch={(id) => prefetchSection(queryClient, "services", id)}
        />

        {current === "vpn" && (
          <div className="space-y-5">
            <TailscaleTab onToast={onToast} />
            <WireGuardPanel onToast={onToast} />
          </div>
        )}
        {current === "dns" && (
          <div className="space-y-5">
            <DnsPrivacyTab onToast={onToast} />
            <NetFirewallCard onToast={onToast} />
          </div>
        )}
        {current === "automation" && (
          <div className="space-y-5">
            <SchedulerTab onToast={onToast} />
            <RouterAlertsCard onToast={onToast} />
          </div>
        )}
        {current === "plugins" && showPlugins && <PluginsTab onToast={onToast} />}
      </div>
    </TooltipProvider>
  );
}

export default ServicesPage;
