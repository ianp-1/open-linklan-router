import { useQuery } from "@tanstack/react-query";
import { type ReactNode, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { SmsForwardingSinkName } from "@/api/types";
import { SmsForwardingRetryQueue } from "@/components/cellular/SmsForwardingRetryQueue";
import { Field, SwitchRow } from "@/components/form-primitives";
import { WebPushControls } from "@/components/services/WebPushControls";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import { useApiMutation } from "@/hooks/useApiMutation";
import { splitList } from "@/lib/format";
import { safeEnumLabel } from "@/lib/sse";

interface SmsForwardDraft {
  enabled: boolean;
  extractOtp: boolean;
  barkEnabled: boolean;
  barkUrl: string;
  barkKey: string;
  barkTimeSensitive: boolean;
  ntfyEnabled: boolean;
  ntfyTopic: string;
  ntfyToken: string;
  webhookEnabled: boolean;
  webhookUrl: string;
  webhookSecret: string;
  smtpEnabled: boolean;
  smtpHost: string;
  smtpPort: string;
  smtpRecipient: string;
  smtpPassword: string;
  smsToSmsEnabled: boolean;
  smsAllowlist: string;
  apnsEnabled: boolean;
  apnsOptIn: boolean;
  webPushEnabled: boolean;
}

const INIT_DRAFT: SmsForwardDraft = {
  enabled: true,
  extractOtp: true,
  barkEnabled: false,
  barkUrl: "",
  barkKey: "",
  barkTimeSensitive: true,
  ntfyEnabled: false,
  ntfyTopic: "",
  ntfyToken: "",
  webhookEnabled: false,
  webhookUrl: "",
  webhookSecret: "",
  smtpEnabled: false,
  smtpHost: "",
  smtpPort: "",
  smtpRecipient: "",
  smtpPassword: "",
  smsToSmsEnabled: false,
  smsAllowlist: "",
  apnsEnabled: false,
  apnsOptIn: false,
  webPushEnabled: false,
};

function SinkBlock({
  id,
  label,
  checked,
  onCheckedChange,
  meta,
  first,
  children,
}: {
  id: string;
  label: string;
  checked: boolean;
  onCheckedChange: (v: boolean) => void;
  meta?: ReactNode;
  first?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={first ? "space-y-3 py-3 first:pt-0" : "space-y-3 py-3"}>
      <div className="flex min-h-11 items-center justify-between sm:min-h-8">
        <div className="flex items-center gap-2">
          <label htmlFor={id} className="cursor-pointer text-sm font-medium text-foreground">
            {label}
          </label>
          {meta}
        </div>
        <Switch id={id} checked={checked} onCheckedChange={onCheckedChange} />
      </div>
      {checked && children}
    </div>
  );
}

const URL_SINKS = [
  {
    sink: "bark" as const,
    id: "sms-sink-bark",
    label: "Bark (iOS Push)",
    btn: "Bark",
    first: true,
    enabledKey: "barkEnabled" as const,
    urlKey: "barkUrl" as const,
    secretKey: "barkKey" as const,
    urlAria: "Bark server URL",
    urlPlaceholder: "https://bark.example.test/device-key",
    secretId: "sms-bark-key",
    secretLabel: "Bark E2E Key (write-only)",
    secretPlaceholder: "Optional AES key",
    badge: "E2E Key Set",
  },
  {
    sink: "ntfy" as const,
    id: "sms-sink-ntfy",
    label: "ntfy",
    btn: "ntfy",
    first: false,
    enabledKey: "ntfyEnabled" as const,
    urlKey: "ntfyTopic" as const,
    secretKey: "ntfyToken" as const,
    urlAria: "ntfy topic URL",
    urlPlaceholder: "https://ntfy.example.test/otp",
    secretId: "sms-ntfy-token",
    secretLabel: "ntfy Bearer Token (write-only)",
    secretPlaceholder: "tk_...",
    badge: "Token Set",
  },
  {
    sink: "webhook" as const,
    id: "sms-sink-webhook",
    label: "Webhook",
    btn: "Webhook",
    first: false,
    enabledKey: "webhookEnabled" as const,
    urlKey: "webhookUrl" as const,
    secretKey: "webhookSecret" as const,
    urlAria: "Webhook URL",
    urlPlaceholder: "https://hooks.example.test/sms",
    secretId: "sms-webhook-secret",
    secretLabel: "Webhook HMAC Secret (write-only)",
    secretPlaceholder: "Optional HMAC-SHA256 secret",
    badge: "HMAC Set",
  },
] as const;

export function SmsForwardingSection({ onToast }: { onToast: (msg: string) => void }) {
  const fwdQuery = useQuery({ queryKey: ["sms-forwarding"], queryFn: routerApi.getSmsForwarding });
  const queueQuery = useQuery({
    queryKey: ["sms-forwarding-queue"],
    queryFn: routerApi.getSmsForwardingQueue,
  });
  const [d, setD] = useState<SmsForwardDraft>(INIT_DRAFT);
  const patch = (next: Partial<SmsForwardDraft>) => setD((prev) => ({ ...prev, ...next }));

  useEffect(() => {
    const f = fwdQuery.data;
    if (!f) return;
    setD((prev) => ({
      ...prev,
      enabled: f.enabled,
      extractOtp: f.extract_otp,
      barkEnabled: f.sinks.bark.enabled,
      barkUrl: f.sinks.bark.server_url ?? "",
      barkTimeSensitive: f.sinks.bark.time_sensitive,
      ntfyEnabled: f.sinks.ntfy.enabled,
      ntfyTopic: f.sinks.ntfy.topic_url ?? "",
      webhookEnabled: f.sinks.webhook.enabled,
      webhookUrl: f.sinks.webhook.url ?? "",
      smtpEnabled: f.sinks.smtp.enabled,
      smtpHost: f.sinks.smtp.host ?? "",
      smtpPort: f.sinks.smtp.port != null ? String(f.sinks.smtp.port) : "",
      smtpRecipient: f.sinks.smtp.recipient ?? "",
      smsToSmsEnabled: f.sinks.sms_to_sms.enabled,
      smsAllowlist: f.sinks.sms_to_sms.allowlist.join(", "),
      apnsEnabled: f.sinks.apns.enabled,
      apnsOptIn: f.sinks.apns.paid_team_opted_in,
      webPushEnabled: f.sinks.web_push?.enabled ?? false,
    }));
  }, [fwdQuery.data]);

  const saveFwdMut = useApiMutation({
    mutationFn: routerApi.updateSmsForwarding,
    cacheKey: ["sms-forwarding"],
    invalidate: [["sms-forwarding-queue"]],
    onSuccess: () => {
      patch({ barkKey: "", ntfyToken: "", webhookSecret: "", smtpPassword: "" });
      onToast("SMS forwarding configuration saved.");
    },
    onToast,
    errorFallback: "Failed to save SMS forwarding.",
  });

  const testFwdMut = useApiMutation({
    mutationFn: (sink: SmsForwardingSinkName) => routerApi.testSmsForwarding(sink),
    invalidate: [["sms-forwarding-queue"]],
    onSuccess: (res) => onToast(`${safeEnumLabel(res.sink)} test: ${res.message}`),
    onToast,
    errorFallback: "Forwarding test failed.",
  });

  const cfg = fwdQuery.data;
  const queue = queueQuery.data ?? cfg?.retry_queue;
  const pendingCount = queue?.pending_count ?? 0;

  const renderTestButton = (sink: SmsForwardingSinkName, label: string) => (
    <Button
      type="button"
      variant="outline"
      disabled={testFwdMut.isPending}
      onClick={() => testFwdMut.mutate(sink)}
      className="shrink-0"
    >
      {testFwdMut.isPending && testFwdMut.variables === sink ? "Testing..." : `Test ${label}`}
    </Button>
  );

  const handleSave = () => {
    const parsedPort = d.smtpPort.trim() ? Number.parseInt(d.smtpPort.trim(), 10) : null;
    saveFwdMut.mutate({
      enabled: d.enabled,
      extract_otp: d.extractOtp,
      bark_enabled: d.barkEnabled,
      bark_url: d.barkUrl.trim() || null,
      ...(d.barkKey.trim() ? { bark_key: d.barkKey.trim() } : {}),
      bark_time_sensitive: d.barkTimeSensitive,
      ntfy_enabled: d.ntfyEnabled,
      ntfy_topic_url: d.ntfyTopic.trim() || null,
      ...(d.ntfyToken.trim() ? { ntfy_token: d.ntfyToken.trim() } : {}),
      webhook_enabled: d.webhookEnabled,
      webhook_url: d.webhookUrl.trim() || null,
      ...(d.webhookSecret.trim() ? { webhook_hmac_secret: d.webhookSecret.trim() } : {}),
      smtp_enabled: d.smtpEnabled,
      smtp_host: d.smtpHost.trim() || null,
      smtp_port: parsedPort && Number.isInteger(parsedPort) ? parsedPort : null,
      smtp_recipient: d.smtpRecipient.trim() || null,
      ...(d.smtpPassword.trim() ? { smtp_password: d.smtpPassword.trim() } : {}),
      sms_to_sms_enabled: d.smsToSmsEnabled,
      sms_to_sms_allowlist: splitList(d.smsAllowlist),
      apns_enabled: d.apnsEnabled,
      apns_paid_team_opted_in: d.apnsOptIn,
      web_push_enabled: d.webPushEnabled,
    });
  };

  const secretConfigured = {
    bark: cfg?.sinks.bark.e2e_configured,
    ntfy: cfg?.sinks.ntfy.auth_configured,
    webhook: cfg?.sinks.webhook.hmac_configured,
  };

  return (
    <SectionCard
      title="SMS & OTP Forwarding"
      hintLabel="SMS forwarding"
      hint={`Forwards incoming text messages, OTP codes, and router alerts across up to 7 delivery sinks${queue?.max_entries != null ? ` with a ${queue.max_entries}-entry offline retry queue` : " with an offline retry queue"}.`}
      headerRight={
        queue ? (
          <StatusBadge
            tone={pendingCount > 0 ? "warn" : "neutral"}
            label={`Retry Queue: ${pendingCount}/${queue.max_entries}`}
            className="tabular-nums"
          />
        ) : undefined
      }
      query={fwdQuery}
      loadingLabel="Loading SMS forwarding configuration..."
      errorLabel="Unable to load SMS forwarding configuration."
    >
      <div className="divide-y divide-border border-y border-border">
        <SwitchRow
          id="sms-fwd-enabled"
          label="Enable Forwarding"
          checked={d.enabled}
          onCheckedChange={(enabled) => patch({ enabled })}
        />
        {d.enabled && (
          <SwitchRow
            id="sms-extract-otp"
            label="Extract OTP Codes"
            checked={d.extractOtp}
            onCheckedChange={(extractOtp) => patch({ extractOtp })}
          />
        )}
      </div>

      {d.enabled && (
        <div className="divide-y divide-border border-b border-border">
          {URL_SINKS.map((s) => {
            const isSet = Boolean(secretConfigured[s.sink]);
            const secretField = (
              <Field id={s.secretId} label={s.secretLabel}>
                <Input
                  id={s.secretId}
                  type="password"
                  autoComplete="new-password"
                  value={d[s.secretKey]}
                  onChange={(e) => patch({ [s.secretKey]: e.target.value })}
                  placeholder={isSet ? "Configured (leave blank to keep)" : s.secretPlaceholder}
                  className="tabular-mono"
                />
              </Field>
            );
            return (
              <SinkBlock
                key={s.sink}
                id={s.id}
                label={s.label}
                first={s.first}
                checked={d[s.enabledKey]}
                onCheckedChange={(v) => patch({ [s.enabledKey]: v })}
                meta={isSet ? <StatusBadge tone="good" label={s.badge} /> : null}
              >
                <div className="space-y-3">
                  <div className="flex flex-col gap-2 sm:flex-row">
                    <Input
                      type="url"
                      inputMode="url"
                      autoCapitalize="none"
                      autoCorrect="off"
                      spellCheck={false}
                      value={d[s.urlKey]}
                      onChange={(e) => patch({ [s.urlKey]: e.target.value })}
                      placeholder={s.urlPlaceholder}
                      aria-label={s.urlAria}
                      className="flex-1 tabular-mono"
                    />
                    {renderTestButton(s.sink, s.btn)}
                  </div>
                  {s.sink === "bark" ? (
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      {secretField}
                      <SwitchRow
                        id="sms-bark-time-sensitive"
                        label="Time-Sensitive Delivery"
                        hint="Breaks through Focus modes for OTP codes."
                        checked={d.barkTimeSensitive}
                        onCheckedChange={(barkTimeSensitive) => patch({ barkTimeSensitive })}
                        className="py-1"
                      />
                    </div>
                  ) : (
                    secretField
                  )}
                </div>
              </SinkBlock>
            );
          })}

          <SinkBlock
            id="sms-sink-smtp"
            label="Email (SMTP)"
            checked={d.smtpEnabled}
            onCheckedChange={(smtpEnabled) => patch({ smtpEnabled })}
            meta={cfg?.sinks.smtp.auth_configured ? <StatusBadge tone="good" label="Auth Set" /> : null}
          >
            <div className="space-y-3">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <Field id="sms-smtp-host" label="SMTP Host">
                  <Input
                    id="sms-smtp-host"
                    value={d.smtpHost}
                    onChange={(e) => patch({ smtpHost: e.target.value })}
                    placeholder="smtp.example.test"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    className="tabular-mono"
                  />
                </Field>
                <Field id="sms-smtp-port" label="Port">
                  <Input
                    id="sms-smtp-port"
                    inputMode="numeric"
                    value={d.smtpPort}
                    onChange={(e) => patch({ smtpPort: e.target.value })}
                    placeholder="587"
                    className="tabular-nums"
                  />
                </Field>
                <Field id="sms-smtp-recipient" label="Recipient Email">
                  <Input
                    id="sms-smtp-recipient"
                    type="email"
                    value={d.smtpRecipient}
                    onChange={(e) => patch({ smtpRecipient: e.target.value })}
                    placeholder="alerts@example.test"
                  />
                </Field>
              </div>
              <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
                <Field id="sms-smtp-password" label="SMTP Password (write-only)" className="flex-1">
                  <Input
                    id="sms-smtp-password"
                    type="password"
                    autoComplete="new-password"
                    value={d.smtpPassword}
                    onChange={(e) => patch({ smtpPassword: e.target.value })}
                    placeholder={
                      cfg?.sinks.smtp.auth_configured ? "Configured (leave blank to keep)" : "App password"
                    }
                  />
                </Field>
                {renderTestButton("smtp", "SMTP")}
              </div>
            </div>
          </SinkBlock>

          <SinkBlock
            id="sms-sink-sms2sms"
            label="SMS-to-SMS Relay"
            checked={d.smsToSmsEnabled}
            onCheckedChange={(smsToSmsEnabled) => patch({ smsToSmsEnabled })}
          >
            <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
              <Field id="sms-allowlist" label="Allowed Forward Numbers (comma-separated)" className="flex-1">
                <Input
                  id="sms-allowlist"
                  value={d.smsAllowlist}
                  onChange={(e) => patch({ smsAllowlist: e.target.value })}
                  placeholder="+15550100, +15550199"
                  className="tabular-mono"
                />
              </Field>
              {renderTestButton("sms_to_sms", "SMS Relay")}
            </div>
          </SinkBlock>

          <SinkBlock
            id="sms-sink-apns"
            label="Apple Push (APNs)"
            checked={d.apnsEnabled}
            onCheckedChange={(apnsEnabled) => patch({ apnsEnabled })}
            meta={
              <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
                {cfg?.sinks.apns.device_count ?? 0} devices
              </span>
            }
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <SwitchRow
                id="sms-apns-opt-in"
                label="Opt in to Paid Team APNs Relay"
                hint="Required when self-signing the companion iOS app with a paid Apple Developer team."
                checked={d.apnsOptIn}
                onCheckedChange={(apnsOptIn) => patch({ apnsOptIn })}
                className="flex-1 py-1"
              />
              {renderTestButton("apns", "APNs")}
            </div>
          </SinkBlock>

          <SinkBlock
            id="sms-sink-web-push"
            label="Browser / PWA Push (VAPID)"
            checked={d.webPushEnabled}
            onCheckedChange={(webPushEnabled) => patch({ webPushEnabled })}
            meta={
              <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
                {cfg?.sinks.web_push?.subscription_count ?? 0} devices
              </span>
            }
          >
            <WebPushControls onToast={onToast} onSubscribed={() => patch({ webPushEnabled: true })} />
          </SinkBlock>
        </div>
      )}

      <div className="flex justify-end">
        <Button type="button" disabled={saveFwdMut.isPending} onClick={handleSave} className="px-5">
          {saveFwdMut.isPending ? "Saving..." : "Save Forwarding"}
        </Button>
      </div>
      <Separator />
      <SmsForwardingRetryQueue
        queue={queue}
        isFetching={queueQuery.isFetching}
        onRefresh={() => void queueQuery.refetch()}
      />
    </SectionCard>
  );
}
