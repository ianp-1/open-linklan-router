import { skipToken, useQuery } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { type FormEvent, useState } from "react";
import type {
  BootstrapSnapshot,
  ClientVpnPolicyEntry,
  ConnectedClient,
  RouterStatus,
  VpnListResponse,
  VpnPolicyTarget,
} from "@/api/types";
import { deriveIpv4HostPlaceholder } from "@/components/services/netFirewallHelpers";
import { QueryState } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";

const VPN_POLICY_OPTIONS: ReadonlyArray<{ value: VpnPolicyTarget; label: string }> = [
  { value: "default", label: "Default" },
  { value: "wireguard", label: "WireGuard" },
  { value: "tailscale", label: "Tailscale" },
  { value: "direct", label: "Direct WAN" },
];

export function WireGuardPolicyRoutes({
  clients,
  clientPolicies,
  routes,
  isRoutesError,
  hasVpnData,
  isUpdatingPolicy,
  isAddingRoute,
  isDeletingRoute,
  onRetryRoutes,
  onChangeClientPolicy,
  onAddRoute,
  onDeleteRoute,
}: {
  clients: ConnectedClient[];
  clientPolicies: ClientVpnPolicyEntry[];
  routes: VpnListResponse["client_routes"];
  isRoutesError: boolean;
  hasVpnData: boolean;
  isUpdatingPolicy: boolean;
  isAddingRoute: boolean;
  isDeletingRoute: boolean;
  onRetryRoutes: () => void;
  onChangeClientPolicy: (body: { client_id: string; ip: string; policy: VpnPolicyTarget }) => void;
  onAddRoute: (body: { ip: string; table: string }) => void;
  onDeleteRoute: (ip: string) => void;
}) {
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const liveLanIp = statusQuery.data?.lan_ip ?? bootstrapQuery.data?.status.lan_ip ?? null;
  const clientIpPlaceholder = clients[0]?.ip ?? deriveIpv4HostPlaceholder(liveLanIp, 20, "198.51.100.20");

  const [routeIp, setRouteIp] = useState("");
  const [routeTable, setRouteTable] = useState("");
  const [routeError, setRouteError] = useState<string | null>(null);

  const handleAddRoute = (e: FormEvent) => {
    e.preventDefault();
    if (!routeIp.trim() || !routeTable.trim()) {
      setRouteError("Enter both a client IP address and routing table.");
      return;
    }
    setRouteError(null);
    onAddRoute({ ip: routeIp.trim(), table: routeTable.trim() });
    setRouteIp("");
  };

  return (
    <>
      <div className="space-y-3 border-t border-border pt-4">
        <h3 className="text-sm font-semibold text-foreground">Per-Client VPN Split-Tunnel Policies</h3>
        {clients.length === 0 ? (
          <p className="text-[0.8125rem] text-muted-foreground">
            No connected clients available. You can also set policies from each device in Clients.
          </p>
        ) : (
          <div className="divide-y divide-border border-y border-border">
            {clients.map((client) => {
              const currentPolicy: VpnPolicyTarget =
                clientPolicies.find((p) => p.client_id === client.id || p.ip === client.ip)?.policy ??
                "default";
              return (
                <div
                  key={client.id}
                  className="flex flex-wrap items-center justify-between gap-3 py-2.5 text-[0.8125rem]"
                >
                  <div className="min-w-0">
                    <div className="font-medium text-foreground">{client.name}</div>
                    <div className="text-muted-foreground tabular-mono">{client.ip}</div>
                  </div>
                  <Select
                    aria-label={`VPN policy for ${client.name}`}
                    value={currentPolicy}
                    disabled={isUpdatingPolicy}
                    onChange={(e) =>
                      onChangeClientPolicy({
                        client_id: client.id,
                        ip: client.ip,
                        policy: e.target.value as VpnPolicyTarget,
                      })
                    }
                    className="w-40"
                  >
                    {VPN_POLICY_OPTIONS.map((opt) => (
                      <option key={opt.value} value={opt.value}>
                        {opt.label}
                      </option>
                    ))}
                  </Select>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <div className="space-y-3 border-t border-border pt-4">
        <h3 className="text-sm font-semibold text-foreground">Per-Client VPN Policy Routes</h3>
        <QueryState
          isError={isRoutesError}
          hasData={hasVpnData}
          errorLabel="Unable to load client VPN routes."
          onRetry={onRetryRoutes}
        >
          {routes.length === 0 ? (
            <p className="text-[0.8125rem] text-muted-foreground">
              No per-client VPN policy routes configured.
            </p>
          ) : (
            <Table className="text-[0.8125rem]">
              <TableHeader>
                <TableRow>
                  <TableHead>Client IP</TableHead>
                  <TableHead>Route Table</TableHead>
                  <TableHead>Pref</TableHead>
                  <TableHead className="text-right">Action</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {routes.map((route) => (
                  <TableRow key={`${route.ip}-${route.table}`}>
                    <TableCell className="tabular-mono">{route.ip}</TableCell>
                    <TableCell className="tabular-mono">{route.table}</TableCell>
                    <TableCell className="tabular-nums">{route.pref}</TableCell>
                    <TableCell className="text-right">
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        disabled={isDeletingRoute}
                        aria-label={`Remove VPN route for ${route.ip}`}
                        onClick={() => onDeleteRoute(route.ip)}
                        className="text-status-bad hover:bg-status-bad-soft"
                      >
                        <Trash2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        <span>Remove</span>
                      </Button>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </QueryState>

        <form onSubmit={handleAddRoute} className="grid grid-cols-1 gap-3 pt-1 sm:grid-cols-[1fr_140px_auto]">
          <Input
            aria-label="Client IP for VPN route"
            value={routeIp}
            onChange={(e) => {
              setRouteIp(e.target.value);
              if (routeError) setRouteError(null);
            }}
            placeholder={clientIpPlaceholder}
            spellCheck={false}
            className="tabular-mono"
          />
          <Input
            aria-label="Routing table ID"
            value={routeTable}
            onChange={(e) => setRouteTable(e.target.value)}
            placeholder="Table ID or name"
            spellCheck={false}
            className="tabular-mono"
          />
          <Button type="submit" variant="outline" disabled={isAddingRoute}>
            <Plus className="size-4" strokeWidth={1.75} aria-hidden="true" />
            <span>Add Route</span>
          </Button>
        </form>
        {routeError && (
          <p role="alert" className="text-[0.8125rem] text-status-bad">
            {routeError}
          </p>
        )}
      </div>
    </>
  );
}
