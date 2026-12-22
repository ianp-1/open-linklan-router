import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Pause, Play, Search } from "lucide-react";
import { useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { ClientsResponse, UpdateClientRequest, VpnPolicyTarget } from "@/api/types";
import { ClientDetailPanel } from "@/components/clients/ClientDetailPanel";
import {
  ClientDeviceIcon as ClientIcon,
  formatClientIdentitySubtitle,
} from "@/components/clients/ClientDeviceIcon";
import { formatConnectionLabel, QueryState, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";

function readSelectedClientFromUrl(): string | null {
  return typeof window === "undefined" ? null : new URLSearchParams(window.location.search).get("client");
}

function patchClientCache(prev: ClientsResponse | undefined, updated: ClientsResponse["clients"][number]) {
  if (!prev) return prev;
  const clients = prev.clients.map((c) => (c.id === updated.id ? updated : c));
  return {
    total_count: clients.length,
    blocked_count: clients.filter((c) => c.blocked).length,
    clients,
  };
}

export function ConnectedTab({
  clientsData,
  onToast,
}: {
  clientsData?: ClientsResponse;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const [filter, setFilter] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(readSelectedClientFromUrl);

  const fallbackQuery = useQuery({
    queryKey: ["clients"],
    queryFn: routerApi.getClients,
    enabled: !clientsData,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const vpnQuery = useQuery({
    queryKey: ["vpn"],
    queryFn: routerApi.getVpn,
    staleTime: 30_000,
  });
  const data = clientsData ?? fallbackQuery.data;
  const rows = data?.clients ?? [];
  const clientPolicies = vpnQuery.data?.client_policies ?? [];

  useEffect(() => {
    const paramId = readSelectedClientFromUrl();
    if (paramId && rows.some((c) => c.id === paramId)) setSelectedId(paramId);
  }, [rows]);

  const blockMut = useApiMutation({
    mutationFn: ({ id, blocked }: { id: string; blocked: boolean }) =>
      routerApi.setClientBlocked(id, blocked),
    onSuccess: (updated) => {
      queryClient.setQueryData<ClientsResponse>(["clients"], (prev) => patchClientCache(prev, updated));
      onToast(updated.blocked ? `${updated.name} paused.` : `${updated.name} resumed.`);
    },
    onToast,
    errorFallback: "Failed to update client firewall state.",
  });

  const updateMut = useApiMutation({
    mutationFn: ({ id, body }: { id: string; body: UpdateClientRequest }) => routerApi.updateClient(id, body),
    onSuccess: (updated) => {
      queryClient.setQueryData<ClientsResponse>(["clients"], (prev) => patchClientCache(prev, updated));
      onToast(updated.custom_name ? `Updated ${updated.name}.` : `Reset ${updated.name} to auto identity.`);
    },
    onToast,
    errorFallback: "Failed to update client name or icon.",
  });

  const vpnPolicyMut = useApiMutation({
    mutationFn: ({ id, ip, policy }: { id: string; ip: string; policy: VpnPolicyTarget }) =>
      routerApi.setClientVpnPolicy({ client_id: id, ip, policy }),
    invalidate: [["vpn"], ["diagnostics-net"]],
    onSuccess: (entry) => onToast(`VPN routing policy updated to ${entry.policy}.`),
    onToast,
    errorFallback: "Failed to update client VPN policy.",
  });

  const q = filter.trim().toLowerCase();
  const filtered = rows.filter((c) => {
    if (!q) return true;
    return (
      c.name.toLowerCase().includes(q) ||
      (c.hostname?.toLowerCase().includes(q) ?? false) ||
      (c.vendor?.toLowerCase().includes(q) ?? false) ||
      (c.model?.toLowerCase().includes(q) ?? false) ||
      c.ip.includes(q) ||
      c.mac_masked.toLowerCase().includes(q)
    );
  });
  const selectedClient = rows.find((c) => c.id === selectedId) ?? null;

  return (
    <div
      className={cn(
        "grid grid-cols-1 gap-5",
        selectedClient && "@4xl:grid-cols-[minmax(0,1.4fr)_minmax(300px,1fr)] @4xl:items-start",
      )}
    >
      <Card>
        <CardHeader className="flex-col items-stretch gap-3 sm:flex-row sm:items-center">
          <div>
            <CardTitle>Connected Clients</CardTitle>
            <p className="mt-1 text-[0.8125rem] text-muted-foreground tabular-nums">
              {data?.total_count ?? 0} total · {data?.blocked_count ?? 0} paused
            </p>
          </div>
          <div className="relative w-full sm:w-64">
            <Search
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
              strokeWidth={1.75}
              aria-hidden="true"
            />
            <Input
              type="search"
              enterKeyHint="search"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder="Filter by name, vendor, or IP"
              aria-label="Filter connected clients"
              className="pl-9"
            />
          </div>
        </CardHeader>

        <CardContent className="divide-y divide-border">
          <QueryState
            isPending={!clientsData && fallbackQuery.isPending}
            isError={!clientsData && fallbackQuery.isError}
            hasData={Boolean(data)}
            loadingLabel="Loading connected clients…"
            errorLabel="Unable to load connected clients."
            onRetry={() => void fallbackQuery.refetch()}
          >
            {rows.length === 0 ? (
              <p className="py-6 text-sm text-muted-foreground">
                No devices currently tethered over USB RNDIS or connected to Wi-Fi SoftAP.
              </p>
            ) : filtered.length === 0 ? (
              <div className="flex flex-wrap items-center justify-between gap-3 py-6 text-sm">
                <span className="text-muted-foreground">No clients match "{filter.trim()}".</span>
                <Button type="button" variant="outline" onClick={() => setFilter("")}>
                  Clear Filter
                </Button>
              </div>
            ) : (
              filtered.map((client) => {
                const isSelected = selectedClient?.id === client.id;
                const fmtRate = (v: number | null) =>
                  v === null ? "--" : `${(client.blocked ? 0 : v).toFixed(1)} Mbps`;
                const identitySub = formatClientIdentitySubtitle(client);
                const busy = blockMut.isPending && blockMut.variables?.id === client.id;
                return (
                  <div
                    key={client.id}
                    className={cn(
                      "flex flex-col gap-3 py-3.5 sm:flex-row sm:items-center sm:justify-between",
                      isSelected && "-mx-2 rounded-lg bg-muted/35 px-2",
                    )}
                  >
                    <button
                      type="button"
                      aria-pressed={isSelected}
                      onClick={() => setSelectedId(isSelected ? null : client.id)}
                      className="flex min-h-11 min-w-0 flex-1 items-center gap-3 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <ClientIcon category={client.category} icon={client.icon} blocked={client.blocked} />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="truncate text-sm font-medium text-foreground">{client.name}</span>
                          <StatusBadge
                            tone={client.blocked ? "warn" : "good"}
                            label={client.blocked ? "Paused" : "Active"}
                          />
                        </div>
                        <div className="mt-0.5 flex flex-wrap gap-x-3 gap-y-0.5 text-[0.8125rem] text-muted-foreground tabular-nums">
                          {identitySub && <span>{identitySub}</span>}
                          <span>{formatConnectionLabel(client.connection)}</span>
                          <span className="tabular-mono">{client.ip}</span>
                          <span>
                            RSSI {client.signal_dbm === null ? "--" : `${client.signal_dbm.toFixed(0)} dBm`}
                          </span>
                        </div>
                      </div>
                    </button>

                    <div className="flex items-center justify-between gap-4 sm:justify-end">
                      <div
                        className="text-right text-[0.8125rem] leading-snug font-medium tabular-nums"
                        aria-live="off"
                      >
                        <div className="text-chart-dl-text">↓ {fmtRate(client.rx_mbps)}</div>
                        <div className="text-chart-ul-text">↑ {fmtRate(client.tx_mbps)}</div>
                        <div className="font-normal text-muted-foreground">
                          {formatBytes(client.rx_bytes + client.tx_bytes)}
                        </div>
                      </div>
                      <Button
                        type="button"
                        variant="outline"
                        disabled={blockMut.isPending}
                        onClick={() => blockMut.mutate({ id: client.id, blocked: !client.blocked })}
                        className="gap-1.5 px-3"
                      >
                        {busy ? (
                          <span>{client.blocked ? "Resuming…" : "Pausing…"}</span>
                        ) : client.blocked ? (
                          <>
                            <Play className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                            <span>Resume</span>
                          </>
                        ) : (
                          <>
                            <Pause className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                            <span>Pause</span>
                          </>
                        )}
                      </Button>
                    </div>
                  </div>
                );
              })
            )}
          </QueryState>
        </CardContent>
      </Card>

      {selectedClient && (
        <ClientDetailPanel
          key={selectedClient.id}
          client={selectedClient}
          vpnPolicy={
            clientPolicies.find((p) => p.client_id === selectedClient.id || p.ip === selectedClient.ip)
              ?.policy ?? "default"
          }
          isBlocking={blockMut.isPending && blockMut.variables?.id === selectedClient.id}
          isUpdating={updateMut.isPending && updateMut.variables?.id === selectedClient.id}
          isUpdatingVpnPolicy={vpnPolicyMut.isPending && vpnPolicyMut.variables?.id === selectedClient.id}
          onClose={() => setSelectedId(null)}
          onToggleBlock={() => blockMut.mutate({ id: selectedClient.id, blocked: !selectedClient.blocked })}
          onUpdate={async (body) => {
            await updateMut.mutateAsync({ id: selectedClient.id, body });
          }}
          onChangeVpnPolicy={(policy) =>
            vpnPolicyMut.mutate({ id: selectedClient.id, ip: selectedClient.ip, policy })
          }
        />
      )}
    </div>
  );
}
