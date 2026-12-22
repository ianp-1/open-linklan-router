import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { routerApi } from "@/api/client";
import type {
  EthernetIpConfig,
  EthernetRoleUpdateRequest,
  WanMacUpdateRequest,
  WanPolicyUpdateRequest,
} from "@/api/types";
import { CaptivePortalBanner } from "@/components/services/CaptivePortalBanner";
import { EthernetTetherCard } from "@/components/services/EthernetTetherCard";
import { WanPolicyCard } from "@/components/services/WanPolicyCard";
import { WanStatusCard } from "@/components/services/WanStatusCard";
import { WifiConnectDialog, type WifiConnectTarget } from "@/components/services/WifiConnectDialog";
import { WifiRepeaterCard } from "@/components/services/WifiRepeaterCard";
import { QueryState } from "@/components/shared";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatWanErrorMessage } from "@/lib/wan";

export function WanInternetTab({ onToast }: { onToast: (msg: string) => void }) {
  const [connectTarget, setConnectTarget] = useState<WifiConnectTarget | null>(null);
  const [policyError, setPolicyError] = useState<string | null>(null);
  const [ethernetError, setEthernetError] = useState<string | null>(null);
  const [ethIpError, setEthIpError] = useState<string | null>(null);
  const [ethMacError, setEthMacError] = useState<string | null>(null);
  const [wifiMacError, setWifiMacError] = useState<string | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);

  const wanQuery = useQuery({ queryKey: ["wan"], queryFn: routerApi.getWan });
  const scanQuery = useQuery({ queryKey: ["wan-wifi-scan"], queryFn: routerApi.getWanWifiScan });
  const profilesQuery = useQuery({
    queryKey: ["wan-wifi-profiles"],
    queryFn: routerApi.getWanWifiProfiles,
  });
  const clientsQuery = useQuery({ queryKey: ["clients"], queryFn: routerApi.getClients });

  const policyMut = useApiMutation({
    mutationFn: (body: WanPolicyUpdateRequest) => routerApi.updateWanPolicy(body),
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: () => {
      setPolicyError(null);
      setEthernetError(null);
      onToast("WAN failover policy saved.");
    },
    onError: (err) => setPolicyError(formatWanErrorMessage(err, "Failed to save WAN policy.")),
    onToast,
    errorFallback: "Failed to save WAN policy.",
  });

  const scanMut = useApiMutation({
    mutationFn: routerApi.scanWanWifi,
    cacheKey: ["wan-wifi-scan"],
    invalidate: [["wan"]],
    onSuccess: (res) => {
      setScanError(null);
      onToast(`Found ${res.networks.length} nearby Wi-Fi network${res.networks.length === 1 ? "" : "s"}.`);
    },
    onError: (err) => setScanError(formatWanErrorMessage(err, "Wi-Fi scan failed.")),
    onToast,
    errorFallback: "Wi-Fi scan failed.",
  });

  const connectMut = useApiMutation({
    mutationFn: routerApi.connectWanWifi,
    cacheKey: ["wan"],
    invalidate: [["status"], ["wan-wifi-profiles"], ["wan-wifi-scan"]],
    onSuccess: (next) => {
      setConnectTarget(null);
      onToast(
        next.wifi.connected_ssid
          ? `Connected to ${next.wifi.connected_ssid}.`
          : "Wi-Fi WAN connection updated.",
      );
    },
    onToast,
    errorFallback: "Failed to connect to Wi-Fi network.",
  });

  const disconnectMut = useApiMutation({
    mutationFn: routerApi.disconnectWanWifi,
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: () => onToast("Disconnected Wi-Fi repeater."),
    onToast,
    errorFallback: "Failed to disconnect Wi-Fi repeater.",
  });

  const deleteProfileMut = useApiMutation({
    mutationFn: routerApi.deleteWanWifiProfile,
    cacheKey: ["wan-wifi-profiles"],
    invalidate: [["wan-wifi-scan"]],
    onSuccess: () => onToast("Saved Wi-Fi profile forgotten."),
    onToast,
    errorFallback: "Failed to forget Wi-Fi profile.",
  });

  const ethernetMut = useApiMutation({
    mutationFn: (body: EthernetRoleUpdateRequest) => routerApi.updateEthernetRole(body),
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: (next) => {
      setEthernetError(null);
      setPolicyError(null);
      onToast(
        next.ethernet.quiet_ap
          ? "Ethernet settings updated. Local Wi-Fi turned off."
          : `Ethernet set to ${next.ethernet.role === "lan_tether" ? "LAN Out" : "WAN In"}.`,
      );
    },
    onError: (err) => setEthernetError(formatWanErrorMessage(err, "Failed to update Ethernet settings.")),
    onToast,
    errorFallback: "Failed to update Ethernet settings.",
  });

  const ethernetIpMut = useApiMutation({
    mutationFn: (body: EthernetIpConfig) => routerApi.updateEthernetIp(body),
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: (next) => {
      setEthIpError(null);
      onToast(
        next.ethernet.ip_config?.mode === "static"
          ? `Ethernet static IP saved (${next.ethernet.ip_config.ipv4_cidr ?? ""}).`
          : "Ethernet reset to DHCP.",
      );
    },
    onError: (err) =>
      setEthIpError(formatWanErrorMessage(err, "Failed to update Ethernet IP configuration.")),
    onToast,
    errorFallback: "Failed to update Ethernet IP configuration.",
  });

  const wanMacMut = useApiMutation({
    mutationFn: (body: WanMacUpdateRequest) => routerApi.updateWanMac(body),
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: (next, vars) => {
      if (vars.source === "wifi") {
        setWifiMacError(null);
        onToast(
          next.wifi.mac_clone
            ? `Wi-Fi MAC cloned to ${next.wifi.mac_clone}.`
            : "Wi-Fi MAC restored to factory.",
        );
      } else {
        setEthMacError(null);
        onToast(
          next.ethernet.mac_clone
            ? `Ethernet MAC cloned to ${next.ethernet.mac_clone}.`
            : "Ethernet MAC restored to factory.",
        );
      }
    },
    onError: (err, vars) => {
      const msg = formatWanErrorMessage(err, "Failed to update MAC address.");
      if (vars.source === "wifi") setWifiMacError(msg);
      else setEthMacError(msg);
    },
    onToast,
    errorFallback: "Failed to update MAC address.",
  });

  const cloneClientMacMut = useApiMutation({
    mutationFn: (clientId: string) => routerApi.cloneWanWifiClientMac({ client_id: clientId }),
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: (next) => {
      setWifiMacError(null);
      onToast(
        next.wifi.mac_clone
          ? `Cloned connected client MAC onto Wi-Fi repeater (${next.wifi.mac_clone}).`
          : "Wi-Fi client MAC clone applied.",
      );
    },
    onError: (err) => setWifiMacError(formatWanErrorMessage(err, "Failed to clone client MAC.")),
    onToast,
    errorFallback: "Failed to clone client MAC.",
  });

  const captiveMut = useApiMutation({
    mutationFn: routerApi.setCaptivePortalAssist,
    cacheKey: ["wan"],
    invalidate: [["status"]],
    onSuccess: (next) =>
      onToast(
        next.captive_portal.state === "assist_active"
          ? "Captive Portal Assist enabled."
          : "Captive Portal Assist disabled.",
      ),
    onToast,
    errorFallback: "Failed to toggle Captive Portal Assist.",
  });

  const status = wanQuery.data;

  return (
    <QueryState
      isPending={wanQuery.isPending}
      isError={wanQuery.isError}
      hasData={Boolean(status)}
      loadingLabel="Loading Multi-WAN status…"
      errorLabel="Unable to load Multi-WAN status."
      onRetry={() => void wanQuery.refetch()}
    >
      {status && (
        <div className="space-y-5">
          <CaptivePortalBanner
            captive={status.captive_portal}
            isPending={captiveMut.isPending}
            onToggleAssist={(enabled, ttlS) => captiveMut.mutate({ enabled, ttl_s: ttlS })}
          />

          <WanStatusCard status={status} />

          <WifiRepeaterCard
            wifi={status.wifi}
            scan={scanQuery.data}
            profiles={profilesQuery.data}
            clients={clientsQuery.data?.clients}
            isScanning={scanMut.isPending}
            isDisconnecting={disconnectMut.isPending}
            isDeletingProfile={deleteProfileMut.isPending}
            isMacPending={wanMacMut.isPending && wanMacMut.variables?.source === "wifi"}
            isCloningClientMac={cloneClientMacMut.isPending}
            scanError={scanError}
            macError={wifiMacError}
            onScan={() => scanMut.mutate()}
            onDisconnect={() => disconnectMut.mutate()}
            onSelectConnect={setConnectTarget}
            onConnectSaved={(profile) =>
              connectMut.mutate({
                profile_id: profile.id,
                ssid: profile.ssid,
                security: profile.security,
                prefer_opposite_band: profile.prefer_opposite_band,
                auto_randomize_mac: profile.auto_randomize_mac,
              })
            }
            onDeleteProfile={(id) => deleteProfileMut.mutate(id)}
            onUpdateMac={(body) => wanMacMut.mutate(body)}
            onCloneClientMac={(clientId) => cloneClientMacMut.mutate(clientId)}
          />

          <div className="grid grid-cols-1 items-stretch gap-5 lg:grid-cols-2">
            <WanPolicyCard
              status={status}
              isPending={policyMut.isPending}
              conflictError={policyError}
              onClearConflict={() => setPolicyError(null)}
              onSave={(body) => policyMut.mutate(body)}
            />

            <EthernetTetherCard
              ethernet={status.ethernet}
              wanMode={status.mode}
              isPending={ethernetMut.isPending}
              isIpPending={ethernetIpMut.isPending}
              isMacPending={wanMacMut.isPending && wanMacMut.variables?.source === "ethernet"}
              conflictError={ethernetError}
              ipError={ethIpError}
              macError={ethMacError}
              onClearConflict={() => setEthernetError(null)}
              onUpdate={(body) => ethernetMut.mutate(body)}
              onUpdateIp={(body) => ethernetIpMut.mutate(body)}
              onUpdateMac={(body) => wanMacMut.mutate(body)}
            />
          </div>

          <WifiConnectDialog
            target={connectTarget}
            isPending={connectMut.isPending}
            onClose={() => setConnectTarget(null)}
            onConnect={(body) => connectMut.mutate(body)}
          />
        </div>
      )}
    </QueryState>
  );
}
