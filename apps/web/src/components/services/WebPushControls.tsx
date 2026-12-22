import { useQuery } from "@tanstack/react-query";
import { BellOff, BellRing, Send, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import { TextField } from "@/components/form-primitives";
import { QueryState, StatusBadge, type StatusTone } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatTimeShort } from "@/lib/sse";
import {
  defaultBrowserLabel,
  detectWebPushSupport,
  getCurrentPushEndpoint,
  readLocalSubscriptionId,
  saveLocalSubscriptionId,
  subscribeThisBrowser,
  unsubscribeThisBrowser,
  type WebPushSupportState,
} from "@/lib/webPush";

const SUPPORT_COPY: Record<
  Exclude<WebPushSupportState, "supported">,
  { tone: StatusTone; badge: string; note: string }
> = {
  ios_install_required: {
    tone: "warn",
    badge: "Add to Home Screen",
    note: "On iOS Safari, tap Share and choose Add to Home Screen, then reopen open-linklan from the Home Screen icon to enable background Web Push.",
  },
  insecure_context: {
    tone: "warn",
    badge: "HTTPS Required",
    note: "Background lock-screen Web Push requires HTTPS (via reverse proxy or Tailscale HTTPS). Live in-app SSE alerts continue working over local LAN HTTP.",
  },
  unsupported: {
    tone: "neutral",
    badge: "Unsupported Browser",
    note: "This browser does not expose Service Worker Push APIs. Live in-app SSE alerts remain active while the console tab is open.",
  },
};

export function WebPushControls({
  onToast,
  compact = false,
  onSubscribed,
}: {
  onToast: (msg: string) => void;
  compact?: boolean;
  onSubscribed?: () => void;
}) {
  const [supportState] = useState<WebPushSupportState>(() => detectWebPushSupport());
  const [localEndpoint, setLocalEndpoint] = useState<string | null>(null);
  const [localSubId, setLocalSubId] = useState<string | null>(() => readLocalSubscriptionId());
  const [deviceLabel, setDeviceLabel] = useState<string>(() => defaultBrowserLabel());
  const [browserBusy, setBrowserBusy] = useState(false);

  const subsQuery = useQuery({
    queryKey: ["push-subscriptions"],
    queryFn: routerApi.getPushSubscriptions,
  });

  useEffect(() => {
    if (supportState !== "supported") return;
    let active = true;
    void getCurrentPushEndpoint().then((endpoint) => {
      if (active) setLocalEndpoint(endpoint);
    });
    return () => {
      active = false;
    };
  }, [supportState]);

  const registerMut = useApiMutation({
    mutationFn: routerApi.subscribeWebPush,
    invalidate: [["push-subscriptions"], ["sms-forwarding"]],
    onSuccess: (created) => {
      saveLocalSubscriptionId(created.id);
      setLocalSubId(created.id);
      onSubscribed?.();
      onToast(`Web Push enabled for ${created.label}.`);
    },
    onToast,
    errorFallback: "Failed to register browser push subscription.",
  });

  const deleteMut = useApiMutation({
    mutationFn: routerApi.deletePushSubscription,
    invalidate: [["push-subscriptions"], ["sms-forwarding"]],
    onSuccess: (_res, removedId) => {
      if (removedId === localSubId) {
        saveLocalSubscriptionId(null);
        setLocalSubId(null);
      }
      onToast("Push subscription removed.");
    },
    onToast,
    errorFallback: "Failed to remove push subscription.",
  });

  const testPushMut = useApiMutation({
    mutationFn: () => routerApi.testSmsForwarding("web_push"),
    invalidate: [["push-subscriptions"], ["sms-forwarding-queue"]],
    onSuccess: (res) => onToast(`Web Push test: ${res.message}`),
    onToast,
    errorFallback: "Failed to send Web Push test.",
  });

  const subscriptions = subsQuery.data?.subscriptions ?? [];
  const isThisDeviceSubscribed = Boolean(localEndpoint);
  const support =
    supportState === "supported"
      ? {
          tone: (isThisDeviceSubscribed ? "good" : "accent") as StatusTone,
          badge: isThisDeviceSubscribed ? "Enabled on This Device" : "Ready on This Device",
          note: null,
        }
      : SUPPORT_COPY[supportState];
  const isMutating = browserBusy || registerMut.isPending || deleteMut.isPending;

  const handleEnable = async () => {
    if (supportState !== "supported") return;
    setBrowserBusy(true);
    try {
      const vapidKey = subsQuery.data?.vapid_public_key || (await routerApi.getPushVapidKey()).public_key;
      const res = await subscribeThisBrowser(vapidKey, deviceLabel);
      if (!res.ok) return onToast(res.reason);
      setLocalEndpoint(res.payload.endpoint);
      await registerMut.mutateAsync(res.payload);
    } catch {
      // Mutation error toast is already surfaced by useApiMutation.
    } finally {
      setBrowserBusy(false);
    }
  };

  const handleDisable = async () => {
    setBrowserBusy(true);
    try {
      const { endpoint } = await unsubscribeThisBrowser();
      setLocalEndpoint(null);
      let targetId = localSubId;
      if (!targetId && endpoint) {
        try {
          const host = new URL(endpoint).host;
          const matching = subscriptions.filter((sub) => sub.endpoint_host === host);
          if (matching.length === 1) targetId = matching[0].id;
        } catch {
          // Ignore malformed endpoint URL.
        }
      }
      if (targetId && subscriptions.some((sub) => sub.id === targetId)) {
        await deleteMut.mutateAsync(targetId);
      } else {
        saveLocalSubscriptionId(null);
        setLocalSubId(null);
        onToast("Web Push disabled on this device.");
      }
    } finally {
      setBrowserBusy(false);
    }
  };

  const toggleBtn = supportState === "supported" && (
    <Button
      type="button"
      variant={compact || isThisDeviceSubscribed ? "outline" : "default"}
      size={compact ? "sm" : undefined}
      disabled={isMutating}
      onClick={() => void (isThisDeviceSubscribed ? handleDisable() : handleEnable())}
      className="gap-1.5"
    >
      {isThisDeviceSubscribed ? (
        <BellOff className="size-3.5" aria-hidden="true" />
      ) : (
        <BellRing className="size-3.5" aria-hidden="true" />
      )}
      <span>
        {isThisDeviceSubscribed
          ? isMutating
            ? "Updating..."
            : "Disable on This Device"
          : isMutating
            ? "Enabling..."
            : "Enable on This Device"}
      </span>
    </Button>
  );

  if (compact) {
    return (
      <div className="border-t border-border pt-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[0.8125rem] font-medium text-foreground">Browser / PWA Push</span>
            <StatusBadge tone={support.tone} label={support.badge} />
            {support.note && <InfoHint label="Browser Push status" text={support.note} />}
            <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
              {subscriptions.length} {subscriptions.length === 1 ? "device" : "devices"}
            </span>
          </div>
          {toggleBtn}
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-3" data-testid="web-push-controls">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <StatusBadge tone={support.tone} label={support.badge} />
          {support.note && <InfoHint label="Browser Push status" text={support.note} />}
          <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
            {subscriptions.length} registered {subscriptions.length === 1 ? "browser" : "browsers"}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {toggleBtn}
          <Button
            type="button"
            variant="outline"
            disabled={testPushMut.isPending}
            onClick={() => testPushMut.mutate()}
            className="gap-1.5"
          >
            <Send className="size-3.5" aria-hidden="true" />
            <span>{testPushMut.isPending ? "Sending..." : "Send Test Push"}</span>
          </Button>
        </div>
      </div>

      {supportState === "supported" && !isThisDeviceSubscribed && (
        <TextField
          id="web-push-device-label"
          label="Device Label (optional)"
          value={deviceLabel}
          onChange={(e) => setDeviceLabel(e.target.value)}
          placeholder="Travel Laptop"
          maxLength={64}
        />
      )}

      <QueryState
        isPending={subsQuery.isPending}
        isError={subsQuery.isError}
        hasData={Boolean(subsQuery.data)}
        loadingLabel="Loading registered browsers..."
        errorLabel="Unable to load Web Push subscriptions."
        onRetry={() => void subsQuery.refetch()}
      >
        {subscriptions.length === 0 ? (
          <p className="py-1 text-[0.8125rem] text-muted-foreground">
            No browsers subscribed to VAPID Web Push yet.
          </p>
        ) : (
          <div className="divide-y divide-border border-y border-border text-[0.8125rem]">
            {subscriptions.map((sub) => (
              <div key={sub.id} className="flex items-center justify-between gap-3 py-2.5">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="truncate font-medium text-foreground">{sub.label}</span>
                    {sub.id === localSubId && <StatusBadge tone="good" label="This Device" />}
                  </div>
                  <div className="truncate text-muted-foreground tabular-nums">
                    {sub.endpoint_host} ·{" "}
                    {sub.last_success_at
                      ? `Last sent ${formatTimeShort(sub.last_success_at)}`
                      : "Never delivered"}
                  </div>
                  {sub.last_error && <div className="truncate text-status-bad">{sub.last_error}</div>}
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="icon"
                  disabled={deleteMut.isPending}
                  onClick={() => deleteMut.mutate(sub.id)}
                  aria-label={`Remove ${sub.label}`}
                  className="shrink-0"
                >
                  <Trash2 className="size-4" aria-hidden="true" />
                </Button>
              </div>
            ))}
          </div>
        )}
      </QueryState>
    </div>
  );
}
