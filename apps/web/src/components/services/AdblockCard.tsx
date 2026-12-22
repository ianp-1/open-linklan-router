import { useQuery } from "@tanstack/react-query";
import { ShieldBan } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import { Field, SwitchRow } from "@/components/form-primitives";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes } from "@/lib/format";
import { formatTimeShort } from "@/lib/sse";

const TEXTAREA_CLS =
  "w-full rounded-lg border border-input bg-background px-3 py-2 text-[0.8125rem] text-foreground placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring tabular-mono";

const parseDomainList = (raw: string) => [
  ...new Set(
    raw
      .split(/[\n,\s]+/)
      .map((s) => s.trim().toLowerCase())
      .filter(Boolean),
  ),
];

export function AdblockCard({ onToast }: { onToast: (msg: string) => void }) {
  const adblockQuery = useQuery({ queryKey: ["services-adblock"], queryFn: routerApi.getAdblock });
  const [enabled, setEnabled] = useState(false);
  const [localLanDns, setLocalLanDns] = useState(true);
  const [customDeny, setCustomDeny] = useState("");
  const [customAllow, setCustomAllow] = useState("");

  useEffect(() => {
    const ab = adblockQuery.data;
    if (!ab) return;
    setEnabled(ab.enabled);
    setLocalLanDns(ab.local_lan_dns);
    setCustomDeny(ab.custom_deny.join("\n"));
    setCustomAllow(ab.custom_allow.join("\n"));
  }, [adblockQuery.data]);

  const updateMut = useApiMutation({
    mutationFn: routerApi.updateAdblock,
    cacheKey: ["services-adblock"],
    onSuccess: () => onToast("DNS ad-blocker and .lan settings saved."),
    onToast,
    errorFallback: "Failed to save ad-blocker settings.",
  });

  const data = adblockQuery.data;
  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    updateMut.mutate({
      enabled,
      local_lan_dns: localLanDns,
      custom_deny: parseDomainList(customDeny),
      custom_allow: parseDomainList(customAllow),
    });
  };

  return (
    <SectionCard
      icon={ShieldBan}
      title="Ad & Tracker Blocker"
      hint="Opt-in in-memory DNS sinkhole bounded by a strict RSS memory cap, plus automatic .lan local hostname resolution for connected devices."
      headerRight={
        data && (
          <StatusBadge tone={data.enabled ? "good" : "neutral"} label={data.enabled ? "Active" : "Off"} />
        )
      }
      query={adblockQuery}
      loadingLabel="Loading ad-blocker status…"
      errorLabel="Unable to load ad-blocker settings."
    >
      {data && (
        <KeyValueGrid
          items={[
            { label: "Queries Blocked", value: data.queries_blocked.toLocaleString(), nums: true },
            { label: "Blocklist Entries", value: data.blocklist_entries.toLocaleString(), nums: true },
            {
              label: "Memory / Cap",
              value: `${formatBytes(data.estimated_rss_bytes)} / ${formatBytes(data.max_rss_bytes)}`,
              nums: true,
            },
            {
              label: "Updated",
              value: data.last_updated_at ? formatTimeShort(data.last_updated_at) : "--",
              nums: true,
            },
          ]}
        />
      )}

      <form onSubmit={handleSubmit} className="space-y-4">
        <div className="divide-y divide-border border-y border-border">
          <SwitchRow
            id="adblock-enabled-switch"
            label="Enable On-Device Ad & Tracker Blocker"
            hint="Blocks ad and tracker domains inside the local DNS resolver before forwarding."
            checked={enabled}
            onCheckedChange={setEnabled}
          />
          <SwitchRow
            id="adblock-lan-dns-switch"
            label="Resolve .lan Local Hostnames"
            hint="Maps connected DHCP clients to <hostname>.lan on your private network."
            checked={localLanDns}
            onCheckedChange={setLocalLanDns}
          />
        </div>

        <TechnicalDisclosure
          title="Custom Allow & Deny Domain Lists"
          summary={
            data ? `${data.custom_deny.length} denied · ${data.custom_allow.length} allowed` : undefined
          }
          className="border-t-0 pt-0"
        >
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field id="adblock-custom-deny" label="Custom Deny Domains (one per line)">
              <textarea
                id="adblock-custom-deny"
                rows={4}
                value={customDeny}
                onChange={(e) => setCustomDeny(e.target.value)}
                placeholder={"ads.example.test\ntracker.example.test"}
                spellCheck={false}
                className={TEXTAREA_CLS}
              />
            </Field>
            <Field id="adblock-custom-allow" label="Custom Allow Domains (whitelist)">
              <textarea
                id="adblock-custom-allow"
                rows={4}
                value={customAllow}
                onChange={(e) => setCustomAllow(e.target.value)}
                placeholder="analytics.trusted.test"
                spellCheck={false}
                className={TEXTAREA_CLS}
              />
            </Field>
          </div>
        </TechnicalDisclosure>

        <div className="flex justify-end">
          <Button type="submit" disabled={updateMut.isPending} className="px-5">
            {updateMut.isPending ? "Saving…" : "Save Ad-Blocker Settings"}
          </Button>
        </div>
      </form>
    </SectionCard>
  );
}
