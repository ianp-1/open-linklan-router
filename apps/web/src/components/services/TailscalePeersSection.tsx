import { Check, Compass, Copy, Globe, Laptop, Search, Server, Smartphone } from "lucide-react";
import { useMemo, useState } from "react";
import type { TailscalePeer } from "@/api/types";
import { copyWithToast, SectionCard, SegmentedControl, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

type DeviceFilter = "all" | "online" | "exit";

const DEVICE_FILTERS = [
  { id: "all", label: "All" },
  { id: "online", label: "Online" },
  { id: "exit", label: "Exit Nodes" },
] as const;

const isExitMatch = (p: TailscalePeer, id: string | null) => p.id === id || p.hostname === id;

function PeerOsIcon({ os }: { os: string | null | undefined }) {
  const lower = (os ?? "").toLowerCase();
  const Icon =
    lower.includes("ios") || lower.includes("android")
      ? Smartphone
      : lower.includes("linux")
        ? Server
        : Laptop;
  return <Icon className="size-4" strokeWidth={1.75} />;
}

function SearchBox({
  value,
  onChange,
  placeholder,
  ariaLabel,
  className,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder: string;
  ariaLabel: string;
  className?: string;
}) {
  return (
    <div className={cn("relative", className)}>
      <Search
        className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
        aria-hidden="true"
      />
      <Input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        aria-label={ariaLabel}
        className="pl-9"
      />
    </div>
  );
}

export function TailscaleExitNodeCard({
  peers,
  exitNodeEnabled,
  exitNodeId,
  running,
  disabled,
  onSelectExitNode,
}: {
  peers: TailscalePeer[];
  exitNodeEnabled: boolean;
  exitNodeId: string | null;
  running: boolean;
  disabled: boolean;
  onSelectExitNode: (exitNodeId: string | null) => void;
}) {
  const exitOptions = useMemo(() => {
    return peers
      .filter((p) => p.exit_node_option || p.is_exit_node)
      .sort((a, b) => {
        const aSel = exitNodeEnabled && isExitMatch(a, exitNodeId);
        const bSel = exitNodeEnabled && isExitMatch(b, exitNodeId);
        if (aSel !== bSel) return aSel ? -1 : 1;
        if (a.online !== b.online) return a.online ? -1 : 1;
        return a.hostname.localeCompare(b.hostname);
      });
  }, [peers, exitNodeEnabled, exitNodeId]);

  const hasCustomSelection =
    exitNodeEnabled && Boolean(exitNodeId) && !exitOptions.some((p) => isExitMatch(p, exitNodeId));
  const [customInput, setCustomInput] = useState(hasCustomSelection ? (exitNodeId ?? "") : "");
  const [exitQuery, setExitQuery] = useState("");
  const isNoneSelected = !exitNodeEnabled || !exitNodeId;
  const activePeer = exitOptions.find((p) => exitNodeEnabled && isExitMatch(p, exitNodeId));

  const visibleExitOptions = useMemo(() => {
    const q = exitQuery.trim().toLowerCase();
    if (!q) return exitOptions;
    return exitOptions.filter((p) =>
      `${p.hostname} ${p.tailscale_ip} ${p.os ?? ""} ${p.relay ?? ""}`.toLowerCase().includes(q),
    );
  }, [exitOptions, exitQuery]);

  const rowCls = (selected: boolean) =>
    cn(
      "flex min-h-12 w-full cursor-pointer items-center justify-between gap-3 px-2.5 py-3 text-left transition-colors hover:bg-accent/45 focus-within:outline-2 focus-within:outline-ring",
      selected && "bg-primary/6",
      disabled && "cursor-not-allowed opacity-60",
    );

  return (
    <SectionCard
      icon={Compass}
      title="Exit Node"
      className="h-full"
      contentClassName="flex-1 space-y-3"
      headerRight={
        <StatusBadge
          tone={exitNodeEnabled && exitNodeId ? "accent" : "neutral"}
          label={activePeer ? activePeer.hostname : exitNodeEnabled && exitNodeId ? exitNodeId : "Direct"}
        />
      }
      footerClassName="block pt-3"
      footer={
        <TechnicalDisclosure
          title="Custom Exit Node ID"
          defaultOpen={hasCustomSelection}
          className="border-t-0 pt-0"
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              onSelectExitNode(customInput.trim() || null);
            }}
            className="flex flex-col gap-2 sm:flex-row"
          >
            <Input
              value={customInput}
              onChange={(e) => setCustomInput(e.target.value)}
              placeholder="node_exit_01 or hostname"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              aria-label="Custom exit node ID or hostname"
              className="flex-1 tabular-mono"
            />
            <Button type="submit" variant="outline" disabled={disabled}>
              Use Node
            </Button>
          </form>
        </TechnicalDisclosure>
      }
    >
      {exitOptions.length > 3 && (
        <SearchBox
          value={exitQuery}
          onChange={setExitQuery}
          placeholder="Filter exit nodes…"
          ariaLabel="Filter exit nodes"
        />
      )}

      <fieldset className="max-h-[260px] divide-y divide-border overflow-y-auto border-y border-border">
        <legend className="sr-only">Tailscale exit node</legend>
        <label className={rowCls(isNoneSelected)}>
          <input
            type="radio"
            name="tailscale-exit-node"
            value=""
            checked={isNoneSelected}
            disabled={disabled}
            onChange={() => onSelectExitNode(null)}
            className="sr-only"
          />
          <div className="flex min-w-0 items-center gap-3">
            <span
              className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground"
              aria-hidden="true"
            >
              <Globe className="size-4" strokeWidth={1.75} />
            </span>
            <div className="min-w-0">
              <div className="text-sm font-medium text-foreground">None (Direct)</div>
              <div className="text-[0.8125rem] text-muted-foreground">Direct active WAN uplink</div>
            </div>
          </div>
          {isNoneSelected && (
            <Check className="size-4 shrink-0 text-primary-text" strokeWidth={2.25} aria-hidden="true" />
          )}
        </label>

        {visibleExitOptions.map((peer) => {
          const selected = exitNodeEnabled && isExitMatch(peer, exitNodeId);
          return (
            <label key={peer.id} className={rowCls(selected)}>
              <input
                type="radio"
                name="tailscale-exit-node"
                value={peer.id}
                checked={selected}
                disabled={disabled}
                onChange={() => onSelectExitNode(peer.id)}
                className="sr-only"
              />
              <div className="flex min-w-0 items-center gap-3">
                <span
                  className={cn(
                    "size-2 shrink-0 rounded-full",
                    peer.online ? "bg-status-good" : "bg-muted-foreground/45",
                  )}
                  aria-hidden="true"
                />
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-medium text-foreground">{peer.hostname}</span>
                    {peer.os && <span className="text-[0.8125rem] text-muted-foreground">{peer.os}</span>}
                    {peer.relay && (
                      <span className="text-[0.8125rem] uppercase text-muted-foreground">{peer.relay}</span>
                    )}
                  </div>
                  <div className="text-[0.8125rem] text-muted-foreground tabular-mono">
                    {peer.tailscale_ip}
                  </div>
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {!peer.online && <span className="text-[0.8125rem] text-muted-foreground">Offline</span>}
                {selected && (
                  <Check className="size-4 text-primary-text" strokeWidth={2.25} aria-hidden="true" />
                )}
              </div>
            </label>
          );
        })}

        {exitQuery.trim() && visibleExitOptions.length === 0 && (
          <p className="px-2.5 py-3 text-[0.8125rem] text-muted-foreground">
            No exit nodes match &ldquo;{exitQuery.trim()}&rdquo;.
          </p>
        )}
      </fieldset>

      {!running && (
        <p className="text-[0.8125rem] text-muted-foreground">
          Connect Tailscale above to discover live exit nodes from your tailnet.
        </p>
      )}
    </SectionCard>
  );
}

export function TailscaleDevicesCard({
  peers,
  running,
  onToast,
}: {
  peers: TailscalePeer[];
  running: boolean;
  onToast: (msg: string) => void;
}) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<DeviceFilter>("all");
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return peers.filter((p) => {
      if (filter === "online" && !p.online) return false;
      if (filter === "exit" && !p.exit_node_option && !p.is_exit_node) return false;
      return (
        !q || `${p.hostname} ${p.tailscale_ip} ${p.dns_name ?? ""} ${p.os ?? ""}`.toLowerCase().includes(q)
      );
    });
  }, [peers, query, filter]);

  const hasActiveFilter = Boolean(query.trim()) || filter !== "all";
  const reset = () => {
    setQuery("");
    setFilter("all");
  };

  return (
    <SectionCard
      title="Network Devices"
      headerRight={
        <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
          {peers.filter((p) => p.online).length} of {peers.length} online
        </span>
      }
      footerClassName="border-t-0 pt-0 text-[0.8125rem] text-muted-foreground tabular-nums"
      footer={
        peers.length > 0 && (
          <>
            <span>
              Showing {filtered.length} of {peers.length} {peers.length === 1 ? "device" : "devices"}
            </span>
            {hasActiveFilter && (
              <Button type="button" variant="ghost" size="sm" onClick={reset}>
                Reset Filter
              </Button>
            )}
          </>
        )
      }
    >
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <SearchBox
          value={query}
          onChange={setQuery}
          placeholder="Search devices, IPs, or OS"
          ariaLabel="Search tailnet devices"
          className="flex-1"
        />
        <SegmentedControl
          mode="tablist"
          ariaLabel="Filter network devices"
          options={DEVICE_FILTERS}
          value={filter}
          onChange={setFilter}
        />
      </div>

      {!running && peers.length === 0 ? (
        <p className="py-3 text-sm text-muted-foreground">
          Tailscale is stopped. Turn on the tailnet toggle above to see devices in your network.
        </p>
      ) : filtered.length === 0 ? (
        <div className="flex flex-wrap items-center justify-between gap-2 py-3 text-sm text-muted-foreground">
          <span>No tailnet devices match your filter.</span>
          <Button type="button" variant="outline" onClick={reset}>
            Clear Filter
          </Button>
        </div>
      ) : (
        <div className="max-h-[380px] divide-y divide-border overflow-y-auto border-y border-border pr-1">
          {filtered.map((peer) => (
            <div key={peer.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
              <div className="flex min-w-0 flex-1 items-center gap-3">
                <span
                  className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted/70 text-foreground"
                  aria-hidden="true"
                >
                  <PeerOsIcon os={peer.os} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex min-w-0 items-center gap-2">
                    <span
                      className={cn(
                        "size-2 shrink-0 rounded-full",
                        peer.online ? "bg-status-good" : "bg-muted-foreground/45",
                      )}
                      aria-hidden="true"
                    />
                    <span className="truncate text-sm font-medium text-foreground">{peer.hostname}</span>
                    {peer.is_exit_node ? (
                      <StatusBadge tone="accent" label="Active Exit" className="shrink-0" />
                    ) : peer.exit_node_option ? (
                      <StatusBadge dot={false} label="Exit Option" className="shrink-0" />
                    ) : null}
                  </div>
                  <div className="truncate text-[0.8125rem] text-muted-foreground">
                    {[peer.os ?? "Unknown OS", peer.online ? "Online" : "Offline", peer.relay?.toUpperCase()]
                      .filter(Boolean)
                      .join(" · ")}
                  </div>
                </div>
              </div>
              <Button
                type="button"
                variant="ghost"
                onClick={async () => {
                  if (await copyWithToast(peer.tailscale_ip, `Copied ${peer.hostname} IP.`, onToast)) {
                    setCopiedId(peer.id);
                    setTimeout(() => setCopiedId((cur) => (cur === peer.id ? null : cur)), 1500);
                  }
                }}
                aria-label={`Copy ${peer.hostname} Tailnet IP ${peer.tailscale_ip}`}
                className="gap-1.5 px-2.5 tabular-mono"
              >
                <span>{peer.tailscale_ip}</span>
                {copiedId === peer.id ? (
                  <Check className="size-3.5 text-status-good" aria-hidden="true" />
                ) : (
                  <Copy className="size-3.5 text-muted-foreground" aria-hidden="true" />
                )}
              </Button>
            </div>
          ))}
        </div>
      )}
    </SectionCard>
  );
}
