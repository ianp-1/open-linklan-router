import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type { BootstrapSnapshot, RouterStatus, TailscaleLoginResponse, TailscaleStatus } from "@/api/types";
import { TailscaleConfigCard } from "@/components/services/TailscaleConfigCard";
import { TailscaleDevicesCard, TailscaleExitNodeCard } from "@/components/services/TailscalePeersSection";
import { TailscaleStatusCard } from "@/components/services/TailscaleStatusCard";
import { QueryState } from "@/components/shared";
import { useApiMutation } from "@/hooks/useApiMutation";

export { isSafeExternalHttpUrl } from "@/components/services/TailscaleStatusCard";

function validateServerUrl(raw: string): string | null {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (!trimmed) return "Enter a custom server URL starting with https:// or http://.";
  return /^https?:\/\/\S+$/i.test(trimmed)
    ? null
    : "Custom server URL must begin with https:// or http:// and contain no spaces.";
}

export function deriveLanSlash24(ip?: string | null): string | null {
  if (!ip) return null;
  const parts = ip.trim().split(".");
  if (parts.length !== 4) return null;
  const nums = parts.map((p) => (/^\d{1,3}$/.test(p) ? Number(p) : -1));
  if (nums.some((n) => n < 0 || n > 255)) return null;
  return `${nums[0]}.${nums[1]}.${nums[2]}.0/24`;
}

export function TailscaleTab({ onToast }: { onToast: (msg: string) => void }) {
  const queryClient = useQueryClient();
  const tsQuery = useQuery({ queryKey: ["services-tailscale"], queryFn: routerApi.getTailscale });
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const liveLanIp = statusQuery.data?.lan_ip ?? bootstrapQuery.data?.status.lan_ip ?? null;
  const liveUsbIp = statusQuery.data?.usb_ip ?? bootstrapQuery.data?.status.usb_ip ?? null;
  const lanSubnet = deriveLanSlash24(liveLanIp);
  const usbSubnet = deriveLanSlash24(liveUsbIp);

  const dirtyRef = useRef(false);
  const [enabled, setEnabled] = useState(true);
  const [subnetRoute, setSubnetRoute] = useState(false);
  const [extraRoutes, setExtraRoutes] = useState("");
  const [exitNodeEnabled, setExitNodeEnabled] = useState(false);
  const [exitNodeId, setExitNodeId] = useState<string | null>(null);
  const [ipv6Protection, setIpv6Protection] = useState(true);
  const [serverMode, setServerMode] = useState<"cloud" | "custom">("cloud");
  const [loginServerUrl, setLoginServerUrl] = useState("");
  const [serverError, setServerError] = useState<string | null>(null);
  const [loginSession, setLoginSession] = useState<TailscaleLoginResponse | null>(null);
  const [authDismissed, setAuthDismissed] = useState(false);

  useEffect(() => {
    const ts = tsQuery.data;
    if (!ts || dirtyRef.current) return;
    setEnabled(ts.enabled);
    setSubnetRoute(lanSubnet ? ts.advertise_routes.includes(lanSubnet) : false);
    setExtraRoutes(
      (lanSubnet ? ts.advertise_routes.filter((r) => r !== lanSubnet) : ts.advertise_routes).join(", "),
    );
    setExitNodeEnabled(ts.exit_node_enabled);
    setExitNodeId(ts.exit_node_id ?? null);
    setIpv6Protection(ts.ipv6_leak_protection);
    setServerMode(ts.login_server ? "custom" : "cloud");
    setLoginServerUrl(ts.login_server ?? "");
    setServerError(null);
  }, [tsQuery.data, lanSubnet]);

  const applyUpdate = (next: TailscaleStatus, msg: string) => {
    queryClient.setQueryData(["services-tailscale"], next);
    void queryClient.invalidateQueries({ queryKey: ["status"] });
    onToast(msg);
  };

  const saveMut = useApiMutation({
    mutationFn: routerApi.updateTailscale,
    onSuccess: (u) => {
      dirtyRef.current = false;
      applyUpdate(u, "Tailscale configuration saved.");
    },
    onToast,
    errorFallback: "Failed to save Tailscale settings.",
  });
  const powerMut = useApiMutation({
    mutationFn: (up: boolean) => (up ? routerApi.tailscaleUp() : routerApi.tailscaleDown()),
    onSuccess: (u, up) => applyUpdate(u, up ? "Tailscale connected." : "Tailscale disconnected."),
    onToast,
    errorFallback: "Failed to change Tailscale state.",
  });
  const loginMut = useApiMutation({
    mutationFn: routerApi.tailscaleLogin,
    invalidate: [["services-tailscale"]],
    onSuccess: (res) => {
      setLoginSession(res);
      setAuthDismissed(false);
      onToast("Tailscale sign-in link ready.");
    },
    onToast,
    errorFallback: "Failed to request Tailscale login URL.",
  });

  const data = tsQuery.data;
  const authUrl = !authDismissed ? (loginSession?.auth_url ?? data?.auth_url ?? null) : null;
  const collectRoutes = () => {
    const custom = extraRoutes
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    return subnetRoute && lanSubnet ? [lanSubnet, ...custom] : custom;
  };
  const checkServer = () => {
    if (serverMode !== "custom") {
      setServerError(null);
      return "";
    }
    const err = validateServerUrl(loginServerUrl);
    if (err) {
      setServerError(err);
      return null;
    }
    setServerError(null);
    return loginServerUrl.trim().replace(/\/+$/, "");
  };

  const handleSave = (e: FormEvent) => {
    e.preventDefault();
    const server = checkServer();
    if (server === null) return;
    saveMut.mutate({
      enabled,
      exit_node_enabled: exitNodeEnabled,
      exit_node_id: exitNodeEnabled ? exitNodeId : null,
      advertise_routes: collectRoutes(),
      ipv6_leak_protection: ipv6Protection,
      login_server: server,
    });
  };

  return (
    <QueryState
      isPending={tsQuery.isPending}
      isError={tsQuery.isError}
      hasData={Boolean(data)}
      loadingLabel="Loading Tailscale mesh status…"
      errorLabel="Unable to load Tailscale configuration."
      onRetry={() => void tsQuery.refetch()}
    >
      <div className="space-y-5">
        <TailscaleStatusCard
          data={data}
          loginSession={loginSession}
          authUrl={authUrl}
          powerPending={powerMut.isPending}
          onTogglePower={(checked) => powerMut.mutate(checked)}
          onDismissAuth={() => setAuthDismissed(true)}
          onToast={onToast}
        />

        <div className="grid grid-cols-1 items-stretch gap-5 lg:grid-cols-2">
          <TailscaleExitNodeCard
            peers={data?.peers ?? []}
            exitNodeEnabled={exitNodeEnabled}
            exitNodeId={exitNodeId}
            running={data?.running ?? false}
            disabled={saveMut.isPending}
            onSelectExitNode={(nextId) => {
              setExitNodeEnabled(Boolean(nextId));
              setExitNodeId(nextId);
              saveMut.mutate({
                enabled: data?.enabled ?? enabled,
                exit_node_enabled: Boolean(nextId),
                exit_node_id: nextId,
                advertise_routes: data?.advertise_routes ?? collectRoutes(),
                ipv6_leak_protection: data?.ipv6_leak_protection ?? ipv6Protection,
                login_server: data?.login_server ?? "",
              });
            }}
          />

          <TailscaleConfigCard
            enabled={enabled}
            subnetRoute={subnetRoute}
            lanSubnet={lanSubnet}
            usbSubnet={usbSubnet}
            ipv6Protection={ipv6Protection}
            serverMode={serverMode}
            loginServerUrl={loginServerUrl}
            serverError={serverError}
            extraRoutes={extraRoutes}
            tetherOffloadDisabled={data?.tether_offload_disabled}
            loginPending={loginMut.isPending}
            savePending={saveMut.isPending}
            onEnabledChange={(val) => {
              dirtyRef.current = true;
              setEnabled(val);
            }}
            onSubnetRouteChange={(val) => {
              dirtyRef.current = true;
              setSubnetRoute(val);
            }}
            onIpv6ProtectionChange={(val) => {
              dirtyRef.current = true;
              setIpv6Protection(val);
            }}
            onServerModeChange={(mode) => {
              dirtyRef.current = true;
              setServerMode(mode);
              setServerError(null);
            }}
            onLoginServerUrlChange={(val) => {
              dirtyRef.current = true;
              setLoginServerUrl(val);
              if (serverError) setServerError(null);
            }}
            onExtraRoutesChange={(val) => {
              dirtyRef.current = true;
              setExtraRoutes(val);
            }}
            onRequestLogin={() => {
              const server = checkServer();
              if (server !== null) loginMut.mutate({ login_server: server });
            }}
            onSave={handleSave}
          />
        </div>

        <TailscaleDevicesCard peers={data?.peers ?? []} running={data?.running ?? false} onToast={onToast} />
      </div>
    </QueryState>
  );
}
