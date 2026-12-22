import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, Download, RefreshCw } from "lucide-react";
import { routerApi } from "@/api/client";
import { copyWithToast, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { downloadJsonFile } from "@/lib/format";

export function DiagnosticsBundleCard({ onToast }: { onToast: (msg: string) => void }) {
  const queryClient = useQueryClient();
  const bundleQuery = useQuery({ queryKey: ["diagnostics-bundle"], queryFn: routerApi.getDiagnosticsBundle });
  const bundle = bundleQuery.data;

  const handleExport = () => {
    if (!bundle) return;
    downloadJsonFile(bundle, `open-linklan-diagnostics-${bundle.generated_at.slice(0, 10)}.json`);
    onToast("Exported redacted diagnostics JSON.");
  };

  return (
    <SectionCard
      className="min-w-0"
      title="Redacted Diagnostics Bundle"
      headerRight={
        <StatusBadge
          tone={bundle?.redacted ? "good" : "neutral"}
          label={bundle?.redacted ? "PII Redacted" : "Pending"}
        />
      }
      contentClassName="min-w-0 space-y-4 text-[0.8125rem]"
      query={bundleQuery}
      errorLabel="Unable to load diagnostics bundle."
    >
      <div className="space-y-3">
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => {
              void bundleQuery.refetch();
              void queryClient.invalidateQueries({ queryKey: ["health"] });
            }}
            className="gap-1.5"
          >
            <RefreshCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>Refresh</span>
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={!bundle}
            onClick={() =>
              bundle &&
              void copyWithToast(JSON.stringify(bundle, null, 2), "Diagnostics bundle copied.", onToast)
            }
            className="gap-1.5"
          >
            <Copy className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>Copy</span>
          </Button>
          <Button type="button" size="sm" disabled={!bundle} onClick={handleExport} className="gap-1.5">
            <Download className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>Export</span>
          </Button>
        </div>
        <TechnicalDisclosure title="View Raw Logs & Rules">
          <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-3 text-muted-foreground tabular-nums">
              <span>rild timeouts: {bundle?.rild_error_counts.timeout ?? 0}</span>
              <span>desync reconnects: {bundle?.rild_error_counts.desync_reconnect ?? 0}</span>
              <span>CME 100: {bundle?.rild_error_counts.cme_100 ?? 0}</span>
            </div>
            <pre className="max-h-56 w-full max-w-full overflow-x-auto overflow-y-auto whitespace-pre-wrap break-words border-t border-border pt-3 text-[0.8125rem] leading-relaxed text-muted-foreground tabular-mono">
              {bundle
                ? [...bundle.ip_rules, ...bundle.iptables_diff, ...bundle.recent_logs].join("\n")
                : "Loading diagnostics snapshot…"}
            </pre>
          </div>
        </TechnicalDisclosure>
      </div>
    </SectionCard>
  );
}
