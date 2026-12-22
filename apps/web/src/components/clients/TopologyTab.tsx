import { useQuery } from "@tanstack/react-query";
import { RadioTower, Router, Shield, Usb, Wifi } from "lucide-react";
import { routerApi } from "@/api/client";
import type { ClientsResponse, RouterStatus } from "@/api/types";
import { ClientDeviceIcon as ClientIcon } from "@/components/clients/ClientDeviceIcon";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import { formatBytes } from "@/lib/format";

export function TopologyTab({
  status,
  clientsData,
}: {
  status?: RouterStatus;
  clientsData?: ClientsResponse;
}) {
  const trafficQuery = useQuery({ queryKey: ["traffic"], queryFn: routerApi.getTraffic });
  const dohQuery = useQuery({ queryKey: ["doh"], queryFn: routerApi.getDoh });
  const clients = clientsData?.clients ?? [];
  const interfaces = trafficQuery.data?.interfaces ?? [];
  const wanIfaces = interfaces.filter((i) => i.role === "wan");
  const wanLabel = wanIfaces.map((i) => i.interface).join(" + ");
  const wifiIface = interfaces.find((i) => i.role === "lan_wifi");
  const usbIface = interfaces.find((i) => i.role === "lan_usb");
  const tsIface = interfaces.find((i) => i.role === "vpn");
  const dohLabel = dohQuery.data?.listen_addr ? `DoH (${dohQuery.data.listen_addr})` : "DoH";
  const wanSummary = status?.airplane_mode
    ? "Radio suspended"
    : [status?.network_mode, status?.ca_summary, status ? `${status.rsrp.toFixed(0)} dBm` : null]
        .filter(Boolean)
        .join(" · ") || "--";

  const panels = [
    {
      title: wifiIface ? `Wi-Fi SoftAP (${wifiIface.interface})` : "Wi-Fi SoftAP",
      icon: Wifi,
      unit: "device",
      iface: wifiIface,
      empty: "No Wi-Fi SoftAP devices connected.",
      rows: clients
        .filter((c) => c.connection !== "usb-rndis")
        .map((c) => ({
          id: c.id,
          name: c.name,
          category: c.category,
          icon: c.icon,
          blocked: c.blocked,
          sub: `${c.ip} · ${c.channel ?? "Wi-Fi"}`,
          rxMbps: c.rx_mbps,
          txMbps: c.tx_mbps,
          right: c.signal_dbm !== null ? `${c.signal_dbm.toFixed(0)} dBm` : "--",
        })),
    },
    {
      title: usbIface ? `USB-C RNDIS (${usbIface.interface})` : "USB-C RNDIS",
      icon: Usb,
      unit: "host",
      iface: usbIface,
      empty: "No USB RNDIS host tethered.",
      rows: clients
        .filter((c) => c.connection === "usb-rndis")
        .map((c) => ({
          id: c.id,
          name: c.name,
          category: c.category,
          icon: c.icon,
          blocked: c.blocked,
          sub: c.ip,
          rxMbps: c.rx_mbps,
          txMbps: c.tx_mbps,
          right: "Direct USB",
        })),
    },
  ];

  const ratePair = (rx: number, tx: number) => (
    <div className="flex gap-4 text-[0.8125rem] font-medium tabular-nums">
      <span className="text-chart-dl-text">↓ {rx.toFixed(1)} Mbps</span>
      <span className="text-chart-ul-text">↑ {tx.toFixed(1)} Mbps</span>
    </div>
  );

  return (
    <div className="space-y-5">
      <Card>
        <CardHeader>
          <CardTitle>End-to-End Link Topology</CardTitle>
          {trafficQuery.isError && (
            <Button type="button" variant="outline" onClick={() => void trafficQuery.refetch()}>
              Retry Counters
            </Button>
          )}
        </CardHeader>
        <CardContent className="grid grid-cols-1 divide-y divide-border lg:grid-cols-3 lg:divide-x lg:divide-y-0">
          <div className="space-y-2 py-4 first:pt-0 last:pb-0 lg:py-0 lg:pr-5">
            <div className="flex items-center gap-2.5 text-sm font-semibold text-foreground">
              <RadioTower
                className="size-4 shrink-0 text-primary-text"
                strokeWidth={1.75}
                aria-hidden="true"
              />
              <span>{wanLabel ? `Cellular WAN (${wanLabel})` : "Cellular WAN"}</span>
            </div>
            <p className="text-[0.8125rem] text-muted-foreground tabular-nums">{wanSummary}</p>
            <div className="text-[0.8125rem] text-muted-foreground">
              WAN IP: <span className="tabular-mono">{status?.wan_ip ?? "Pending"}</span>
            </div>
            {wanIfaces.length > 0 &&
              ratePair(
                wanIfaces.reduce((s, i) => s + i.rx_mbps, 0),
                wanIfaces.reduce((s, i) => s + i.tx_mbps, 0),
              )}
          </div>

          <div className="space-y-2 py-4 first:pt-0 last:pb-0 lg:px-5 lg:py-0">
            <div className="flex items-center gap-2.5 text-sm font-semibold text-foreground">
              <Router className="size-4 shrink-0 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
              <span>{status?.device_name ? `${status.device_name} Core Gateway` : "Core Gateway"}</span>
            </div>
            <div className="space-y-1 text-[0.8125rem] text-muted-foreground tabular-mono">
              <div>SoftAP: {status?.lan_ip ?? "--"}</div>
              <div>USB RNDIS: {status?.usb_ip ?? "--"}</div>
              <div>
                {dohLabel}: {status ? (status.doh_enabled ? "Active" : "Bypassed") : "--"}
              </div>
            </div>
          </div>

          <div className="space-y-2 py-4 first:pt-0 last:pb-0 lg:py-0 lg:pl-5">
            <div className="flex items-center gap-2.5 text-sm font-semibold text-foreground">
              <Shield className="size-4 shrink-0 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
              <span>{tsIface ? `Tailscale Mesh (${tsIface.interface})` : "Tailscale Mesh"}</span>
            </div>
            <div className="text-[0.8125rem] text-muted-foreground tabular-mono">
              Tailnet IP: {status?.tailscale_ip ?? "Not connected"}
            </div>
            {tsIface && ratePair(tsIface.rx_mbps, tsIface.tx_mbps)}
          </div>
        </CardContent>
      </Card>

      <div className="grid grid-cols-1 items-stretch gap-5 lg:grid-cols-2">
        {panels.map(({ title, icon: Icon, unit, iface, empty, rows }) => (
          <Card key={title} className="h-full">
            <CardHeader>
              <div className="flex items-center gap-2">
                <Icon className="size-4 shrink-0 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
                <CardTitle>{title}</CardTitle>
              </div>
              <span className="shrink-0 text-[0.8125rem] text-muted-foreground tabular-nums">
                {rows.length} {rows.length === 1 ? unit : `${unit}s`}
              </span>
            </CardHeader>
            <Separator />
            <CardContent className="flex-1 divide-y divide-border">
              {iface && (
                <div className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-[0.8125rem] tabular-nums">
                  <span className="text-muted-foreground">Interface Total</span>
                  <span className="flex items-center gap-3 font-medium">
                    <span className="text-chart-dl-text">↓ {formatBytes(iface.rx_bytes)}</span>
                    <span className="text-chart-ul-text">↑ {formatBytes(iface.tx_bytes)}</span>
                  </span>
                </div>
              )}
              {rows.length === 0 ? (
                <p className="py-3 text-[0.8125rem] text-muted-foreground">{empty}</p>
              ) : (
                rows.map((r) => (
                  <div key={r.id} className="flex items-center justify-between gap-3 py-2.5 text-[0.8125rem]">
                    <div className="flex min-w-0 items-center gap-2.5">
                      <ClientIcon category={r.category} icon={r.icon} blocked={r.blocked} size="sm" />
                      <div className="min-w-0">
                        <div className="truncate font-medium text-foreground">{r.name}</div>
                        <div className="truncate text-muted-foreground tabular-mono">{r.sub}</div>
                      </div>
                    </div>
                    <div className="shrink-0 text-right tabular-nums">
                      {r.rxMbps !== null && r.txMbps !== null ? (
                        <div className="flex gap-2.5 font-medium">
                          <span className="text-chart-dl-text">↓ {r.rxMbps.toFixed(1)}</span>
                          <span className="text-chart-ul-text">↑ {r.txMbps.toFixed(1)}</span>
                        </div>
                      ) : null}
                      <div className="text-muted-foreground">{r.right}</div>
                    </div>
                  </div>
                ))
              )}
            </CardContent>
          </Card>
        ))}
      </div>
    </div>
  );
}
