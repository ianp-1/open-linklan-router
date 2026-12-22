import { useQuery } from "@tanstack/react-query";
import { Network, RefreshCw } from "lucide-react";
import { routerApi } from "@/api/client";
import type { DnsOwner } from "@/api/types";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { formatTimeShort } from "@/lib/sse";

function formatDnsOwner(owner: DnsOwner): string {
  switch (owner.kind) {
    case "stock":
      return "Stock";
    case "doh":
      return `DoH (:${owner.port})`;
    case "vpn_dns":
      return `${owner.backend} (:${owner.port})`;
    case "plugin":
      return `${owner.id} (:${owner.port})`;
  }
}

export function NetPlaneInspectorCard() {
  const netQuery = useQuery({ queryKey: ["diagnostics-net"], queryFn: routerApi.getNetDiagnostics });
  const data = netQuery.data;
  const plane = data?.net_plane;
  const dns = data?.dns;
  const commands = data?.recent_commands ?? [];

  const desiredDns = dns ? formatDnsOwner(dns.desired_owner) : "--";
  const effectiveDns = dns ? formatDnsOwner(dns.effective_owner) : "--";
  const dnsMismatch = Boolean(dns && desiredDns !== effectiveDns);

  return (
    <SectionCard
      icon={Network}
      title={
        <span className="inline-flex flex-wrap items-center gap-2">
          <span>Network Plane Inspector</span>
          {dns && (
            <StatusBadge
              tone={dns.captive_bypass || dnsMismatch ? "warn" : "good"}
              label={dns.captive_bypass ? "Captive Bypass" : dnsMismatch ? "DNS Drift" : "Normal DNS"}
            />
          )}
        </span>
      }
      headerRight={
        <Button type="button" variant="outline" size="sm" onClick={() => void netQuery.refetch()}>
          <RefreshCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
          <span>Reload Snapshot</span>
        </Button>
      }
      contentClassName="space-y-4 text-[0.8125rem]"
      query={netQuery}
      loadingLabel="Loading network plane snapshot…"
      errorLabel="Unable to load network plane diagnostics."
    >
      {plane && dns && (
        <TechnicalDisclosure
          key={dns ? "net-loaded" : "net-pending"}
          title="Inspect Routing & DNS Plane"
          defaultOpen={dnsMismatch || Boolean(dns.captive_bypass)}
          className="border-t-0 pt-0"
        >
          <div className="space-y-4">
            <KeyValueGrid
              className="grid grid-cols-2 gap-4 sm:grid-cols-3"
              items={[
                { label: "IPv4 WAN Table", value: plane.ipv4_wan_table ?? "--", mono: true },
                { label: "IPv6 WAN Table", value: plane.ipv6_wan_table ?? "--", mono: true },
                {
                  label: "BPF Offload",
                  value: (
                    <div className="space-y-1">
                      <StatusBadge
                        tone={plane.offload_disabled ? "good" : "neutral"}
                        label={plane.offload_disabled ? "Disabled" : "Enabled"}
                      />
                      {plane.offload_owners.length > 0 && (
                        <div className="font-normal text-muted-foreground">
                          {plane.offload_owners.join(", ")}
                        </div>
                      )}
                    </div>
                  ),
                },
                {
                  label: "IPv6 Leak Guard",
                  value: plane.v6_leak_owners.length > 0 ? plane.v6_leak_owners.join(", ") : "None",
                },
                {
                  label: "Active DNS Owner",
                  value: (
                    <>
                      {effectiveDns}
                      {dnsMismatch && (
                        <span className="block font-normal text-status-warn">Desired: {desiredDns}</span>
                      )}
                    </>
                  ),
                  mono: true,
                },
                {
                  label: "Captive Bypass",
                  value: (
                    <StatusBadge
                      tone={dns.captive_bypass ? "warn" : "neutral"}
                      label={dns.captive_bypass ? "Active" : "Off"}
                    />
                  ),
                },
                {
                  label: "LAN Interfaces",
                  value: plane.lan_interfaces.length > 0 ? plane.lan_interfaces.join(", ") : "None",
                  mono: true,
                },
              ]}
            />

            <TechnicalDisclosure title={`Registered VPNs (${plane.registered_vpns.length})`}>
              {plane.registered_vpns.length === 0 ? (
                <p className="text-muted-foreground">No VPN bypass owners registered.</p>
              ) : (
                <Table className="text-[0.8125rem]">
                  <TableHeader>
                    <TableRow>
                      <TableHead>Owner</TableHead>
                      <TableHead>Pref</TableHead>
                      <TableHead>FWMark</TableHead>
                      <TableHead>Tunnel Interface</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {plane.registered_vpns.map((vpn) => (
                      <TableRow key={`${vpn.owner}-${vpn.pref}`}>
                        <TableCell className="font-medium tabular-mono">{vpn.owner}</TableCell>
                        <TableCell className="tabular-nums">{vpn.pref}</TableCell>
                        <TableCell className="tabular-mono">{vpn.fwmark}</TableCell>
                        <TableCell className="tabular-mono">{vpn.tunnel_iface ?? "--"}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </TechnicalDisclosure>

            <TechnicalDisclosure title={`Client Policy Routes (${plane.client_routes.length})`}>
              {plane.client_routes.length === 0 ? (
                <p className="text-muted-foreground">No per-client policy routes configured.</p>
              ) : (
                <Table className="text-[0.8125rem]">
                  <TableHeader>
                    <TableRow>
                      <TableHead>Client IP</TableHead>
                      <TableHead>Routing Table</TableHead>
                      <TableHead>Pref</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {plane.client_routes.map((route) => (
                      <TableRow key={`${route.ip}-${route.table}-${route.pref}`}>
                        <TableCell className="font-medium tabular-mono">{route.ip}</TableCell>
                        <TableCell className="tabular-mono">{route.table}</TableCell>
                        <TableCell className="tabular-nums">{route.pref}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </TechnicalDisclosure>

            <TechnicalDisclosure title={`LINKLAN_* Chain Counters (${plane.chain_counters.length})`}>
              {plane.chain_counters.length === 0 ? (
                <p className="text-muted-foreground">No LINKLAN_* chain counters reported.</p>
              ) : (
                <pre className="max-h-56 w-full overflow-x-auto overflow-y-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-[0.8125rem] leading-relaxed text-foreground tabular-mono">
                  {plane.chain_counters.join("\n")}
                </pre>
              )}
            </TechnicalDisclosure>

            <TechnicalDisclosure title={`Recent Redacted Commands (${commands.length})`}>
              {commands.length === 0 ? (
                <p className="text-muted-foreground">No recent command entries recorded.</p>
              ) : (
                <Table className="text-[0.8125rem]">
                  <TableHeader>
                    <TableRow>
                      <TableHead>Tool</TableHead>
                      <TableHead>Exit</TableHead>
                      <TableHead>Duration</TableHead>
                      <TableHead>Args (Redacted)</TableHead>
                      <TableHead>Time</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {commands.map((entry, idx) => (
                      <TableRow key={`${entry.timestamp}-${entry.tool}-${idx}`}>
                        <TableCell className="font-medium tabular-mono">{entry.tool}</TableCell>
                        <TableCell className="tabular-nums">{entry.exit_code ?? "--"}</TableCell>
                        <TableCell className="tabular-nums">{entry.duration_ms} ms</TableCell>
                        <TableCell className="whitespace-normal break-all tabular-mono">
                          {entry.args_redacted}
                        </TableCell>
                        <TableCell className="text-muted-foreground tabular-nums">
                          {formatTimeShort(entry.timestamp)}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </TechnicalDisclosure>
          </div>
        </TechnicalDisclosure>
      )}
    </SectionCard>
  );
}
