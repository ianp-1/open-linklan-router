import { useQueryClient } from "@tanstack/react-query";
import type { ConfirmPrompt, FreshnessState, RouterStatus } from "@/api/types";
import { AtConsoleTab } from "@/components/cellular/AtConsoleTab";
import { BandsRfTab } from "@/components/cellular/BandsRfTab";
import { EsimSimTab } from "@/components/cellular/EsimSimTab";
import { SmsTab } from "@/components/cellular/SmsTab";
import { SubSectionTabs, type SubTabItem } from "@/components/SubSectionTabs";
import { WanInternetTab } from "@/components/services/WanInternetTab";
import { TooltipProvider } from "@/components/ui/tooltip";
import { prefetchSection } from "@/lib/prefetch";

type InternetSub = "esim" | "radio" | "wan" | "sms" | "at";

const INTERNET_TABS: readonly SubTabItem<InternetSub>[] = [
  { id: "esim", label: "Cellular & SIM" },
  { id: "radio", label: "Bands & RF" },
  { id: "wan", label: "Multi-WAN" },
  { id: "sms", label: "SMS" },
  { id: "at", label: "AT Console" },
];

interface InternetPageProps {
  activeSub?: string;
  status?: RouterStatus;
  freshness: FreshnessState;
  navigate: (path: string) => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}

export function InternetPage({
  activeSub,
  status,
  freshness,
  navigate,
  onRequestConfirm,
  onToast,
}: InternetPageProps) {
  const queryClient = useQueryClient();
  const current: InternetSub =
    activeSub === "radio" || activeSub === "wan" || activeSub === "sms" || activeSub === "at"
      ? activeSub
      : "esim";

  return (
    <TooltipProvider delayDuration={150}>
      <div className="space-y-5">
        <SubSectionTabs
          ariaLabel="Internet sub-sections"
          items={INTERNET_TABS}
          activeId={current}
          onSelect={(id) => navigate(`/internet/${id}`)}
          onPrefetch={(id) => prefetchSection(queryClient, "internet", id)}
        />

        {current === "esim" && <EsimSimTab onRequestConfirm={onRequestConfirm} onToast={onToast} />}
        {current === "radio" && (
          <BandsRfTab
            status={status}
            freshness={freshness}
            onRequestConfirm={onRequestConfirm}
            onToast={onToast}
          />
        )}
        {current === "wan" && <WanInternetTab onToast={onToast} />}
        {current === "sms" && <SmsTab onRequestConfirm={onRequestConfirm} onToast={onToast} />}
        {current === "at" && <AtConsoleTab onRequestConfirm={onRequestConfirm} onToast={onToast} />}
      </div>
    </TooltipProvider>
  );
}

export default InternetPage;
