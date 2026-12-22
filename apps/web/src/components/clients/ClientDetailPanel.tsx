import { Pencil, RotateCcw, X } from "lucide-react";
import { useState } from "react";
import type { ConnectedClient, UpdateClientRequest, VpnPolicyTarget } from "@/api/types";
import {
  CLIENT_ICON_OPTIONS,
  ClientDeviceGlyph,
  ClientDeviceIcon as ClientIcon,
  formatClientIdentitySubtitle,
  resolveClientIconKey,
} from "@/components/clients/ClientDeviceIcon";
import { FormError, SelectField, TextField } from "@/components/form-primitives";
import { formatConnectionLabel, SectionCard } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import { formatBytes, formatDurationShort } from "@/lib/format";
import { cn } from "@/lib/utils";

const CLIENT_VPN_POLICY_OPTIONS: ReadonlyArray<{ value: VpnPolicyTarget; label: string }> = [
  { value: "default", label: "Default (Router Policy)" },
  { value: "wireguard", label: "WireGuard VPN" },
  { value: "tailscale", label: "Tailscale Exit" },
  { value: "direct", label: "Direct WAN (Bypass VPN)" },
];

export function ClientDetailPanel({
  client,
  vpnPolicy = "default",
  isBlocking,
  isUpdating,
  isUpdatingVpnPolicy = false,
  onClose,
  onToggleBlock,
  onUpdate,
  onChangeVpnPolicy,
}: {
  client: ConnectedClient;
  vpnPolicy?: VpnPolicyTarget;
  isBlocking: boolean;
  isUpdating: boolean;
  isUpdatingVpnPolicy?: boolean;
  onClose: () => void;
  onToggleBlock: () => void;
  onUpdate: (body: UpdateClientRequest) => Promise<void>;
  onChangeVpnPolicy?: (policy: VpnPolicyTarget) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [draftName, setDraftName] = useState(client.name);
  const [draftIcon, setDraftIcon] = useState(resolveClientIconKey(client.category, client.icon));
  const [draftRateLimit, setDraftRateLimit] = useState(
    client.rate_limit_mbps ? String(client.rate_limit_mbps) : "",
  );
  const [rateLimitError, setRateLimitError] = useState<string | null>(null);

  const startEditing = () => {
    setDraftName(client.name);
    setDraftIcon(resolveClientIconKey(client.category, client.icon));
    setDraftRateLimit(client.rate_limit_mbps ? String(client.rate_limit_mbps) : "");
    setRateLimitError(null);
    setEditing((v) => !v);
  };

  const identitySub = formatClientIdentitySubtitle(client);
  const fmtRate = (v: number | null, dir: "↓" | "↑") =>
    v === null ? "--" : `${dir} ${(client.blocked ? 0 : v).toFixed(1)} Mbps`;
  const showHostname =
    client.hostname && client.hostname.trim().toLowerCase() !== client.name.trim().toLowerCase();

  const handleSave = async () => {
    const trimmed = draftName.trim();
    if (!trimmed) return;
    setRateLimitError(null);
    const rawLimit = draftRateLimit.trim();
    let rateLimitMbps: number | null = null;
    if (rawLimit !== "" && rawLimit !== "0") {
      if (!/^\d+$/.test(rawLimit)) {
        return setRateLimitError(
          "Rate limit must be 0/blank for unlimited or an integer from 1 to 1000 Mbps.",
        );
      }
      const parsed = Number(rawLimit);
      if (parsed < 1 || parsed > 1000) {
        return setRateLimitError("Rate limit must be between 1 and 1000 Mbps (or blank for unlimited).");
      }
      rateLimitMbps = parsed;
    }
    const option = CLIENT_ICON_OPTIONS.find((o) => o.key === draftIcon);
    await onUpdate({
      name: trimmed,
      category: option?.category ?? client.category,
      icon: draftIcon,
      reset: false,
      rate_limit_mbps: rateLimitMbps,
    });
    setEditing(false);
  };

  const details = [
    { k: "IPv4 Address", v: client.ip, cls: "break-all tabular-mono" },
    {
      k: "MAC (Masked)",
      v: client.mac_randomized ? `${client.mac_masked} (Private)` : client.mac_masked,
      cls: "break-all tabular-mono",
    },
    ...(identitySub ? [{ k: "Device", v: identitySub, cls: "" }] : []),
    ...(showHostname ? [{ k: "Hostname", v: client.hostname ?? "", cls: "break-all tabular-mono" }] : []),
    { k: "Channel", v: client.channel ?? "--", cls: "tabular-nums" },
    {
      k: "Wi-Fi Signal",
      v: client.signal_dbm === null ? "--" : `${client.signal_dbm.toFixed(0)} dBm`,
      cls: "tabular-nums",
    },
    { k: "Download Rate", v: fmtRate(client.rx_mbps, "↓"), cls: "text-chart-dl-text tabular-nums" },
    { k: "Upload Rate", v: fmtRate(client.tx_mbps, "↑"), cls: "text-chart-ul-text tabular-nums" },
    { k: "Downloaded", v: formatBytes(client.rx_bytes), cls: "text-chart-dl-text tabular-nums" },
    { k: "Uploaded", v: formatBytes(client.tx_bytes), cls: "text-chart-ul-text tabular-nums" },
    { k: "Session Uptime", v: formatDurationShort(client.connected_s), cls: "tabular-nums" },
    {
      k: "Rate Limit",
      v: client.rate_limit_mbps ? `${client.rate_limit_mbps} Mbps` : "Unlimited",
      cls: "tabular-nums",
    },
    { k: "Firewall State", v: client.blocked ? "Paused" : "Allowed", cls: "" },
  ];

  return (
    <SectionCard
      title="Client Detail"
      className="lg:sticky lg:top-6"
      headerRight={
        <>
          <Button
            type="button"
            variant="outline"
            size="icon"
            aria-label="Edit client name and icon"
            aria-expanded={editing}
            onClick={startEditing}
          >
            <Pencil className="size-4" strokeWidth={1.75} aria-hidden="true" />
          </Button>
          <Button
            type="button"
            variant="outline"
            size="icon"
            aria-label="Close client detail"
            onClick={onClose}
          >
            <X className="size-4" strokeWidth={1.75} aria-hidden="true" />
          </Button>
        </>
      }
      footer={
        <Button
          type="button"
          variant={client.blocked ? "default" : "outline"}
          disabled={isBlocking}
          onClick={onToggleBlock}
          className="w-full"
        >
          {isBlocking
            ? client.blocked
              ? "Resuming…"
              : "Pausing…"
            : client.blocked
              ? "Resume Client Internet"
              : "Pause Client Internet"}
        </Button>
      }
    >
      <div className="flex items-center gap-3">
        <ClientIcon category={client.category} icon={client.icon} blocked={client.blocked} size="lg" />
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-semibold text-foreground">{client.name}</div>
          <div className="truncate text-[0.8125rem] text-muted-foreground">
            {identitySub ? `${identitySub} · ` : ""}
            {formatConnectionLabel(client.connection)} ·{" "}
            <span className="tabular-mono">{client.interface}</span>
          </div>
        </div>
      </div>

      {editing && (
        <>
          <Separator />
          <div className="space-y-3">
            <TextField
              id="client-edit-name"
              label="Display Name"
              value={draftName}
              maxLength={64}
              onChange={(e) => setDraftName(e.target.value)}
              placeholder="Enter device name"
            />

            <div className="space-y-1.5">
              <div className="text-[0.8125rem] font-medium text-foreground">Device Icon</div>
              <div className="grid grid-cols-5 gap-1.5">
                {CLIENT_ICON_OPTIONS.map((opt) => {
                  const active = draftIcon === opt.key;
                  return (
                    <button
                      key={opt.key}
                      type="button"
                      aria-label={opt.label}
                      aria-pressed={active}
                      title={opt.label}
                      onClick={() => setDraftIcon(opt.key)}
                      className={cn(
                        "flex min-h-11 items-center justify-center rounded-lg border transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        active
                          ? "border-primary bg-primary/12 text-primary-text"
                          : "border-border bg-transparent text-muted-foreground hover:bg-muted/60 hover:text-foreground",
                      )}
                    >
                      <ClientDeviceGlyph category={opt.category} icon={opt.key} className="size-4" />
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="space-y-1.5">
              <TextField
                id="client-rate-limit"
                label="Rate Limit (Mbps)"
                inputMode="numeric"
                value={draftRateLimit}
                onChange={(e) => {
                  setDraftRateLimit(e.target.value);
                  setRateLimitError(null);
                }}
                placeholder="Unlimited (0 or blank, 1..1000)"
                className="tabular-nums"
              />
              <FormError message={rateLimitError} className="font-medium" />
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button
                type="button"
                disabled={isUpdating || draftName.trim().length === 0}
                onClick={() => void handleSave()}
              >
                {isUpdating ? "Saving…" : "Save"}
              </Button>
              <Button
                type="button"
                variant="outline"
                disabled={isUpdating}
                onClick={() => {
                  setDraftName(client.name);
                  setDraftIcon(resolveClientIconKey(client.category, client.icon));
                  setEditing(false);
                }}
              >
                Cancel
              </Button>
              {client.custom_name && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={isUpdating}
                  onClick={async () => {
                    await onUpdate({ reset: true });
                    setEditing(false);
                  }}
                  className="gap-1.5"
                >
                  <RotateCcw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                  <span>Reset to Auto</span>
                </Button>
              )}
            </div>
          </div>
        </>
      )}

      <Separator />
      <dl className="grid grid-cols-2 gap-x-4 gap-y-3 text-[0.8125rem]">
        {details.map((item) => (
          <div key={item.k} className="min-w-0">
            <dt className="text-muted-foreground">{item.k}</dt>
            <dd className={cn("font-medium text-foreground", item.cls)}>{item.v}</dd>
          </div>
        ))}
      </dl>
      {onChangeVpnPolicy && (
        <>
          <Separator />
          <SelectField
            id="client-vpn-policy"
            label="VPN Routing Policy"
            value={vpnPolicy}
            disabled={isUpdatingVpnPolicy}
            onChange={(e) => onChangeVpnPolicy(e.target.value as VpnPolicyTarget)}
          >
            {CLIENT_VPN_POLICY_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </SelectField>
        </>
      )}
    </SectionCard>
  );
}
