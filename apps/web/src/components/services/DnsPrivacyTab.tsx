import { useQuery } from "@tanstack/react-query";
import { ShieldCheck } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { DohProvider } from "@/api/types";
import { SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { AdblockCard } from "@/components/services/AdblockCard";
import { KeyValueGrid, QueryState, SectionCard } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";

export function DnsPrivacyTab({ onToast }: { onToast: (msg: string) => void }) {
  const dohQuery = useQuery({ queryKey: ["services-doh"], queryFn: routerApi.getDoh });
  const [enabled, setEnabled] = useState(true);
  const [provider, setProvider] = useState<DohProvider>("cloudflare");
  const [nextdnsId, setNextdnsId] = useState("");
  const [customUrl, setCustomUrl] = useState("");

  useEffect(() => {
    const d = dohQuery.data;
    if (!d) return;
    setEnabled(d.enabled);
    setProvider(d.provider);
    setNextdnsId(d.nextdns_profile_id ?? "");
    setCustomUrl(d.custom_url ?? "");
  }, [dohQuery.data]);

  const updateMut = useApiMutation({
    mutationFn: routerApi.updateDoh,
    cacheKey: ["services-doh"],
    invalidate: [["status"]],
    onSuccess: () => onToast("DoH resolver settings saved."),
    onToast,
    errorFallback: "Failed to save DoH settings.",
  });

  const data = dohQuery.data;
  const hitRatePct =
    data && data.queries_total > 0
      ? `${((data.cache_hits / data.queries_total) * 100).toFixed(1)}%`
      : data
        ? "0.0%"
        : "--";

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (provider === "nextdns" && !nextdnsId.trim()) return onToast("Enter a NextDNS profile ID.");
    if (provider === "custom" && !customUrl.trim()) return onToast("Enter a custom DoH endpoint URL.");
    updateMut.mutate({
      enabled,
      provider,
      nextdns_profile_id: provider === "nextdns" ? nextdnsId.trim() : null,
      custom_url: provider === "custom" ? customUrl.trim() : null,
    });
  };

  return (
    <div className="space-y-5">
      <SectionCard
        icon={ShieldCheck}
        title="DNS-over-HTTPS"
        hint="Encrypts all domain lookups from connected devices so your mobile carrier cannot inspect or intercept which sites you visit."
      >
        <QueryState
          isPending={dohQuery.isPending}
          isError={dohQuery.isError}
          hasData={Boolean(data)}
          loadingLabel="Loading DoH resolver configuration…"
          errorLabel="Unable to load DoH settings."
          onRetry={() => void dohQuery.refetch()}
        >
          <form onSubmit={handleSubmit} className="space-y-4">
            <SwitchRow
              id="doh-enabled-switch"
              label="Enable Local DoH Proxy"
              hint="Encrypts website lookups from your connected devices."
              checked={enabled}
              onCheckedChange={setEnabled}
              className="border-y border-border"
            />
            {enabled && (
              <>
                <SelectField
                  id="doh-provider"
                  label="Upstream Provider"
                  fieldClassName="sm:max-w-xs"
                  value={provider}
                  onChange={(e) => setProvider(e.target.value as DohProvider)}
                >
                  <option value="cloudflare">Cloudflare (1.1.1.1)</option>
                  <option value="quad9">Quad9 (9.9.9.9)</option>
                  <option value="nextdns">NextDNS Profile</option>
                  <option value="custom">Custom DoH Endpoint</option>
                </SelectField>
                {provider === "nextdns" && (
                  <TextField
                    id="doh-nextdns"
                    label="NextDNS Profile ID"
                    fieldClassName="sm:max-w-xs"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    value={nextdnsId}
                    onChange={(e) => setNextdnsId(e.target.value)}
                    placeholder="abc123"
                    className="tabular-mono"
                  />
                )}
                {provider === "custom" && (
                  <TextField
                    id="doh-custom-url"
                    label="Custom DoH Endpoint (HTTPS)"
                    fieldClassName="sm:max-w-md"
                    type="url"
                    inputMode="url"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    value={customUrl}
                    onChange={(e) => setCustomUrl(e.target.value)}
                    placeholder="https://dns.example.test/dns-query"
                    className="tabular-mono"
                  />
                )}
              </>
            )}
            <div className="flex justify-end">
              <Button type="submit" disabled={updateMut.isPending} className="px-5">
                {updateMut.isPending ? "Saving…" : "Save DoH Config"}
              </Button>
            </div>
          </form>
        </QueryState>

        <TechnicalDisclosure title="Resolver Stats">
          <KeyValueGrid
            items={[
              { label: "Total Queries", value: data ? data.queries_total : "--", nums: true },
              {
                label: "Cache Hit Rate",
                value: <span className="text-status-good">{hitRatePct}</span>,
                nums: true,
              },
              {
                label: "Cache Occupancy",
                value: data ? `${data.cache_size} / ${data.cache_capacity}` : "--",
                nums: true,
              },
              { label: "Upstream Errors", value: data ? data.upstream_errors : "--", nums: true },
            ]}
          />
        </TechnicalDisclosure>
      </SectionCard>

      <AdblockCard onToast={onToast} />
    </div>
  );
}
