import type { QueryClient } from "@tanstack/react-query";
import { routerApi } from "@/api/client";
import type { SectionId } from "@/lib/navigation";

const PREFETCH_STALE_MS = 60_000;

export function prefetchSection(queryClient: QueryClient, section: SectionId, sub?: string): void {
  const pf = (queryKey: readonly unknown[], queryFn: () => Promise<unknown>) => {
    void queryClient.prefetchQuery({ queryKey, queryFn, staleTime: PREFETCH_STALE_MS });
  };

  switch (section) {
    case "dashboard":
      break;
    case "internet":
      if (!sub || sub === "esim") {
        pf(["modem-sim-slot"], routerApi.getSimSlot);
        pf(["esim-euicc"], routerApi.getEuicc);
        pf(["esim-auto-policy"], routerApi.getEsimAutoPolicy);
        pf(["esim-metadata"], routerApi.getEsimMetadata);
      } else if (sub === "radio") {
        pf(["modem-bands"], routerApi.getModemBands);
        pf(["rf-diagnostics"], routerApi.getRfDiagnostics);
        pf(["rf-auto"], routerApi.getRfAuto);
        pf(["modem-apns"], routerApi.getApns);
      } else if (sub === "wan") {
        pf(["wan"], routerApi.getWan);
        pf(["wan-wifi-scan"], routerApi.getWanWifiScan);
        pf(["wan-wifi-profiles"], routerApi.getWanWifiProfiles);
      } else if (sub === "sms") {
        pf(["sms-threads"], routerApi.getSmsThreads);
        pf(["sms-forwarding"], routerApi.getSmsForwarding);
        pf(["sms-forwarding-queue"], routerApi.getSmsForwardingQueue);
      }
      break;
    case "network":
      if (sub === "wifi") {
        pf(["wifi-softap"], routerApi.getSoftAp);
      } else if (sub === "traffic") {
        pf(["traffic"], routerApi.getTraffic);
        pf(["net-dataplane"], routerApi.getDataplane);
      } else {
        pf(["vpn"], routerApi.getVpn);
      }
      break;
    case "services":
      if (!sub || sub === "vpn") {
        pf(["services-tailscale"], routerApi.getTailscale);
        pf(["vpn"], routerApi.getVpn);
        pf(["vpn-wireguard"], routerApi.getWireGuard);
        pf(["vpn-wireguard-profiles"], routerApi.listWireGuardProfiles);
      } else if (sub === "dns") {
        pf(["services-doh"], routerApi.getDoh);
        pf(["services-adblock"], routerApi.getAdblock);
      } else if (sub === "automation") {
        pf(["services-scheduler"], routerApi.getScheduler);
        pf(["services-alerts"], routerApi.getRouterAlerts);
        pf(["push-subscriptions"], routerApi.getPushSubscriptions);
      } else if (sub === "plugins") {
        pf(["plugins"], routerApi.getPlugins);
      }
      break;
    case "settings":
      if (!sub || sub === "general") {
        pf(["health"], routerApi.getHealth);
        pf(["config-profiles"], routerApi.getConfigProfiles);
      } else if (sub === "battery") {
        pf(["power-hardware"], routerApi.getPowerHardware);
        pf(["power-thermal-governor"], routerApi.getThermalGovernor);
      } else if (sub === "hardware") {
        pf(["lcd-settings"], routerApi.getLcdSettings);
        pf(["controls"], routerApi.getControls);
      } else if (sub === "security") {
        pf(["auth-tokens"], routerApi.listAuthTokens);
      } else if (sub === "cleanup") {
        pf(["system-debloat"], routerApi.getDebloat);
      } else if (sub === "tools") {
        pf(["diagnostics-net"], routerApi.getNetDiagnostics);
      } else if (sub === "logs") {
        pf(["diagnostics-bundle"], routerApi.getDiagnosticsBundle);
        pf(["observability-settings"], routerApi.getObservabilitySettings);
      }
      break;
    default: {
      const _exhaustive: never = section;
      void _exhaustive;
      break;
    }
  }
}
