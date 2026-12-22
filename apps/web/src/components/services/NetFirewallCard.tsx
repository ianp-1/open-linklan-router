import { skipToken, useQuery } from "@tanstack/react-query";
import { Plus, Shield, X } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { components } from "@/api/schema";
import type { BootstrapSnapshot, RouterStatus } from "@/api/types";
import { FormError, SwitchRow, TextField } from "@/components/form-primitives";
import {
  deriveIpv4HostPlaceholder,
  MAX_CUSTOM_DNS_SERVERS,
  validateBlocklistAdd,
  validateCustomDnsAdd,
  validateDmzHost,
} from "@/components/services/netFirewallHelpers";
import { PortForwardsDisclosure } from "@/components/services/PortForwardsDisclosure";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";

type PortForwardRule = components["schemas"]["PortForwardRule"];

function ChipListEditor({
  title,
  countText,
  items,
  inputValue,
  onInputChange,
  onAdd,
  onRemove,
  addLabel,
  addDisabled,
  ariaLabel,
  placeholder,
  emptyText,
  removePrefix,
  className,
}: {
  title: string;
  countText?: string;
  items: string[];
  inputValue: string;
  onInputChange: (v: string) => void;
  onAdd: () => void;
  onRemove: (item: string) => void;
  addLabel: string;
  addDisabled?: boolean;
  ariaLabel: string;
  placeholder: string;
  emptyText: string;
  removePrefix: string;
  className?: string;
}) {
  return (
    <div className={className ? `space-y-2 ${className}` : "space-y-2"}>
      <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
        <span className="font-medium text-foreground">{title}</span>
        {countText && <span className="text-muted-foreground tabular-nums">{countText}</span>}
      </div>
      <div className="flex gap-2 sm:max-w-md">
        <Input
          value={inputValue}
          onChange={(e) => onInputChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              onAdd();
            }
          }}
          aria-label={ariaLabel}
          placeholder={placeholder}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          className="min-w-0 flex-1 tabular-mono"
        />
        <Button
          type="button"
          variant="outline"
          disabled={addDisabled}
          onClick={onAdd}
          className="shrink-0 gap-1"
        >
          <Plus className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
          <span>{addLabel}</span>
        </Button>
      </div>
      {items.length === 0 ? (
        <p className="text-[0.8125rem] text-muted-foreground">{emptyText}</p>
      ) : (
        <div className="flex flex-wrap gap-2">
          {items.map((entry) => (
            <Badge
              key={entry}
              className="gap-1 py-0 pr-0 pl-3 tabular-mono sm:gap-1.5 sm:py-0.5 sm:pr-1 sm:pl-2.5"
            >
              <span>{entry}</span>
              <button
                type="button"
                aria-label={`${removePrefix} ${entry}`}
                onClick={() => onRemove(entry)}
                className="inline-flex min-h-11 min-w-11 items-center justify-center rounded-full hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-7 sm:min-w-7"
              >
                <X className="size-3.5 sm:size-3" strokeWidth={2} aria-hidden="true" />
              </button>
            </Badge>
          ))}
        </div>
      )}
    </div>
  );
}

export function NetFirewallCard({ onToast }: { onToast: (msg: string) => void }) {
  const netQuery = useQuery({ queryKey: ["net-config"], queryFn: routerApi.getNetConfig });
  const fwQuery = useQuery({ queryKey: ["net-firewall"], queryFn: routerApi.getUserFirewall });
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const liveLanIp = statusQuery.data?.lan_ip ?? bootstrapQuery.data?.status.lan_ip ?? null;
  const dmzPlaceholder = deriveIpv4HostPlaceholder(liveLanIp, 50, "198.51.100.50");

  const [ipv6Tether, setIpv6Tether] = useState(true);
  const [customDns, setCustomDns] = useState<string[]>([]);
  const [dnsInput, setDnsInput] = useState("");
  const [netError, setNetError] = useState<string | null>(null);

  const [fwEnabled, setFwEnabled] = useState(true);
  const [dmzHost, setDmzHost] = useState("");
  const [blocklist, setBlocklist] = useState<string[]>([]);
  const [blockInput, setBlockInput] = useState("");
  const [portForwards, setPortForwards] = useState<PortForwardRule[]>([]);
  const [fwError, setFwError] = useState<string | null>(null);

  useEffect(() => {
    if (!netQuery.data) return;
    setIpv6Tether(netQuery.data.ipv6_tether_enabled);
    setCustomDns(netQuery.data.custom_dns_servers);
  }, [netQuery.data]);

  useEffect(() => {
    if (!fwQuery.data) return;
    setFwEnabled(fwQuery.data.firewall_enabled);
    setDmzHost(fwQuery.data.dmz_host ?? "");
    setBlocklist(fwQuery.data.ip_blocklist);
    setPortForwards(fwQuery.data.port_forwards);
  }, [fwQuery.data]);

  const netMut = useApiMutation({
    mutationFn: routerApi.updateNetConfig,
    cacheKey: ["net-config"],
    onSuccess: () => {
      setNetError(null);
      onToast("Network configuration saved.");
    },
    onToast,
    errorFallback: "Failed to save network configuration.",
  });

  const fwMut = useApiMutation({
    mutationFn: routerApi.updateUserFirewall,
    cacheKey: ["net-firewall"],
    onSuccess: () => {
      setFwError(null);
      onToast("Firewall rules saved.");
    },
    onToast,
    errorFallback: "Failed to save firewall rules.",
  });

  const handleAddDns = () => {
    setNetError(null);
    const checked = validateCustomDnsAdd(dnsInput, customDns);
    if (!checked.ok) return setNetError(checked.error);
    setCustomDns((prev) => [...prev, checked.value]);
    setDnsInput("");
  };

  const handleSaveNet = (e: FormEvent) => {
    e.preventDefault();
    setNetError(null);
    netMut.mutate({ ipv6_tether_enabled: ipv6Tether, custom_dns_servers: customDns });
  };

  const handleAddBlock = () => {
    setFwError(null);
    const checked = validateBlocklistAdd(blockInput, blocklist);
    if (!checked.ok) return setFwError(checked.error);
    setBlocklist((prev) => [...prev, checked.value]);
    setBlockInput("");
  };

  const handleSaveFirewall = (e: FormEvent) => {
    e.preventDefault();
    setFwError(null);
    const dmz = validateDmzHost(dmzHost);
    if (!dmz.ok) return setFwError(dmz.error);
    fwMut.mutate({
      firewall_enabled: fwEnabled,
      dmz_host: dmz.value,
      ip_blocklist: blocklist,
      port_forwards: portForwards,
    });
  };

  const dmzBlockSummary =
    [dmzHost.trim() ? "DMZ set" : null, blocklist.length > 0 ? `${blocklist.length} blocked` : null]
      .filter(Boolean)
      .join(" · ") || "None";

  return (
    <div className="space-y-5">
      <SectionCard
        icon={Shield}
        title="IPv6 & Custom DNS"
        hint="Controls IPv6 tethering and plain upstream DNS servers used when DoH is disabled."
        query={netQuery}
        loadingLabel="Loading network configuration…"
        errorLabel="Unable to load network configuration."
      >
        <form onSubmit={handleSaveNet} className="space-y-4">
          <SwitchRow
            id="net-ipv6-tether"
            label="Enable IPv6 Tethering"
            hint="Passes IPv6 connectivity to connected LAN and USB clients."
            checked={ipv6Tether}
            onCheckedChange={setIpv6Tether}
            className="border-y border-border"
          />
          <ChipListEditor
            title={`Custom DNS Servers (non-DoH, max ${MAX_CUSTOM_DNS_SERVERS})`}
            countText={`${customDns.length} / ${MAX_CUSTOM_DNS_SERVERS}`}
            items={customDns}
            inputValue={dnsInput}
            onInputChange={setDnsInput}
            onAdd={handleAddDns}
            onRemove={(ip) => setCustomDns((prev) => prev.filter((item) => item !== ip))}
            addLabel="Add"
            addDisabled={customDns.length >= MAX_CUSTOM_DNS_SERVERS}
            ariaLabel="Add custom DNS server IP"
            placeholder="1.1.1.1 or 2606:4700:4700::1111"
            emptyText="No custom DNS servers configured. Uses carrier or DHCP defaults."
            removePrefix="Remove DNS server"
          />
          <FormError message={netError} className="font-medium" />
          <div className="flex justify-end">
            <Button type="submit" disabled={netMut.isPending}>
              {netMut.isPending ? "Saving..." : "Save Network Config"}
            </Button>
          </div>
        </form>
      </SectionCard>

      <SectionCard
        icon={Shield}
        title="Firewall & Port Forwarding"
        headerRight={
          <StatusBadge
            tone={fwEnabled ? "good" : "warn"}
            label={fwEnabled ? "Firewall On" : "Firewall Off"}
          />
        }
        query={fwQuery}
        loadingLabel="Loading firewall rules…"
        errorLabel="Unable to load firewall configuration."
      >
        <form onSubmit={handleSaveFirewall} className="space-y-3">
          <SwitchRow
            id="fw-enabled"
            label="Enable User Firewall Rules"
            hint="Applies IP blocklist, DMZ forwarding, and port forward rules on WAN."
            checked={fwEnabled}
            onCheckedChange={setFwEnabled}
            className="border-y border-border"
          />

          <TechnicalDisclosure
            title="DMZ & IP Blocklist"
            summary={dmzBlockSummary}
            className="border-t-0 pt-0"
          >
            <div className="space-y-4">
              <TextField
                id="fw-dmz-host"
                label="DMZ Host IPv4 (optional)"
                hint="Forwards unsolicited inbound traffic to a single LAN host when set."
                fieldClassName="sm:max-w-xs"
                value={dmzHost}
                onChange={(e) => setDmzHost(e.target.value)}
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                placeholder={dmzPlaceholder}
                className="tabular-mono"
              />
              <ChipListEditor
                title="IP Blocklist"
                items={blocklist}
                inputValue={blockInput}
                onInputChange={setBlockInput}
                onAdd={handleAddBlock}
                onRemove={(entry) => setBlocklist((prev) => prev.filter((item) => item !== entry))}
                addLabel="Block"
                ariaLabel="Add IP or CIDR to blocklist"
                placeholder="203.0.113.10 or 198.51.100.0/24"
                emptyText="No blocked IP addresses."
                removePrefix="Remove blocked address"
                className="border-t border-border pt-3"
              />
            </div>
          </TechnicalDisclosure>

          <PortForwardsDisclosure
            portForwards={portForwards}
            lanIp={liveLanIp}
            onChange={setPortForwards}
            onError={setFwError}
          />
          <FormError message={fwError} className="font-medium" />
          <div className="flex justify-end pt-1">
            <Button type="submit" disabled={fwMut.isPending}>
              {fwMut.isPending ? "Saving..." : "Save Firewall Rules"}
            </Button>
          </div>
        </form>
      </SectionCard>
    </div>
  );
}
