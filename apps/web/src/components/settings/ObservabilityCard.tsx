import { useQuery } from "@tanstack/react-query";
import { Radio, Send } from "lucide-react";
import { type FormEvent, useState } from "react";
import { routerApi } from "@/api/client";
import type { ObservabilityLogLevel } from "@/api/types";
import { FormError, SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { KeyValueGrid, QueryState, SectionCard, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatTimeShort } from "@/lib/sse";
import { setTelemetryEnabled } from "@/lib/telemetry";

const LOG_LEVELS: readonly ObservabilityLogLevel[] = ["error", "warn", "info", "debug"];

export function ObservabilityCard({ onToast }: { onToast: (msg: string) => void }) {
  const obsQuery = useQuery({
    queryKey: ["observability-settings"],
    queryFn: routerApi.getObservabilitySettings,
  });
  const data = obsQuery.data;

  const [syncedData, setSyncedData] = useState(data);
  const [d, setD] = useState({
    enabled: data?.enabled ?? false,
    endpoint: data?.endpoint ?? "",
    serviceName: data?.service_name ?? "",
    tracesEnabled: data?.traces_enabled ?? true,
    logsEnabled: data?.logs_enabled ?? true,
    metricsEnabled: data?.metrics_enabled ?? true,
    logLevel: (data?.log_level ?? "info") as ObservabilityLogLevel,
    metricsInterval: data?.metrics_interval_s != null ? String(data.metrics_interval_s) : "",
  });
  const [formError, setFormError] = useState<string | null>(null);
  const patch = (next: Partial<typeof d>) => setD((p) => ({ ...p, ...next }));

  if (data && data !== syncedData) {
    setSyncedData(data);
    setD({
      enabled: data.enabled,
      endpoint: data.endpoint,
      serviceName: data.service_name,
      tracesEnabled: data.traces_enabled,
      logsEnabled: data.logs_enabled,
      metricsEnabled: data.metrics_enabled,
      logLevel: data.log_level,
      metricsInterval: String(data.metrics_interval_s),
    });
  }

  const saveMut = useApiMutation({
    mutationFn: routerApi.updateObservabilitySettings,
    cacheKey: ["observability-settings"],
    onSuccess: (u) => {
      setTelemetryEnabled(u.enabled);
      setFormError(null);
      onToast(u.enabled ? "Observability settings saved." : "Observability telemetry disabled.");
    },
    onToast,
    errorFallback: "Failed to update observability settings.",
  });

  const testMut = useApiMutation({
    mutationFn: routerApi.testObservabilitySettings,
    invalidate: [["observability-settings"]],
    onSuccess: (res) =>
      onToast(
        res.ok
          ? `Test telemetry sent (${res.duration_ms} ms).`
          : `Test telemetry failed: ${res.error ?? "unknown error"}`,
      ),
    onToast,
    errorFallback: "Failed to send test telemetry.",
  });

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    setFormError(null);
    const trimmedEndpoint = d.endpoint.trim();
    if (d.enabled && !trimmedEndpoint) return setFormError("Enter an OTLP HTTP endpoint URL.");
    const intervalNum = Number(d.metricsInterval.trim());
    if (!Number.isInteger(intervalNum) || intervalNum < 15 || intervalNum > 3600) {
      return setFormError("Metrics interval must be an integer between 15 and 3600 seconds.");
    }
    saveMut.mutate({
      enabled: d.enabled,
      endpoint: trimmedEndpoint,
      service_name: d.serviceName.trim() || null,
      traces_enabled: d.tracesEnabled,
      logs_enabled: d.logsEnabled,
      metrics_enabled: d.metricsEnabled,
      log_level: d.logLevel,
      metrics_interval_s: intervalNum,
      headers: null,
    });
  };

  const testResult = testMut.data;

  return (
    <SectionCard
      icon={Radio}
      title="OpenTelemetry (OTLP)"
      hint="Streams redacted router traces, logs, and metrics over OTLP HTTP. Turn off for strictly local use."
      headerRight={
        <>
          {data?.env_override && <Badge>Env Override</Badge>}
          <StatusBadge tone={d.enabled ? "good" : "neutral"} label={d.enabled ? "On" : "Off"} />
        </>
      }
    >
      <QueryState
        isError={obsQuery.isError}
        hasData={Boolean(data)}
        errorLabel="Unable to load observability settings."
        onRetry={() => void obsQuery.refetch()}
      >
        <form onSubmit={handleSubmit} className="space-y-4">
          <SwitchRow
            id="obs-enable-export"
            label="Enable OTLP Export"
            checked={d.enabled}
            disabled={saveMut.isPending}
            onCheckedChange={(enabled) => patch({ enabled })}
            className="border-y border-border"
          />

          {d.enabled && (
            <>
              <TextField
                id="obs-endpoint"
                label="OTLP Endpoint URL"
                type="url"
                value={d.endpoint}
                onChange={(e) => patch({ endpoint: e.target.value })}
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                placeholder="https://otlp.example.com"
                className="tabular-mono"
              />
              <TechnicalDisclosure
                title="Collector Options & Export Stats"
                summary={
                  data
                    ? `${data.exported_spans.toLocaleString()} spans · ${data.exported_logs.toLocaleString()} logs`
                    : undefined
                }
              >
                <div className="space-y-4">
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <TextField
                      id="obs-service-name"
                      label="Service Name"
                      value={d.serviceName}
                      onChange={(e) => patch({ serviceName: e.target.value })}
                      placeholder="linklan-agent"
                      className="tabular-mono"
                    />
                    <div className="grid grid-cols-2 gap-3">
                      <SelectField
                        id="obs-log-level"
                        label="Log Level"
                        value={d.logLevel}
                        onChange={(e) => patch({ logLevel: e.target.value as ObservabilityLogLevel })}
                      >
                        {LOG_LEVELS.map((lvl) => (
                          <option key={lvl} value={lvl}>
                            {lvl}
                          </option>
                        ))}
                      </SelectField>
                      <TextField
                        id="obs-metrics-interval"
                        label="Metrics Interval (s)"
                        inputMode="numeric"
                        value={d.metricsInterval}
                        onChange={(e) => patch({ metricsInterval: e.target.value })}
                        placeholder="60"
                        className="tabular-nums"
                      />
                    </div>
                  </div>
                  <div className="grid grid-cols-1 divide-y divide-border border-y border-border sm:grid-cols-3 sm:divide-x sm:divide-y-0">
                    <SwitchRow
                      id="obs-traces"
                      label="Traces"
                      checked={d.tracesEnabled}
                      onCheckedChange={(tracesEnabled) => patch({ tracesEnabled })}
                      className="sm:pr-3"
                    />
                    <SwitchRow
                      id="obs-logs"
                      label="Logs"
                      checked={d.logsEnabled}
                      onCheckedChange={(logsEnabled) => patch({ logsEnabled })}
                      className="sm:px-3"
                    />
                    <SwitchRow
                      id="obs-metrics"
                      label="Metrics"
                      checked={d.metricsEnabled}
                      onCheckedChange={(metricsEnabled) => patch({ metricsEnabled })}
                      className="sm:pl-3"
                    />
                  </div>
                  {data && (
                    <KeyValueGrid
                      className="grid grid-cols-2 gap-3 text-[0.8125rem] sm:grid-cols-5"
                      items={[
                        { label: "Spans Exported", value: data.exported_spans.toLocaleString(), nums: true },
                        { label: "Logs Exported", value: data.exported_logs.toLocaleString(), nums: true },
                        {
                          label: "Metrics Exported",
                          value: data.exported_metrics.toLocaleString(),
                          nums: true,
                        },
                        { label: "Dropped Items", value: data.dropped_items.toLocaleString(), nums: true },
                        {
                          label: "Last Export OK",
                          value: data.last_export_ok_at ? formatTimeShort(data.last_export_ok_at) : "--",
                          nums: true,
                        },
                      ]}
                    />
                  )}
                </div>
              </TechnicalDisclosure>
            </>
          )}

          <FormError message={formError} className="font-medium" />
          <div className="flex flex-wrap items-center justify-between gap-2">
            {d.enabled ? (
              <Button
                type="button"
                variant="outline"
                disabled={testMut.isPending}
                onClick={() => testMut.mutate()}
                className="gap-1.5"
              >
                <Send className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                <span>{testMut.isPending ? "Sending..." : "Send Test Telemetry"}</span>
              </Button>
            ) : (
              <span />
            )}
            <Button type="submit" disabled={saveMut.isPending}>
              {saveMut.isPending ? "Saving..." : "Save Telemetry Settings"}
            </Button>
          </div>
        </form>

        {testResult && (
          <div
            role="status"
            className={
              testResult.ok
                ? "rounded-lg border border-status-good/30 bg-status-good-soft px-3.5 py-2.5 text-[0.8125rem] text-foreground tabular-mono"
                : "rounded-lg border border-status-bad/30 bg-status-bad-soft px-3.5 py-2.5 text-[0.8125rem] font-medium text-status-bad"
            }
          >
            {testResult.ok
              ? `Test OK (${testResult.duration_ms} ms) · trace_id ${testResult.trace_id}`
              : `Test failed (${testResult.duration_ms} ms): ${testResult.error ?? "unknown error"}`}
          </div>
        )}
      </QueryState>

      {data?.last_error && (
        <div className="rounded-lg border border-status-bad/30 bg-status-bad-soft px-3.5 py-2.5 text-[0.8125rem] font-medium text-status-bad">
          Last export error: {data.last_error}
        </div>
      )}
    </SectionCard>
  );
}
