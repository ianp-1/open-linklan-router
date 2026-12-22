import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Lock, Play, Square } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { WireGuardConfigStatus, WireGuardUpdateRequest } from "@/api/types";
import { Field, FormError, SwitchRow } from "@/components/form-primitives";
import { WireGuardPolicyRoutes } from "@/components/services/WireGuardPolicyRoutes";
import { WireGuardProfilesSection } from "@/components/services/WireGuardProfilesSection";
import { QueryState, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { splitList } from "@/lib/format";

function statusMeta(wg?: WireGuardConfigStatus): {
  tone: "good" | "warn" | "bad" | "neutral";
  label: string;
} {
  if (!wg) return { tone: "neutral", label: "Unknown" };
  if (wg.status.last_error) return { tone: "bad", label: "Error" };
  if (wg.status.connected) return { tone: "good", label: "Connected" };
  if (wg.status.running) return { tone: "warn", label: "Running" };
  return { tone: "neutral", label: "Stopped" };
}

export function WireGuardPanel({ onToast }: { onToast: (msg: string) => void }) {
  const queryClient = useQueryClient();
  const wgQuery = useQuery({ queryKey: ["vpn-wireguard"], queryFn: routerApi.getWireGuard });
  const vpnQuery = useQuery({ queryKey: ["vpn"], queryFn: routerApi.getVpn });
  const clientsQuery = useQuery({ queryKey: ["clients"], queryFn: routerApi.getClients });

  const [d, setD] = useState({
    enabled: false,
    autoStart: false,
    endpoint: "",
    interfaceAddress: "",
    peerPublicKey: "",
    privateKey: "",
    presharedKey: "",
    allowedIps: "",
    mtu: "",
    keepalive: "",
  });
  const [formError, setFormError] = useState<string | null>(null);
  const patch = (next: Partial<typeof d>) => setD((p) => ({ ...p, ...next }));

  useEffect(() => {
    const wg = wgQuery.data;
    if (!wg) return;
    setD((p) => ({
      ...p,
      enabled: wg.enabled,
      autoStart: wg.auto_start,
      endpoint: wg.endpoint,
      interfaceAddress: wg.interface_address,
      peerPublicKey: wg.peer_public_key,
      allowedIps: wg.allowed_ips.join(", "),
      mtu: wg.mtu == null ? "" : String(wg.mtu),
      keepalive: wg.persistent_keepalive == null ? "" : String(wg.persistent_keepalive),
    }));
    setFormError(null);
  }, [wgQuery.data]);

  const applyWg = (next: WireGuardConfigStatus, msg: string) => {
    queryClient.setQueryData(["vpn-wireguard"], next);
    void queryClient.invalidateQueries({ queryKey: ["vpn"] });
    void queryClient.invalidateQueries({ queryKey: ["status"] });
    onToast(msg);
  };

  const saveMut = useApiMutation({
    mutationFn: routerApi.updateWireGuard,
    onSuccess: (next) => {
      patch({ privateKey: "", presharedKey: "" });
      applyWg(next, "WireGuard configuration saved.");
    },
    onToast,
    errorFallback: "Failed to save WireGuard configuration.",
  });
  const powerMut = useApiMutation({
    mutationFn: (up: boolean) => (up ? routerApi.wireGuardUp() : routerApi.wireGuardDown()),
    onSuccess: (next, up) => applyWg(next, up ? "WireGuard tunnel started." : "WireGuard tunnel stopped."),
    onToast,
    errorFallback: "Failed to change WireGuard tunnel state.",
  });
  const addRouteMut = useApiMutation({
    mutationFn: routerApi.setClientVpnRoute,
    invalidate: [["vpn"], ["diagnostics-net"]],
    onSuccess: () => onToast("Client VPN route saved."),
    onToast,
    errorFallback: "Failed to save client VPN route.",
  });
  const deleteRouteMut = useApiMutation({
    mutationFn: (ip: string) => routerApi.deleteClientVpnRoute({ ip }),
    invalidate: [["vpn"], ["diagnostics-net"]],
    onSuccess: () => onToast("Client VPN route removed."),
    onToast,
    errorFallback: "Failed to remove client VPN route.",
  });
  const killSwitchMut = useApiMutation({
    mutationFn: (nextEnabled: boolean) => routerApi.setVpnKillSwitch({ enabled: nextEnabled }),
    cacheKey: ["vpn"],
    invalidate: [["vpn-wireguard"], ["vpn-wireguard-profiles"], ["diagnostics-net"]],
    onSuccess: (_res, nextEnabled) =>
      onToast(nextEnabled ? "VPN Kill Switch enabled." : "VPN Kill Switch disabled."),
    onToast,
    errorFallback: "Failed to toggle VPN Kill Switch.",
  });
  const clientPolicyMut = useApiMutation({
    mutationFn: routerApi.setClientVpnPolicy,
    invalidate: [["vpn"], ["diagnostics-net"]],
    onSuccess: (entry) => onToast(`Client VPN policy set to ${entry.policy}.`),
    onToast,
    errorFallback: "Failed to update client VPN policy.",
  });

  const wg = wgQuery.data;
  const routes = vpnQuery.data?.client_routes ?? [];
  const clientPolicies = vpnQuery.data?.client_policies ?? [];
  const killSwitchOn = Boolean(vpnQuery.data?.kill_switch ?? wg?.kill_switch);
  const clients = clientsQuery.data?.clients ?? [];
  const badge = statusMeta(wg);

  const submitWireGuard = () => {
    const parsedAllowed = splitList(d.allowedIps, /,/);
    if (!d.endpoint.trim() || !d.interfaceAddress.trim() || !d.peerPublicKey.trim()) {
      return setFormError("Endpoint, interface address, and peer public key are required.");
    }
    if (parsedAllowed.length === 0) return setFormError("Enter at least one allowed CIDR.");
    if (!d.privateKey.trim() && !wg?.private_key_configured) {
      return setFormError("Enter a private key for initial WireGuard setup.");
    }
    let parsedMtu: number | null = null;
    if (d.mtu.trim()) {
      parsedMtu = Number(d.mtu.trim());
      if (!Number.isInteger(parsedMtu) || parsedMtu < 1280 || parsedMtu > 9000) {
        return setFormError("MTU must be a whole number between 1280 and 9000.");
      }
    }
    let parsedKeepalive: number | null = null;
    if (d.keepalive.trim()) {
      parsedKeepalive = Number(d.keepalive.trim());
      if (!Number.isInteger(parsedKeepalive) || parsedKeepalive < 0 || parsedKeepalive > 65535) {
        return setFormError("Persistent keepalive must be between 0 and 65535 seconds.");
      }
    }
    const payload: WireGuardUpdateRequest = {
      enabled: d.enabled,
      auto_start: d.autoStart,
      endpoint: d.endpoint.trim(),
      interface_address: d.interfaceAddress.trim(),
      peer_public_key: d.peerPublicKey.trim(),
      allowed_ips: parsedAllowed,
      mtu: parsedMtu,
      persistent_keepalive: parsedKeepalive,
      ...(d.privateKey.trim() ? { private_key: d.privateKey.trim() } : {}),
      ...(d.presharedKey.trim() ? { preshared_key: d.presharedKey.trim() } : {}),
    };
    setFormError(null);
    saveMut.mutate(payload);
  };

  const handleSave = (e: FormEvent) => {
    e.preventDefault();
    submitWireGuard();
  };

  return (
    <SectionCard
      icon={Lock}
      title={
        <span className="inline-flex flex-wrap items-center gap-2">
          <span>WireGuard Tunnel</span>
          <StatusBadge tone={badge.tone} label={badge.label} />
          {killSwitchOn && <StatusBadge tone="warn" label="Kill Switch" />}
        </span>
      }
      hintLabel="WireGuard Tunnel"
      hint="Optional point-to-point VPN tunnel. Import a profile or expand below to configure."
      headerRight={
        wg?.private_key_configured ? (
          <>
            <Button
              type="button"
              disabled={powerMut.isPending || wg.status.running}
              onClick={() => powerMut.mutate(true)}
            >
              <Play className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>Up</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={powerMut.isPending || !wg.status.running}
              onClick={() => powerMut.mutate(false)}
            >
              <Square className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>Down</span>
            </Button>
          </>
        ) : undefined
      }
      contentClassName="space-y-3"
    >
      <QueryState
        isPending={wgQuery.isPending}
        isError={wgQuery.isError}
        hasData={Boolean(wg)}
        loadingLabel="Loading WireGuard status…"
        errorLabel="Unable to load WireGuard configuration."
        onRetry={() => void wgQuery.refetch()}
      >
        {wg?.status.last_error && (
          <div
            role="alert"
            className="rounded-lg bg-status-bad-soft px-3.5 py-2.5 text-[0.8125rem] font-medium text-status-bad"
          >
            {wg.status.last_error}
          </div>
        )}

        <SwitchRow
          id="vpn-kill-switch"
          label="VPN Kill Switch"
          hint="Blocks direct LAN-to-WAN forwarding whenever the active VPN tunnel drops."
          checked={killSwitchOn}
          disabled={killSwitchMut.isPending}
          onCheckedChange={(next) => killSwitchMut.mutate(next)}
          className="border-y border-border"
        />

        <WireGuardProfilesSection onToast={onToast} />

        <TechnicalDisclosure
          key={wg ? "wg-loaded" : "wg-pending"}
          title="Configure WireGuard Tunnel"
          summary={wg?.private_key_configured ? wg.status.tunnel_iface || "Configured" : "Not configured"}
          defaultOpen={false}
          className="border-t-0 pt-0"
        >
          <div className="space-y-4">
            <dl className="grid grid-cols-2 gap-4 text-[0.8125rem]">
              <div>
                <dt className="text-muted-foreground">Interface</dt>
                <dd className="mt-1 font-medium text-foreground tabular-mono">
                  {wg?.status.tunnel_iface ?? "--"}
                </dd>
              </div>
              <div>
                <dt className="text-muted-foreground">Private Key</dt>
                <dd className="mt-1">
                  <StatusBadge
                    tone={wg?.private_key_configured ? "good" : "warn"}
                    label={wg?.private_key_configured ? "Configured" : "Not Set"}
                  />
                </dd>
              </div>
            </dl>

            <form onSubmit={handleSave} className="space-y-4">
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Field id="wg-endpoint" label="Endpoint">
                  <Input
                    id="wg-endpoint"
                    value={d.endpoint}
                    onChange={(e) => patch({ endpoint: e.target.value })}
                    placeholder="198.51.100.10:51820"
                    spellCheck={false}
                    autoCapitalize="none"
                    className="tabular-mono"
                  />
                </Field>
                <Field id="wg-address" label="Interface Address">
                  <Input
                    id="wg-address"
                    value={d.interfaceAddress}
                    onChange={(e) => patch({ interfaceAddress: e.target.value })}
                    placeholder="10.66.66.2/32"
                    spellCheck={false}
                    autoCapitalize="none"
                    className="tabular-mono"
                  />
                </Field>
                <Field id="wg-peer-pubkey" label="Peer Public Key" className="sm:col-span-2">
                  <Input
                    id="wg-peer-pubkey"
                    value={d.peerPublicKey}
                    onChange={(e) => patch({ peerPublicKey: e.target.value })}
                    placeholder="Base64 peer public key"
                    spellCheck={false}
                    autoCapitalize="none"
                    className="tabular-mono"
                  />
                </Field>
                <Field id="wg-private-key" label="Private Key (Write-Only)" className="sm:col-span-2">
                  <Input
                    id="wg-private-key"
                    type="password"
                    autoComplete="new-password"
                    value={d.privateKey}
                    onChange={(e) => patch({ privateKey: e.target.value })}
                    placeholder={
                      wg?.private_key_configured ? "Leave blank to keep existing key" : "Enter private key"
                    }
                  />
                </Field>
              </div>
              <div className="divide-y divide-border border-y border-border">
                <SwitchRow
                  id="wg-enabled"
                  label="Enable WireGuard Backend"
                  hint="Registers this tunnel with the router policy routing plane."
                  checked={d.enabled}
                  onCheckedChange={(enabled) => patch({ enabled })}
                />
                <SwitchRow
                  id="wg-autostart"
                  label="Auto-Start WireGuard"
                  hint="Brings up wg0 automatically after router startup."
                  checked={d.autoStart}
                  onCheckedChange={(autoStart) => patch({ autoStart })}
                />
              </div>
              <FormError message={formError} />
              <div className="flex justify-end">
                <Button type="submit" disabled={saveMut.isPending} className="w-full sm:w-auto">
                  {saveMut.isPending ? "Saving…" : "Save WireGuard"}
                </Button>
              </div>
            </form>
          </div>
        </TechnicalDisclosure>
      </QueryState>

      <TechnicalDisclosure
        key={vpnQuery.data ? "routes-loaded" : "routes-pending"}
        title="Advanced Tunnel & Policy Routes"
        summary={routes.length === 0 ? "None" : `${routes.length} route${routes.length === 1 ? "" : "s"}`}
        defaultOpen={false}
      >
        <div className="space-y-5">
          {wg && (
            <div className="space-y-4">
              <dl className="grid grid-cols-2 gap-4 text-[0.8125rem]">
                <div>
                  <dt className="text-muted-foreground">Bypass Rule</dt>
                  <dd className="mt-1 font-medium text-foreground tabular-mono">{`${wg.status.bypass_pref} · ${wg.status.bypass_fwmark}`}</dd>
                </div>
                <div>
                  <dt className="text-muted-foreground">Preshared Key</dt>
                  <dd className="mt-1">
                    <StatusBadge
                      tone={wg.preshared_key_configured ? "good" : "neutral"}
                      label={wg.preshared_key_configured ? "Configured" : "Optional"}
                    />
                  </dd>
                </div>
              </dl>
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Field
                  id="wg-preshared-key"
                  label="Preshared Key (Optional, Write-Only)"
                  className="sm:col-span-2"
                >
                  <Input
                    id="wg-preshared-key"
                    type="password"
                    autoComplete="new-password"
                    value={d.presharedKey}
                    onChange={(e) => patch({ presharedKey: e.target.value })}
                    placeholder={
                      wg.preshared_key_configured ? "Leave blank to keep existing key" : "Optional key"
                    }
                  />
                </Field>
                <Field id="wg-allowed-ips" label="Allowed IPs" className="sm:col-span-2">
                  <Input
                    id="wg-allowed-ips"
                    value={d.allowedIps}
                    onChange={(e) => patch({ allowedIps: e.target.value })}
                    placeholder="0.0.0.0/0, ::/0"
                    spellCheck={false}
                    autoCapitalize="none"
                    className="tabular-mono"
                  />
                </Field>
                <Field id="wg-mtu" label="MTU">
                  <Input
                    id="wg-mtu"
                    type="number"
                    inputMode="numeric"
                    value={d.mtu}
                    onChange={(e) => patch({ mtu: e.target.value })}
                    placeholder="1420"
                    className="tabular-nums"
                  />
                </Field>
                <Field id="wg-keepalive" label="Persistent Keepalive (s)">
                  <Input
                    id="wg-keepalive"
                    type="number"
                    inputMode="numeric"
                    value={d.keepalive}
                    onChange={(e) => patch({ keepalive: e.target.value })}
                    placeholder="25"
                    className="tabular-nums"
                  />
                </Field>
              </div>
              <FormError message={formError} />
              <div className="flex justify-end">
                <Button
                  type="button"
                  variant="outline"
                  disabled={saveMut.isPending}
                  onClick={submitWireGuard}
                  className="w-full sm:w-auto"
                >
                  {saveMut.isPending ? "Saving…" : "Save Tunnel Options"}
                </Button>
              </div>
            </div>
          )}
          <WireGuardPolicyRoutes
            clients={clients}
            clientPolicies={clientPolicies}
            routes={routes}
            isRoutesError={vpnQuery.isError}
            hasVpnData={Boolean(vpnQuery.data)}
            isUpdatingPolicy={clientPolicyMut.isPending}
            isAddingRoute={addRouteMut.isPending}
            isDeletingRoute={deleteRouteMut.isPending}
            onRetryRoutes={() => void vpnQuery.refetch()}
            onChangeClientPolicy={(body) => clientPolicyMut.mutate(body)}
            onAddRoute={(body) => addRouteMut.mutate(body)}
            onDeleteRoute={(ip) => deleteRouteMut.mutate(ip)}
          />
        </div>
      </TechnicalDisclosure>
    </SectionCard>
  );
}
