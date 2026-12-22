import { useQuery } from "@tanstack/react-query";
import { RefreshCw, Usb } from "lucide-react";
import { routerApi } from "@/api/client";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { safeEnumLabel } from "@/lib/sse";

export function PowerHardwareCard() {
  const hwQuery = useQuery({
    queryKey: ["power-hardware"],
    queryFn: routerApi.getPowerHardware,
    refetchInterval: 15_000,
  });

  const hw = hwQuery.data;
  const adc = hw?.adc;
  const pd = hw?.usb_pd;
  const inv = hw?.usb_inventory;
  const devices = inv?.devices ?? [];

  return (
    <SectionCard
      icon={Usb}
      title={
        <span className="inline-flex flex-wrap items-center gap-2">
          <span>Power &amp; USB-C Hardware</span>
          {pd && (
            <StatusBadge
              tone={pd.underpowered_hub ? "warn" : pd.pe_ready ? "good" : "neutral"}
              label={
                pd.underpowered_hub ? `${pd.aicr_ma ?? 500} mA Cap` : pd.pe_ready ? "PD Ready" : "USB 5V"
              }
            />
          )}
        </span>
      }
      headerRight={
        <Button type="button" variant="outline" size="sm" onClick={() => void hwQuery.refetch()}>
          <RefreshCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
          <span>Refresh</span>
        </Button>
      }
      contentClassName="space-y-1"
      query={hwQuery}
      loadingLabel="Loading MT6360 PMIC & USB-C telemetry…"
      errorLabel="Unable to load power hardware telemetry."
    >
      {adc && pd && inv && (
        <>
          <TechnicalDisclosure
            title="PMIC ADC & USB-PD Profiles"
            summary={`${adc.vbus_watts.toFixed(1)} W in · ${adc.router_watts.toFixed(1)} W draw`}
            className="border-t-0 pt-0"
          >
            <div className="space-y-4">
              <KeyValueGrid
                items={[
                  {
                    label: "VBUS / IBUS",
                    value: `${(adc.vbus_mv / 1000).toFixed(2)} V · ${adc.ibus_ma} mA`,
                    nums: true,
                  },
                  {
                    label: "VSYS / VBAT",
                    value: `${(adc.vsys_mv / 1000).toFixed(2)} V · ${(adc.vbat_mv / 1000).toFixed(2)} V`,
                    nums: true,
                  },
                  {
                    label: "USB-C In / Device Draw",
                    value: `${adc.vbus_watts.toFixed(2)} W · ${adc.router_watts.toFixed(2)} W`,
                    nums: true,
                  },
                  {
                    label: "Charge Speed / PMIC",
                    value: `${adc.battery_watts > 0 ? "+" : ""}${adc.battery_watts.toFixed(2)} W · ${adc.temp_jc_c != null ? `${adc.temp_jc_c.toFixed(1)}°C` : "--"}`,
                    nums: true,
                  },
                ]}
              />
              <div className="space-y-2.5 border-t border-border pt-3">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
                  <span className="font-semibold text-foreground">USB-C Power Delivery</span>
                  <span className="text-muted-foreground tabular-nums">
                    {safeEnumLabel(pd.power_role)} / {safeEnumLabel(pd.data_role)} · {pd.mode.toUpperCase()}
                    {pd.aicr_ma != null ? ` · AICR ${pd.aicr_ma} mA` : ""}
                  </span>
                </div>
                {pd.remote_src_pdos.length > 0 ? (
                  <div className="flex flex-wrap gap-2">
                    {pd.remote_src_pdos.map((pdo) => (
                      <span
                        key={pdo.index}
                        className="inline-flex items-center rounded-md bg-secondary/60 px-2.5 py-1 text-[0.8125rem] font-medium text-foreground tabular-nums"
                      >
                        {pdo.min_mv === pdo.max_mv
                          ? `${(pdo.max_mv / 1000).toFixed(1)}V`
                          : `${(pdo.min_mv / 1000).toFixed(1)}-${(pdo.max_mv / 1000).toFixed(1)}V`}{" "}
                        · {(pdo.max_ma / 1000).toFixed(1)}A ({pdo.max_watts.toFixed(0)}W{" "}
                        {safeEnumLabel(pdo.pdo_type)})
                      </span>
                    ))}
                  </div>
                ) : (
                  <p className="text-[0.8125rem] text-muted-foreground">
                    No remote USB-PD source PDOs reported.
                  </p>
                )}
              </div>
            </div>
          </TechnicalDisclosure>

          <TechnicalDisclosure
            title="Attached USB Hub & Device Inventory"
            summary={`${inv.external_device_count} external · ${inv.hub_count} hub${inv.hub_count === 1 ? "" : "s"}`}
          >
            {devices.length === 0 ? (
              <p className="text-[0.8125rem] text-muted-foreground">No USB devices enumerated.</p>
            ) : (
              <>
                <div className="divide-y divide-border sm:hidden">
                  {devices.map((dev) => (
                    <div key={dev.bus_path} className="space-y-1 py-2.5 text-[0.8125rem]">
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-medium text-foreground">
                          {dev.product ?? `${dev.vendor_id}:${dev.product_id}`}
                        </span>
                        <span className="text-muted-foreground tabular-mono">
                          {dev.vendor_id}:{dev.product_id}
                        </span>
                      </div>
                      <div className="flex flex-wrap gap-x-3 text-muted-foreground tabular-nums">
                        <span className="tabular-mono">{dev.bus_path}</span>
                        {dev.speed_mbps && <span>{dev.speed_mbps} Mbps</span>}
                        {dev.driver && <span className="tabular-mono">{dev.driver}</span>}
                      </div>
                    </div>
                  ))}
                </div>
                <div className="hidden sm:block">
                  <Table className="text-[0.8125rem]">
                    <TableHeader>
                      <TableRow>
                        <TableHead>Bus</TableHead>
                        <TableHead>Device</TableHead>
                        <TableHead>VID:PID</TableHead>
                        <TableHead className="text-right">Speed</TableHead>
                        <TableHead className="text-right">Power</TableHead>
                        <TableHead>Driver</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {devices.map((dev) => (
                        <TableRow key={dev.bus_path}>
                          <TableCell className="tabular-mono">{dev.bus_path}</TableCell>
                          <TableCell className="font-medium text-foreground">
                            {dev.manufacturer ? `${dev.manufacturer} ` : ""}
                            {dev.product ?? (dev.is_hub ? "USB Hub" : "USB Device")}
                          </TableCell>
                          <TableCell className="tabular-mono">
                            {dev.vendor_id}:{dev.product_id}
                          </TableCell>
                          <TableCell className="text-right tabular-nums">
                            {dev.speed_mbps ? `${dev.speed_mbps} Mbps` : "--"}
                          </TableCell>
                          <TableCell className="text-right tabular-nums">
                            {dev.max_power_ma != null ? `${dev.max_power_ma} mA` : "--"}
                          </TableCell>
                          <TableCell className="tabular-mono">{dev.driver ?? "--"}</TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </div>
              </>
            )}
          </TechnicalDisclosure>
        </>
      )}
    </SectionCard>
  );
}
