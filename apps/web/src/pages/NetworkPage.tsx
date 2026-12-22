import { useQueryClient } from "@tanstack/react-query";
import type { ClientsResponse, ConfirmPrompt, RouterStatus } from "@/api/types";
import { ConnectedTab } from "@/components/clients/ConnectedTab";
import { TopologyTab } from "@/components/clients/TopologyTab";
import { WifiApTab } from "@/components/clients/WifiApTab";
import { SubSectionTabs, type SubTabItem } from "@/components/SubSectionTabs";
import { TrafficTab } from "@/components/services/TrafficTab";
import { TooltipProvider } from "@/components/ui/tooltip";
import { prefetchSection } from "@/lib/prefetch";

type NetworkSub = "clients" | "wifi" | "topology" | "traffic";

const NETWORK_TABS: readonly SubTabItem<NetworkSub>[] = [
  { id: "clients", label: "Clients" },
  { id: "wifi", label: "Wi-Fi AP" },
  { id: "topology", label: "Topology" },
  { id: "traffic", label: "Traffic & QoS" },
];

interface NetworkPageProps {
  activeSub?: string;
  status?: RouterStatus;
  clients?: ClientsResponse;
  navigate: (path: string) => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}

export function NetworkPage({
  activeSub,
  status,
  clients,
  navigate,
  onRequestConfirm,
  onToast,
}: NetworkPageProps) {
  const queryClient = useQueryClient();
  const current: NetworkSub =
    activeSub === "wifi" || activeSub === "topology" || activeSub === "traffic" ? activeSub : "clients";

  return (
    <TooltipProvider delayDuration={150}>
      <div className="space-y-5">
        <SubSectionTabs
          ariaLabel="Network sub-sections"
          items={NETWORK_TABS}
          activeId={current}
          onSelect={(id) => navigate(`/network/${id}`)}
          onPrefetch={(id) => prefetchSection(queryClient, "network", id)}
        />

        {current === "clients" && <ConnectedTab clientsData={clients} onToast={onToast} />}
        {current === "wifi" && <WifiApTab onRequestConfirm={onRequestConfirm} onToast={onToast} />}
        {current === "topology" && <TopologyTab status={status} clientsData={clients} />}
        {current === "traffic" && <TrafficTab onToast={onToast} />}
      </div>
    </TooltipProvider>
  );
}

export default NetworkPage;
