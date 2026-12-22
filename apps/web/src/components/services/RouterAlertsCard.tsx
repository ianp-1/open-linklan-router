import { useQuery } from "@tanstack/react-query";
import { Bell, Send } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { RouterAlertConfig, RouterAlertKind, SmsForwardingSinkName } from "@/api/types";
import { Field, SwitchRow } from "@/components/form-primitives";
import { WebPushControls } from "@/components/services/WebPushControls";
import { SectionCard, SegmentedControl, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { useApiMutation } from "@/hooks/useApiMutation";
import { clampInt } from "@/lib/format";
import { seedRecentAlerts } from "@/lib/notifications";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

const ALL_ALERT_EVENTS: ReadonlyArray<{ kind: RouterAlertKind; label: string; description: string }> = [
  { kind: "wan_failover", label: "WAN Failover", description: "Active uplink switched or degraded." },
  {
    kind: "sim_auto_switch",
    label: "Auto-SIM Switch",
    description: "Autonomous SIM/eSIM slot or profile switch.",
  },
  { kind: "quota_warn", label: "Quota Warning", description: "Cellular usage crossed warning threshold." },
  { kind: "quota_cap", label: "Quota Cap Enforced", description: "Cellular data cap reached." },
  { kind: "thermal_throttle", label: "Thermal Throttle", description: "Governor entered cooldown stage." },
  { kind: "low_battery", label: "Low Battery", description: "Battery dropped below configured percentage." },
  { kind: "captive_portal", label: "Captive Portal", description: "Upstream Wi-Fi requires portal sign-in." },
  {
    kind: "unknown_client",
    label: "Unknown Client",
    description: "Unrecognized client joined LAN or SoftAP.",
  },
];

const ESSENTIAL_EVENTS: readonly RouterAlertKind[] = [
  "wan_failover",
  "low_battery",
  "thermal_throttle",
  "quota_cap",
];
const ALL_ALERT_KINDS: readonly RouterAlertKind[] = ALL_ALERT_EVENTS.map((e) => e.kind);

const ALL_ALERT_SINKS: ReadonlyArray<{ key: SmsForwardingSinkName; label: string }> = [
  { key: "bark", label: "Bark" },
  { key: "ntfy", label: "ntfy" },
  { key: "webhook", label: "Webhook" },
  { key: "smtp", label: "SMTP" },
  { key: "sms_to_sms", label: "SMS Relay" },
  { key: "apns", label: "APNs" },
  { key: "web_push", label: "PWA Push" },
];

type AlertPreset = "essential" | "all" | "custom";

function detectPreset(events: readonly RouterAlertKind[]): AlertPreset {
  const set = new Set(events);
  if (set.size === ALL_ALERT_KINDS.length && ALL_ALERT_KINDS.every((k) => set.has(k))) return "all";
  if (set.size === ESSENTIAL_EVENTS.length && ESSENTIAL_EVENTS.every((k) => set.has(k))) return "essential";
  return "custom";
}

function formatCooldown(rawSeconds: string): string {
  const n = Number(rawSeconds.trim());
  if (!rawSeconds.trim() || !Number.isFinite(n) || n <= 0) return "--";
  const s = Math.max(10, Math.round(n));
  return s >= 3600 && s % 3600 === 0 ? `${s / 3600}h` : s >= 60 && s % 60 === 0 ? `${s / 60}m` : `${s}s`;
}

function summarizeSinks(sinks: readonly SmsForwardingSinkName[]): string {
  if (sinks.length === 0) return "None selected";
  const labels = sinks.map((key) => ALL_ALERT_SINKS.find((s) => s.key === key)?.label ?? safeEnumLabel(key));
  return labels.length <= 2 ? labels.join(", ") : `${labels.slice(0, 2).join(", ")} +${labels.length - 2}`;
}

export function RouterAlertsCard({ onToast }: { onToast: (msg: string) => void }) {
  const alertsQuery = useQuery({ queryKey: ["services-alerts"], queryFn: routerApi.getRouterAlerts });
  const [draft, setDraft] = useState({
    enabled: true,
    cooldownS: "",
    lowBatteryPct: "",
    quotaWarnPct: "",
    enabledEvents: [] as RouterAlertKind[],
    sinks: [] as SmsForwardingSinkName[],
  });
  const [testKind, setTestKind] = useState<RouterAlertKind>("wan_failover");
  const [testSink, setTestSink] = useState<SmsForwardingSinkName | "">("");

  useEffect(() => {
    const cfg = alertsQuery.data?.config;
    if (!cfg) return;
    setDraft({
      enabled: cfg.enabled,
      cooldownS: String(cfg.cooldown_s),
      lowBatteryPct: String(cfg.low_battery_pct),
      quotaWarnPct: String(cfg.quota_warn_pct),
      enabledEvents: [...cfg.enabled_events],
      sinks: [...cfg.sinks],
    });
    if (alertsQuery.data?.recent_alerts) seedRecentAlerts(alertsQuery.data.recent_alerts);
  }, [alertsQuery.data]);

  const saveMut = useApiMutation({
    mutationFn: (body: RouterAlertConfig) => routerApi.updateRouterAlerts(body),
    cacheKey: ["services-alerts"],
    onSuccess: () => onToast("Notification preferences saved."),
    onToast,
    errorFallback: "Failed to save notification settings.",
  });

  const testMut = useApiMutation({
    mutationFn: routerApi.testRouterAlert,
    invalidate: [["services-alerts"]],
    onSuccess: (res) => onToast(res.message),
    onToast,
    errorFallback: "Failed to send test alert.",
  });

  const toggleItem = <T,>(list: T[], item: T) =>
    list.includes(item) ? list.filter((x) => x !== item) : [...list, item];

  const handleSave = (e: FormEvent) => {
    e.preventDefault();
    const cfg = alertsQuery.data?.config;
    if (!cfg) return;
    saveMut.mutate({
      enabled: draft.enabled,
      cooldown_s: clampInt(draft.cooldownS, 10, 86400, cfg.cooldown_s),
      low_battery_pct: clampInt(draft.lowBatteryPct, 5, 50, cfg.low_battery_pct),
      quota_warn_pct: clampInt(draft.quotaWarnPct, 50, 99, cfg.quota_warn_pct),
      enabled_events: draft.enabledEvents,
      sinks: draft.sinks,
    });
  };

  const recentAlerts = alertsQuery.data?.recent_alerts ?? [];
  const retryDepth = alertsQuery.data?.retry_queue_depth ?? 0;
  const activePreset = detectPreset(draft.enabledEvents);

  return (
    <SectionCard
      icon={Bell}
      title="Notifications"
      hint="Manage which router events send alerts, where they are delivered, and how often they repeat."
      headerRight={
        <>
          {retryDepth > 0 && (
            <StatusBadge tone="warn" label={`Retry Queue: ${retryDepth}`} className="tabular-nums" />
          )}
          <StatusBadge tone={draft.enabled ? "good" : "neutral"} label={draft.enabled ? "Active" : "Off"} />
        </>
      }
      query={alertsQuery}
      loadingLabel="Loading notification settings..."
      errorLabel="Unable to load notification settings."
    >
      <form onSubmit={handleSave} className="space-y-3">
        <SwitchRow
          id="router-alerts-enabled"
          label="Allow Notifications"
          hint="Receive alerts for critical link, battery, thermal, and quota events."
          checked={draft.enabled}
          onCheckedChange={(enabled) => setDraft((p) => ({ ...p, enabled }))}
          className="border-y border-border"
        />

        {draft.enabled && (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-3 py-1">
              <span className="text-sm font-medium text-foreground">Alert Style</span>
              <SegmentedControl<AlertPreset>
                ariaLabel="Notification preset"
                value={activePreset}
                options={[
                  { id: "essential", label: "Essential" },
                  { id: "all", label: "All Alerts" },
                  { id: "custom", label: "Custom", disabled: true },
                ]}
                onChange={(id) => {
                  if (id === "essential") setDraft((p) => ({ ...p, enabledEvents: [...ESSENTIAL_EVENTS] }));
                  if (id === "all") setDraft((p) => ({ ...p, enabledEvents: [...ALL_ALERT_KINDS] }));
                }}
              />
            </div>

            {draft.sinks.length === 0 && (
              <p className="text-[0.8125rem] text-muted-foreground">
                Choose a delivery channel below to receive push notifications.
              </p>
            )}

            <TechnicalDisclosure
              title="Notification Types"
              summary={`${draft.enabledEvents.length} of ${ALL_ALERT_EVENTS.length} enabled`}
            >
              <div className="divide-y divide-border border-y border-border">
                {ALL_ALERT_EVENTS.map((ev) => (
                  <SwitchRow
                    key={ev.kind}
                    id={`alert-event-${ev.kind}`}
                    label={ev.label}
                    hint={ev.description}
                    checked={draft.enabledEvents.includes(ev.kind)}
                    onCheckedChange={() =>
                      setDraft((p) => ({ ...p, enabledEvents: toggleItem(p.enabledEvents, ev.kind) }))
                    }
                  />
                ))}
              </div>
            </TechnicalDisclosure>

            <TechnicalDisclosure title="Delivery Channels" summary={summarizeSinks(draft.sinks)}>
              <div className="space-y-3">
                <div className="flex flex-wrap gap-2">
                  {ALL_ALERT_SINKS.map((s) => {
                    const active = draft.sinks.includes(s.key);
                    return (
                      <button
                        key={s.key}
                        type="button"
                        aria-pressed={active}
                        onClick={() => setDraft((p) => ({ ...p, sinks: toggleItem(p.sinks, s.key) }))}
                        className={cn(
                          "min-h-11 rounded-lg border px-3 text-[0.8125rem] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8",
                          active
                            ? "border-primary bg-primary text-primary-foreground"
                            : "border-border bg-card text-foreground hover:bg-muted",
                        )}
                      >
                        {s.label}
                      </button>
                    );
                  })}
                </div>
                <WebPushControls onToast={onToast} compact />
              </div>
            </TechnicalDisclosure>

            <TechnicalDisclosure
              title="Thresholds & Cooldown"
              summary={`${formatCooldown(draft.cooldownS)} · ${draft.lowBatteryPct}% batt · ${draft.quotaWarnPct}% quota`}
            >
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                {(
                  [
                    ["alert-cooldown-s", "Cooldown (s)", "cooldownS"],
                    ["alert-low-batt", "Low Battery (%)", "lowBatteryPct"],
                    ["alert-quota-warn", "Quota Warning (%)", "quotaWarnPct"],
                  ] as const
                ).map(([id, label, key]) => (
                  <Field key={id} id={id} label={label}>
                    <Input
                      id={id}
                      inputMode="numeric"
                      value={draft[key]}
                      onChange={(e) => setDraft((p) => ({ ...p, [key]: e.target.value }))}
                      className="tabular-nums"
                    />
                  </Field>
                ))}
              </div>
            </TechnicalDisclosure>
          </div>
        )}

        <div className="flex justify-end pt-1">
          <Button type="submit" disabled={saveMut.isPending} className="px-5">
            {saveMut.isPending ? "Saving..." : "Save"}
          </Button>
        </div>
      </form>

      <TechnicalDisclosure
        title="Recent Alerts & Test"
        summary={recentAlerts.length === 0 ? "None" : `${recentAlerts.length} recent`}
      >
        <div className="space-y-4">
          <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
            <Field id="alert-test-kind" label="Test Event" className="flex-1">
              <Select
                id="alert-test-kind"
                value={testKind}
                onChange={(e) => setTestKind(e.target.value as RouterAlertKind)}
              >
                {ALL_ALERT_EVENTS.map((ev) => (
                  <option key={ev.kind} value={ev.kind}>
                    {ev.label}
                  </option>
                ))}
              </Select>
            </Field>
            <Field id="alert-test-sink" label="Target Channel (optional)" className="flex-1">
              <Select
                id="alert-test-sink"
                value={testSink}
                onChange={(e) => setTestSink(e.target.value as SmsForwardingSinkName | "")}
              >
                <option value="">All enabled channels</option>
                {ALL_ALERT_SINKS.map((s) => (
                  <option key={s.key} value={s.key}>
                    {s.label}
                  </option>
                ))}
              </Select>
            </Field>
            <Button
              type="button"
              variant="outline"
              disabled={testMut.isPending}
              onClick={() => testMut.mutate({ kind: testKind, sink: testSink || null })}
              className="shrink-0 gap-1.5"
            >
              <Send className="size-3.5" aria-hidden="true" />
              <span>{testMut.isPending ? "Sending..." : "Send Test Alert"}</span>
            </Button>
          </div>

          <div className="space-y-2">
            <div className="text-[0.8125rem] font-medium text-foreground">Recent Alerts</div>
            {recentAlerts.length === 0 ? (
              <p className="py-2 text-sm text-muted-foreground">No alerts dispatched yet.</p>
            ) : (
              <div className="divide-y divide-border border-y border-border text-[0.8125rem]">
                {recentAlerts.map((alert) => (
                  <div key={alert.id} className="flex flex-wrap items-start justify-between gap-2 py-2.5">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-semibold text-foreground">{alert.title}</span>
                        <StatusBadge
                          tone={
                            alert.severity === "critical"
                              ? "bad"
                              : alert.severity === "warn"
                                ? "warn"
                                : "neutral"
                          }
                          label={safeEnumLabel(alert.severity)}
                        />
                      </div>
                      <p className="mt-0.5 text-muted-foreground">{alert.message}</p>
                      <div className="mt-0.5 text-muted-foreground tabular-nums">
                        {formatTimeShort(alert.timestamp)}
                        {alert.dispatched_sinks.length > 0 ? ` · ${alert.dispatched_sinks.join(", ")}` : ""}
                        {alert.queued_retries > 0 ? ` · ${alert.queued_retries} queued retries` : ""}
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </TechnicalDisclosure>
    </SectionCard>
  );
}
