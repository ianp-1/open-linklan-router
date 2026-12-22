import { skipToken, useQuery } from "@tanstack/react-query";
import { Activity, Power, Radio } from "lucide-react";
import { routerApi } from "@/api/client";
import type { BootstrapSnapshot, ConfirmPrompt, RouterStatus } from "@/api/types";
import { KeyValueGrid, type KeyValueItem, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes, formatDurationShort } from "@/lib/format";
import { cn } from "@/lib/utils";

export function AgentHealthPowerCard({
  onRequestConfirm,
  onRebooting,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onRebooting: (rebooting: boolean) => void;
  onToast: (msg: string) => void;
}) {
  const healthQuery = useQuery({ queryKey: ["health"], queryFn: routerApi.getHealth });
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const deviceName = statusQuery.data?.device_name ?? bootstrapQuery.data?.status.device_name ?? "Router";

  const resetMut = useApiMutation({
    mutationFn: routerApi.resetModem,
    onSuccess: (res) => onToast(res.message),
    onToast,
    errorFallback: "Failed to reset modem.",
  });

  const rebootMut = useApiMutation({
    mutationFn: routerApi.rebootSystem,
    onSuccess: (res) => {
      onRebooting(true);
      onToast(res.message);
    },
    onError: () => onRebooting(false),
    onToast,
    errorFallback: "Failed to schedule reboot.",
  });

  const health = healthQuery.data;
  const items: KeyValueItem[] = [
    {
      label: "Agent RSS / FDs",
      value: health ? `${formatBytes(health.rss_bytes)} · ${health.fd_count} FDs` : "--",
      nums: true,
    },
    {
      label: "Uptime / Modem Link",
      value: health
        ? `${formatDurationShort(health.uptime_s)} · ${health.rild_connected ? "Up" : "Down"}`
        : "--",
      nums: true,
    },
    ...(health?.last_panic_summary ? [{ label: "Last Crash", value: health.last_panic_summary }] : []),
    ...(health?.last_rollback_reason ? [{ label: "Last Rollback", value: health.last_rollback_reason }] : []),
  ];

  return (
    <SectionCard
      icon={Activity}
      title="Agent Health & Power Controls"
      headerRight={
        <StatusBadge
          tone={health?.status === "ok" ? "good" : health ? "warn" : "neutral"}
          label={health?.status === "ok" ? "Healthy" : (health?.status ?? "--")}
        />
      }
      query={healthQuery}
      errorLabel="Unable to load agent health snapshot."
      footerClassName="justify-end"
      footer={
        <>
          <Button
            type="button"
            variant="outline"
            disabled={resetMut.isPending}
            onClick={() =>
              onRequestConfirm({
                title: "Reset Cellular Modem?",
                description:
                  "Cycles cellular baseband registration. Local Wi-Fi and USB RNDIS stay connected.",
                confirmLabel: "Reset Modem",
                destructive: true,
                onConfirm: async () => {
                  await resetMut.mutateAsync();
                },
              })
            }
            className="gap-1.5"
          >
            <Radio className="size-4" strokeWidth={1.75} aria-hidden="true" />
            <span>{resetMut.isPending ? "Resetting…" : "Reset Modem"}</span>
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={rebootMut.isPending}
            onClick={() =>
              onRequestConfirm({
                title: `Reboot ${deviceName}?`,
                description:
                  "Restarts the router cleanly and drops cellular and Wi-Fi links for roughly 20 seconds.",
                confirmLabel: "Reboot Router",
                destructive: true,
                onConfirm: async () => {
                  await rebootMut.mutateAsync();
                },
              })
            }
            className="gap-1.5 border-status-bad/25 bg-status-bad-soft/55 text-status-bad hover:bg-status-bad-soft"
          >
            <Power className="size-4" strokeWidth={1.75} aria-hidden="true" />
            <span>{rebootMut.isPending ? "Rebooting…" : "Reboot Router"}</span>
          </Button>
        </>
      }
    >
      <KeyValueGrid
        items={items}
        className={cn("grid grid-cols-2 gap-4 text-[0.8125rem]", items.length > 2 && "sm:grid-cols-4")}
      />
    </SectionCard>
  );
}
