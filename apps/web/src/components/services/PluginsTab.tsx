import { useQuery } from "@tanstack/react-query";
import {
  Blocks,
  ExternalLink,
  Play,
  Plus,
  RefreshCw,
  RotateCw,
  ScrollText,
  Settings2,
  Square,
  Trash2,
} from "lucide-react";
import { useState } from "react";
import { routerApi } from "@/api/client";
import type { PluginDetail, PluginState } from "@/api/types";
import {
  PluginConfigDialog,
  PluginInstallDialog,
  PluginLogsDialog,
} from "@/components/services/PluginDialogs";
import { SectionCard, StatusBadge, type StatusTone } from "@/components/shared";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { useApiMutation } from "@/hooks/useApiMutation";
import { safeEnumLabel } from "@/lib/sse";

const STATE_TONE: Partial<Record<PluginState, StatusTone>> = {
  running: "good",
  starting: "warn",
  stopping: "warn",
  backoff: "warn",
  failed: "bad",
};

const formatRssMb = (bytes: number | null) =>
  bytes == null || !Number.isFinite(bytes) || bytes < 0 ? "--" : `${(bytes / (1024 * 1024)).toFixed(1)} MB`;

export function PluginsTab({ onToast }: { onToast: (msg: string) => void }) {
  const pluginsQuery = useQuery({ queryKey: ["plugins"], queryFn: routerApi.getPlugins });
  const [installOpen, setInstallOpen] = useState(false);
  const [configPlugin, setConfigPlugin] = useState<PluginDetail | null>(null);
  const [logsPlugin, setLogsPlugin] = useState<PluginDetail | null>(null);
  const [uninstallTarget, setUninstallTarget] = useState<PluginDetail | null>(null);

  const lifecycleMut = useApiMutation({
    mutationFn: ({ id, action }: { id: string; action: "start" | "stop" | "restart" }) =>
      action === "start"
        ? routerApi.startPlugin(id)
        : action === "stop"
          ? routerApi.stopPlugin(id)
          : routerApi.restartPlugin(id),
    invalidate: [["plugins"], ["bootstrap"], ["status"]],
    onSuccess: (detail, vars) => {
      const verb = vars.action === "start" ? "Started" : vars.action === "stop" ? "Stopped" : "Restarted";
      onToast(`${verb} ${detail.manifest.name}.`);
    },
    onToast,
    errorFallback: "Failed to change plugin state.",
  });

  const uninstallMut = useApiMutation({
    mutationFn: (id: string) => routerApi.uninstallPlugin(id),
    invalidate: [["plugins"], ["bootstrap"], ["status"]],
    onSuccess: () => {
      const name = uninstallTarget?.manifest.name ?? "plugin";
      setUninstallTarget(null);
      onToast(`Uninstalled ${name}.`);
    },
    onToast,
    errorFallback: "Failed to uninstall plugin.",
  });

  const plugins = pluginsQuery.data?.plugins ?? [];
  const totalRssBytes = pluginsQuery.data?.total_rss_bytes ?? 0;
  const activeBusyId = lifecycleMut.isPending ? lifecycleMut.variables?.id : null;

  return (
    <div className="space-y-5">
      <SectionCard
        icon={Blocks}
        title={
          <span className="inline-flex flex-wrap items-center gap-2">
            <span>Installed Plugins</span>
            {plugins.length > 0 && (
              <span className="text-[0.8125rem] font-normal text-muted-foreground tabular-nums">
                · {formatRssMb(totalRssBytes)} total
              </span>
            )}
          </span>
        }
        hint="Local sidecar services running inside /data with strict per-plugin memory limits."
        hintLabel="Installed Plugins"
        headerRight={
          <>
            <Button type="button" variant="outline" onClick={() => void pluginsQuery.refetch()}>
              <RefreshCw className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>Refresh</span>
            </Button>
            <Button type="button" onClick={() => setInstallOpen(true)}>
              <Plus className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>Install Manifest</span>
            </Button>
          </>
        }
        contentClassName=""
        query={pluginsQuery}
        loadingLabel="Loading installed plugins…"
        errorLabel="Unable to load plugin runtime status."
      >
        {plugins.length === 0 ? (
          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
            <p className="text-sm text-muted-foreground">No local plugins installed yet.</p>
            <Button type="button" variant="outline" size="sm" onClick={() => setInstallOpen(true)}>
              <Plus className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
              <span>Install Manifest</span>
            </Button>
          </div>
        ) : (
          <div className="divide-y divide-border border-t border-border">
            {plugins.map((plugin) => {
              const { manifest, status } = plugin;
              const isRunning = status.state === "running";
              const canStop = isRunning || status.state === "starting" || status.state === "backoff";
              const hasUiProxy = isRunning && manifest.capabilities.includes("ui_proxy");
              const busy = activeBusyId === manifest.id;
              const rssLimit = status.max_rss_mb ?? manifest.max_rss_mb;
              const runtimeDetails = [
                status.pid != null ? `PID ${status.pid}` : null,
                status.restart_count > 0 ? `Restarts: ${status.restart_count}` : null,
                status.backoff_secs != null ? `Backoff: ${status.backoff_secs}s` : null,
                manifest.capabilities.length > 0 ? `Capabilities: ${manifest.capabilities.join(", ")}` : null,
              ].filter(Boolean);

              return (
                <div key={manifest.id} className="space-y-3 py-4 first:pt-4 last:pb-0">
                  <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                    <div className="min-w-0 space-y-1.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-base font-semibold text-foreground">{manifest.name}</span>
                        <span className="text-[0.8125rem] font-normal text-muted-foreground tabular-nums">
                          v{manifest.version}
                        </span>
                        <StatusBadge
                          tone={STATE_TONE[status.state] ?? "neutral"}
                          label={safeEnumLabel(status.state)}
                        />
                        {status.over_rss_limit && <StatusBadge tone="warn" label="RSS Limit Exceeded" />}
                      </div>
                      {manifest.description && (
                        <p className="text-[0.8125rem] text-muted-foreground">{manifest.description}</p>
                      )}
                      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 pt-0.5 text-[0.8125rem] text-muted-foreground tabular-nums">
                        <span>
                          RSS: {formatRssMb(status.rss_bytes)}
                          {rssLimit != null ? ` / ${rssLimit} MB` : ""}
                        </span>
                        {runtimeDetails.length > 0 && (
                          <span className="tabular-mono">· {runtimeDetails.join(" · ")}</span>
                        )}
                      </div>
                      {status.last_error && (
                        <p className="text-[0.8125rem] text-status-bad">{status.last_error}</p>
                      )}
                    </div>

                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        type="button"
                        variant={canStop ? "outline" : "default"}
                        size="sm"
                        disabled={busy}
                        onClick={() =>
                          lifecycleMut.mutate({ id: manifest.id, action: canStop ? "stop" : "start" })
                        }
                      >
                        {canStop ? (
                          <Square className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        ) : (
                          <Play className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        )}
                        <span>{canStop ? "Stop" : "Start"}</span>
                      </Button>
                      {isRunning && (
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={busy}
                          onClick={() => lifecycleMut.mutate({ id: manifest.id, action: "restart" })}
                        >
                          <RotateCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                          <span>Restart</span>
                        </Button>
                      )}
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => setConfigPlugin(plugin)}
                      >
                        <Settings2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        <span>Config</span>
                      </Button>
                      <Button type="button" variant="outline" size="sm" onClick={() => setLogsPlugin(plugin)}>
                        <ScrollText className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        <span>Logs</span>
                      </Button>
                      {hasUiProxy && (
                        <a
                          href={`/plugins/${encodeURIComponent(manifest.id)}/`}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="inline-flex min-h-11 shrink-0 items-center justify-center gap-1.5 rounded-lg border border-border bg-card px-3 text-[0.8125rem] font-medium whitespace-nowrap text-foreground transition-colors outline-none hover:bg-secondary focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 sm:h-8 sm:min-h-8 dark:bg-secondary dark:hover:bg-secondary/80"
                        >
                          <ExternalLink className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                          <span>Open UI</span>
                        </a>
                      )}
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={uninstallMut.isPending}
                        onClick={() => setUninstallTarget(plugin)}
                        aria-label={`Uninstall ${manifest.name}`}
                        className="border-status-bad/25 text-status-bad hover:bg-status-bad-soft"
                      >
                        <Trash2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        <span>Uninstall</span>
                      </Button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </SectionCard>

      <PluginInstallDialog open={installOpen} onOpenChange={setInstallOpen} onToast={onToast} />
      <PluginConfigDialog plugin={configPlugin} onClose={() => setConfigPlugin(null)} onToast={onToast} />
      <PluginLogsDialog plugin={logsPlugin} onClose={() => setLogsPlugin(null)} onToast={onToast} />

      <AlertDialog open={Boolean(uninstallTarget)} onOpenChange={(open) => !open && setUninstallTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Uninstall {uninstallTarget?.manifest.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Stops the plugin process and removes its manifest from the router. Stored configuration secrets
              will no longer be active.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={uninstallMut.isPending}
              onClick={() => uninstallTarget && uninstallMut.mutate(uninstallTarget.manifest.id)}
            >
              {uninstallMut.isPending ? "Uninstalling…" : "Uninstall"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
