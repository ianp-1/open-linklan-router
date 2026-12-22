import { useQuery } from "@tanstack/react-query";
import { Bell, CheckCheck, Copy, MessageSquare, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import { StatusBadge, type StatusTone } from "@/components/status";
import { Button } from "@/components/ui/button";
import { copyToClipboard } from "@/lib/format";
import {
  clearAll,
  type InAppNotificationItem,
  markAllRead,
  markNotificationRead,
  type NotificationSeverity,
  seedRecentAlerts,
} from "@/lib/notifications";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";
import { detectWebPushSupport, getCurrentPushEndpoint, type WebPushSupportState } from "@/lib/webPush";

interface NotificationCenterPanelProps {
  panelId: string;
  items: readonly InAppNotificationItem[];
  unreadCount: number;
  hasUnreadCritical: boolean;
  onClose: () => void;
  onNavigate: (path: string) => void;
  onToast: (msg: string) => void;
}

function severityTone(severity: NotificationSeverity): StatusTone {
  switch (severity) {
    case "critical":
      return "bad";
    case "warn":
      return "warn";
    default:
      return "neutral";
  }
}

function pushStatusSummary(
  support: WebPushSupportState,
  endpoint: string | null,
): {
  label: string;
  tone: StatusTone;
} {
  if (support === "supported") {
    return endpoint
      ? { label: "PWA Push Active", tone: "good" }
      : { label: "PWA Push Ready", tone: "accent" };
  }
  if (support === "ios_install_required") {
    return { label: "Add to Home Screen for Push", tone: "warn" };
  }
  if (support === "insecure_context") {
    return { label: "HTTPS Required for Push", tone: "neutral" };
  }
  return { label: "Live SSE Only", tone: "neutral" };
}

export function NotificationCenterPanel({
  panelId,
  items,
  unreadCount,
  hasUnreadCritical,
  onClose,
  onNavigate,
  onToast,
}: NotificationCenterPanelProps) {
  const [supportState] = useState<WebPushSupportState>(() => detectWebPushSupport());
  const [pushEndpoint, setPushEndpoint] = useState<string | null>(null);

  const alertsQuery = useQuery({
    queryKey: ["services-alerts"],
    queryFn: routerApi.getRouterAlerts,
    staleTime: 30_000,
  });

  useEffect(() => {
    if (alertsQuery.data?.recent_alerts) {
      seedRecentAlerts(alertsQuery.data.recent_alerts);
    }
  }, [alertsQuery.data]);

  useEffect(() => {
    if (supportState !== "supported") return;
    let active = true;
    void getCurrentPushEndpoint().then((endpoint) => {
      if (active) setPushEndpoint(endpoint);
    });
    return () => {
      active = false;
    };
  }, [supportState]);

  const pushSummary = pushStatusSummary(supportState, pushEndpoint);

  const navigateAndClose = (path: string, item?: InAppNotificationItem) => {
    if (item) markNotificationRead(item.id);
    onClose();
    onNavigate(path);
  };

  return (
    <div
      id={panelId}
      role="dialog"
      aria-label="Notifications"
      data-testid="notifications-popover"
      className="smooth-shadow-ring-lg fixed inset-x-3 top-16 z-50 overflow-hidden rounded-xl bg-popover text-popover-foreground outline-none sm:absolute sm:inset-x-auto sm:top-full sm:right-0 sm:mt-2 sm:w-[23rem]"
    >
      <div className="flex items-center justify-between gap-2 border-b border-border px-4 py-3">
        <div className="flex min-w-0 items-center gap-2">
          <span className="text-sm font-semibold text-foreground">Notifications</span>
          {unreadCount > 0 && (
            <StatusBadge
              tone={hasUnreadCritical ? "bad" : "accent"}
              label={`${unreadCount} unread`}
              dot={false}
              className="tabular-nums"
            />
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            disabled={unreadCount === 0}
            onClick={markAllRead}
            className="inline-flex min-h-11 items-center gap-1 rounded-md px-2 text-[0.8125rem] font-medium text-primary-text outline-none transition-colors hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-45 sm:min-h-9"
          >
            <CheckCheck className="size-3.5" aria-hidden="true" />
            <span>Mark all read</span>
          </button>
          <button
            type="button"
            disabled={items.length === 0}
            onClick={clearAll}
            aria-label="Clear notifications"
            className="inline-flex min-h-11 min-w-11 items-center justify-center rounded-md text-muted-foreground outline-none transition-colors hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-45 sm:min-h-9 sm:min-w-9"
          >
            <Trash2 className="size-3.5" aria-hidden="true" />
          </button>
        </div>
      </div>

      <div className="flex items-center justify-between gap-2 border-b border-border bg-muted/35 px-4 py-2">
        <StatusBadge tone={pushSummary.tone} label={pushSummary.label} />
        <button
          type="button"
          onClick={() => navigateAndClose("/services/automation")}
          className="inline-flex min-h-11 items-center rounded-md px-2 text-[0.8125rem] font-medium text-primary-text outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8"
        >
          Configure
        </button>
      </div>

      <div className="max-h-[min(22rem,55dvh)] overflow-y-auto">
        {items.length === 0 ? (
          <div className="px-4 py-8 text-center text-[0.8125rem] text-muted-foreground">
            No recent router alerts or SMS arrivals yet.
          </div>
        ) : (
          <div className="divide-y divide-border">
            {items.map((item) => (
              <div key={item.id} className={cn("space-y-1.5 px-4 py-3", !item.read && "bg-accent/35")}>
                <div className="flex items-start justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5">
                    {!item.read && (
                      <>
                        <span className="size-2 shrink-0 rounded-full bg-primary" aria-hidden="true" />
                        <span className="sr-only">Unread</span>
                      </>
                    )}
                    <span className="truncate text-[0.8125rem] font-semibold text-foreground">
                      {item.title}
                    </span>
                  </div>
                  <StatusBadge
                    tone={severityTone(item.severity)}
                    label={item.type === "sms" ? "SMS" : safeEnumLabel(item.severity)}
                    className="shrink-0"
                  />
                </div>

                <p className="line-clamp-2 text-[0.8125rem] text-muted-foreground">{item.body}</p>

                <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
                  <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
                    {formatTimeShort(item.timestamp)}
                  </span>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {item.type === "sms" && item.otpCode && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => {
                          markNotificationRead(item.id);
                          const code = item.otpCode as string;
                          void copyToClipboard(code).then((ok) => {
                            onToast(ok ? `Copied OTP ${code}` : "Clipboard unavailable.");
                          });
                        }}
                        className="h-11 gap-1 px-2.5 text-[0.8125rem] sm:h-8"
                      >
                        <Copy className="size-3.5" aria-hidden="true" />
                        <span>Copy OTP</span>
                      </Button>
                    )}
                    <button
                      type="button"
                      onClick={() => navigateAndClose(item.route, item)}
                      className="inline-flex min-h-11 items-center rounded-md px-2 text-[0.8125rem] font-medium text-primary-text outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8"
                    >
                      {item.type === "sms" ? "Open SMS" : "Open Alerts"}
                    </button>
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      <div className="flex items-center justify-between gap-2 border-t border-border bg-muted/35 px-4 py-2">
        <button
          type="button"
          onClick={() => navigateAndClose("/services/automation")}
          className="inline-flex min-h-11 items-center gap-1.5 rounded-md px-2 text-[0.8125rem] font-medium text-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring sm:min-h-9"
        >
          <Bell className="size-3.5 text-primary-text" aria-hidden="true" />
          <span>Alerts</span>
        </button>
        <button
          type="button"
          onClick={() => navigateAndClose("/internet/sms")}
          className="inline-flex min-h-11 items-center gap-1.5 rounded-md px-2 text-[0.8125rem] font-medium text-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring sm:min-h-9"
        >
          <MessageSquare className="size-3.5 text-primary-text" aria-hidden="true" />
          <span>SMS</span>
        </button>
      </div>
    </div>
  );
}
