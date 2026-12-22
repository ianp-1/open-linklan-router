import { useQuery } from "@tanstack/react-query";
import { Gauge, Plus, RefreshCw, Trash2 } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { QosClientCap } from "@/api/types";
import { Field, FormError, SwitchRow } from "@/components/form-primitives";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatTimeShort } from "@/lib/sse";

const TTL_PRESETS = [65, 64, 128] as const;

export function DataplaneCard({ onToast }: { onToast: (msg: string) => void }) {
  const dpQuery = useQuery({ queryKey: ["net-dataplane"], queryFn: routerApi.getDataplane });
  const clientsQuery = useQuery({ queryKey: ["clients"], queryFn: routerApi.getClients });

  const [d, setD] = useState({
    qosEnabled: false,
    dlMbps: "",
    ulMbps: "",
    clientCaps: [] as QosClientCap[],
    capTarget: "",
    capDl: "",
    capUl: "",
    ttlEnabled: false,
    ipv4Ttl: "",
    ipv6Hl: "",
  });
  const [formError, setFormError] = useState<string | null>(null);
  const patch = (next: Partial<typeof d>) => setD((p) => ({ ...p, ...next }));

  useEffect(() => {
    const dp = dpQuery.data;
    if (!dp) return;
    setD((p) => ({
      ...p,
      qosEnabled: dp.qos.enabled,
      dlMbps: String(dp.qos.download_mbps),
      ulMbps: String(dp.qos.upload_mbps),
      clientCaps: dp.qos.client_caps,
      ttlEnabled: dp.ttl.enabled,
      ipv4Ttl: String(dp.ttl.ipv4_ttl),
      ipv6Hl: String(dp.ttl.ipv6_hl),
    }));
    setFormError(null);
  }, [dpQuery.data]);

  const updateMut = useApiMutation({
    mutationFn: routerApi.updateDataplane,
    cacheKey: ["net-dataplane"],
    invalidate: [["diagnostics-net"]],
    onSuccess: (_next, vars) =>
      onToast(vars.reapply_tuner ? "Boot data-plane tuner re-applied." : "Data-plane policy saved."),
    onToast,
    errorFallback: "Failed to update data-plane settings.",
  });

  const data = dpQuery.data;
  const bpf = data?.bpf_offload;
  const tuner = data?.tuner;
  const clients = clientsQuery.data?.clients ?? [];
  const bpfBadge = !bpf
    ? { tone: "neutral" as const, label: "Unknown" }
    : bpf.effectively_bypassed
      ? { tone: "warn" as const, label: "BPF Bypassed" }
      : bpf.setting_disabled
        ? { tone: "neutral" as const, label: "BPF Disabled" }
        : { tone: "good" as const, label: "BPF Active" };

  const handleAddClientCap = () => {
    const target = d.capTarget.trim();
    if (!target) return setFormError("Enter a client IP or ID for per-client bandwidth cap.");
    const parsedDl = d.capDl.trim() ? Number(d.capDl.trim()) : null;
    const parsedUl = d.capUl.trim() ? Number(d.capUl.trim()) : null;
    if (
      (parsedDl !== null && (!Number.isFinite(parsedDl) || parsedDl <= 0)) ||
      (parsedUl !== null && (!Number.isFinite(parsedUl) || parsedUl <= 0)) ||
      (parsedDl === null && parsedUl === null)
    ) {
      return setFormError("Enter a positive download or upload Mbps cap.");
    }
    const matched = clients.find((c) => c.id === target || c.ip === target);
    const nextCap: QosClientCap = {
      client_id: matched?.id ?? target,
      ip: matched?.ip ?? (/^\d+\.\d+\.\d+\.\d+$/.test(target) ? target : null),
      download_mbps: parsedDl,
      upload_mbps: parsedUl,
    };
    patch({
      clientCaps: [
        ...d.clientCaps.filter(
          (c) => c.client_id !== nextCap.client_id && (!nextCap.ip || c.ip !== nextCap.ip),
        ),
        nextCap,
      ],
      capTarget: "",
      capDl: "",
      capUl: "",
    });
    setFormError(null);
  };

  const handleSave = (e: FormEvent) => {
    e.preventDefault();
    if (!data) return;
    const parsedDl = Number(d.dlMbps);
    const parsedUl = Number(d.ulMbps);
    const parsedV4 = Number.parseInt(d.ipv4Ttl, 10);
    const parsedV6 = Number.parseInt(d.ipv6Hl, 10);
    if (
      d.qosEnabled &&
      (!Number.isFinite(parsedDl) || parsedDl < 1 || !Number.isFinite(parsedUl) || parsedUl < 1)
    ) {
      return setFormError("WAN download and upload QoS ceilings must be at least 1 Mbps.");
    }
    if (
      d.ttlEnabled &&
      (!Number.isInteger(parsedV4) ||
        parsedV4 < 1 ||
        parsedV4 > 255 ||
        !Number.isInteger(parsedV6) ||
        parsedV6 < 1 ||
        parsedV6 > 255)
    ) {
      return setFormError("IPv4 TTL and IPv6 Hop-Limit must be whole numbers between 1 and 255.");
    }
    setFormError(null);
    updateMut.mutate({
      qos: {
        enabled: d.qosEnabled,
        download_mbps: Number.isFinite(parsedDl) && parsedDl >= 1 ? parsedDl : data.qos.download_mbps,
        upload_mbps: Number.isFinite(parsedUl) && parsedUl >= 1 ? parsedUl : data.qos.upload_mbps,
        wan_iface: data.qos.wan_iface ?? null,
        client_caps: d.clientCaps,
      },
      ttl: {
        enabled: d.ttlEnabled,
        ipv4_ttl: Number.isInteger(parsedV4) ? parsedV4 : data.ttl.ipv4_ttl,
        ipv6_hl: Number.isInteger(parsedV6) ? parsedV6 : data.ttl.ipv6_hl,
      },
    });
  };

  return (
    <SectionCard
      icon={Gauge}
      title="Data-Plane & Traffic Shaping"
      hint="Controls boot network tuning, real eBPF tether offload status, bidirectional HTB QoS shaping, and opt-in TTL/Hop-Limit normalization."
      headerRight={
        <>
          {tuner && (
            <StatusBadge tone={tuner.applied ? "good" : "warn"} label={tuner.applied ? "Tuned" : "Pending"} />
          )}
          <StatusBadge tone={bpfBadge.tone} label={bpfBadge.label} />
        </>
      }
      query={dpQuery}
      loadingLabel="Loading data-plane status…"
      errorLabel="Unable to load data-plane configuration."
    >
      <form onSubmit={handleSave} className="space-y-4">
        <div className="divide-y divide-border border-y border-border">
          <div className="pb-3">
            <SwitchRow
              id="dp-qos-enabled"
              label="Bidirectional HTB QoS"
              hint="Applies WAN download and upload ceilings plus per-client bandwidth caps."
              checked={d.qosEnabled}
              onCheckedChange={(qosEnabled) => patch({ qosEnabled })}
              className="pt-3"
            />
            {d.qosEnabled && (
              <div className="mt-3 space-y-4">
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  <Field id="dp-qos-dl" label="WAN Download Ceiling (Mbps)">
                    <Input
                      id="dp-qos-dl"
                      type="number"
                      min={1}
                      step="1"
                      value={d.dlMbps}
                      onChange={(e) => patch({ dlMbps: e.target.value })}
                      className="text-chart-dl-text tabular-nums"
                    />
                  </Field>
                  <Field id="dp-qos-ul" label="WAN Upload Ceiling (Mbps)">
                    <Input
                      id="dp-qos-ul"
                      type="number"
                      min={1}
                      step="1"
                      value={d.ulMbps}
                      onChange={(e) => patch({ ulMbps: e.target.value })}
                      className="text-chart-ul-text tabular-nums"
                    />
                  </Field>
                </div>
                <div className="space-y-2.5">
                  <div className="text-[0.8125rem] font-medium text-foreground">
                    Per-Client Bandwidth Caps
                  </div>
                  {d.clientCaps.length > 0 && (
                    <div className="divide-y divide-border border-y border-border text-[0.8125rem]">
                      {d.clientCaps.map((cap) => (
                        <div
                          key={`${cap.client_id}-${cap.ip ?? ""}`}
                          className="flex flex-wrap items-center justify-between gap-2 py-2.5"
                        >
                          <div className="min-w-0">
                            <span className="font-medium text-foreground">{cap.client_id}</span>
                            {cap.ip && cap.ip !== cap.client_id && (
                              <span className="ml-2 text-muted-foreground tabular-mono">{cap.ip}</span>
                            )}
                          </div>
                          <div className="flex items-center gap-3 tabular-nums">
                            <span className="font-medium text-chart-dl-text">
                              ↓ {cap.download_mbps != null ? `${cap.download_mbps} Mbps` : "Uncapped"}
                            </span>
                            <span className="font-medium text-chart-ul-text">
                              ↑ {cap.upload_mbps != null ? `${cap.upload_mbps} Mbps` : "Uncapped"}
                            </span>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon"
                              aria-label={`Remove QoS cap for ${cap.client_id}`}
                              onClick={() =>
                                patch({
                                  clientCaps: d.clientCaps.filter((item) => item.client_id !== cap.client_id),
                                })
                              }
                              className="text-status-bad hover:bg-status-bad-soft"
                            >
                              <Trash2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                            </Button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                  <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-[1.4fr_0.8fr_0.8fr_auto]">
                    <Input
                      aria-label="Client ID or IP for QoS cap"
                      list="dp-qos-clients"
                      value={d.capTarget}
                      onChange={(e) => patch({ capTarget: e.target.value })}
                      placeholder={
                        clients[0]?.ip ? `Client IP or ID (e.g. ${clients[0].ip})` : "Client IP or ID"
                      }
                      className="tabular-mono"
                    />
                    <datalist id="dp-qos-clients">
                      {clients.map((c) => (
                        <option key={c.id} value={c.ip}>
                          {c.name}
                        </option>
                      ))}
                    </datalist>
                    <Input
                      aria-label="Client download cap Mbps"
                      type="number"
                      min={1}
                      value={d.capDl}
                      onChange={(e) => patch({ capDl: e.target.value })}
                      placeholder="↓ Mbps"
                      className="tabular-nums"
                    />
                    <Input
                      aria-label="Client upload cap Mbps"
                      type="number"
                      min={1}
                      value={d.capUl}
                      onChange={(e) => patch({ capUl: e.target.value })}
                      placeholder="↑ Mbps"
                      className="tabular-nums"
                    />
                    <Button type="button" variant="outline" onClick={handleAddClientCap}>
                      <Plus className="size-4" strokeWidth={1.75} aria-hidden="true" />
                      <span>Add Cap</span>
                    </Button>
                  </div>
                </div>
              </div>
            )}
          </div>

          <div className="pt-1 pb-3">
            <SwitchRow
              id="dp-ttl-enabled"
              label="Normalize TTL / Hop-Limit (Opt-In)"
              hint="Rewrites outgoing IPv4 TTL and IPv6 Hop-Limit on cellular WAN packets."
              checked={d.ttlEnabled}
              onCheckedChange={(ttlEnabled) => patch({ ttlEnabled })}
            />
            {d.ttlEnabled && (
              <div className="mt-2 space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[0.8125rem] text-muted-foreground">Presets:</span>
                  {TTL_PRESETS.map((preset) => (
                    <Button
                      key={preset}
                      type="button"
                      variant={
                        d.ipv4Ttl === String(preset) && d.ipv6Hl === String(preset) ? "default" : "outline"
                      }
                      size="sm"
                      onClick={() => patch({ ipv4Ttl: String(preset), ipv6Hl: String(preset) })}
                      className="tabular-nums"
                    >
                      TTL {preset}
                    </Button>
                  ))}
                </div>
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  <Field id="dp-ipv4-ttl" label="IPv4 TTL (1 to 255)">
                    <Input
                      id="dp-ipv4-ttl"
                      type="number"
                      min={1}
                      max={255}
                      value={d.ipv4Ttl}
                      onChange={(e) => patch({ ipv4Ttl: e.target.value })}
                      className="tabular-nums"
                    />
                  </Field>
                  <Field id="dp-ipv6-hl" label="IPv6 Hop-Limit (1 to 255)">
                    <Input
                      id="dp-ipv6-hl"
                      type="number"
                      min={1}
                      max={255}
                      value={d.ipv6Hl}
                      onChange={(e) => patch({ ipv6Hl: e.target.value })}
                      className="tabular-nums"
                    />
                  </Field>
                </div>
              </div>
            )}
          </div>
        </div>

        <FormError message={formError} />
        <div className="flex justify-end">
          <Button type="submit" disabled={updateMut.isPending} className="px-5">
            {updateMut.isPending ? "Saving…" : "Save Data-Plane Policy"}
          </Button>
        </div>
      </form>

      {tuner && bpf && (
        <TechnicalDisclosure
          title="Kernel Tuner & BPF Offload"
          summary={
            tuner.last_applied_at ? `Applied ${formatTimeShort(tuner.last_applied_at)}` : tuner.tcp_congestion
          }
        >
          <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={updateMut.isPending}
                onClick={() => updateMut.mutate({ reapply_tuner: true })}
              >
                <RefreshCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                <span>Re-Apply Tuner</span>
              </Button>
            </div>
            <dl className="grid grid-cols-2 gap-4 text-[0.8125rem] sm:grid-cols-4">
              {[
                ["TCP Congestion", tuner.tcp_congestion, true],
                ["IPv6 TCPMSS", tuner.ipv6_tcpmss_clamped ? "Clamped" : "Default", false],
                [
                  "RPS / IRQ Spread",
                  `${tuner.rps_ifaces.length > 0 ? tuner.rps_ifaces.join(", ") : "Off"}${tuner.irq_distributed ? " · IRQ" : ""}`,
                  true,
                ],
                [
                  "BPF Offload",
                  bpf.effectively_bypassed
                    ? `Bypassed (${bpf.bypass_owners.join(", ") || "policy"})`
                    : bpf.active_filters.length > 0
                      ? `${bpf.active_filters.length} filter${bpf.active_filters.length === 1 ? "" : "s"}`
                      : "Inactive",
                  false,
                ],
              ].map(([k, v, mono]) => (
                <div key={String(k)}>
                  <dt className="text-muted-foreground">{k}</dt>
                  <dd className={`mt-0.5 font-medium text-foreground${mono ? " tabular-mono" : ""}`}>{v}</dd>
                </div>
              ))}
            </dl>
            <dl className="grid grid-cols-1 gap-3 border-t border-border pt-3 text-[0.8125rem] sm:grid-cols-3">
              {[
                [
                  "Active BPF Filters",
                  bpf.active_filters.length > 0 ? bpf.active_filters.join(", ") : "None",
                  true,
                ],
                [
                  "Tailscale Go Runtime",
                  `${tuner.tailscale_gomemlimit} · GOGC=${tuner.tailscale_gogc}`,
                  true,
                ],
                ["Warnings", tuner.warnings.length > 0 ? tuner.warnings.join("; ") : "None", false],
              ].map(([k, v, mono]) => (
                <div key={String(k)}>
                  <dt className="text-muted-foreground">{k}</dt>
                  <dd className={`mt-0.5 font-medium text-foreground${mono ? " tabular-mono" : ""}`}>{v}</dd>
                </div>
              ))}
            </dl>
          </div>
        </TechnicalDisclosure>
      )}
    </SectionCard>
  );
}
