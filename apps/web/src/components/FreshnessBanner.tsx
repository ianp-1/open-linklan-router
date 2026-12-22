import { AlertTriangle, RefreshCw, WifiOff } from "lucide-react";
import { useState } from "react";
import type { FreshnessState } from "@/api/types";
import { STALE_WATCHDOG_MS } from "@/lib/sse";
import { cn } from "@/lib/utils";

const STALE_SECONDS = Math.round(STALE_WATCHDOG_MS / 1000);

export function FreshnessBanner({
  freshness,
  lanIp,
  usbIp,
  trialSecondsRemaining,
  onRetry,
}: {
  freshness: FreshnessState;
  lanIp?: string | null;
  usbIp?: string | null;
  trialSecondsRemaining?: number | null;
  onRetry?: () => void | Promise<void>;
}) {
  const [retrying, setRetrying] = useState(false);
  if (freshness === "live") return null;

  const isOffline = freshness === "offline";
  const isRestarting = freshness === "restarting";
  const Icon = isOffline ? WifiOff : isRestarting ? RefreshCw : AlertTriangle;

  const handleRetry = async () => {
    if (!onRetry || retrying) return;
    setRetrying(true);
    try {
      await Promise.resolve(onRetry());
    } finally {
      setRetrying(false);
    }
  };

  const cleanUsbIp = usbIp?.trim();
  const cleanLanIp = lanIp?.trim();
  const offlineMessage =
    cleanUsbIp || cleanLanIp
      ? `Router link offline. Check ${[
          cleanUsbIp ? `USB RNDIS (${cleanUsbIp})` : null,
          cleanLanIp ? `Wi-Fi SoftAP (${cleanLanIp})` : null,
        ]
          .filter(Boolean)
          .join(" or ")}.`
      : "Router link offline. Check your USB RNDIS or Wi-Fi SoftAP connection.";
  const restartingMessage =
    trialSecondsRemaining != null && trialSecondsRemaining > 0
      ? `Router restarting (${trialSecondsRemaining}s OTA health trial active). Waiting for /api/health...`
      : "Router restarting (OTA health trial active). Waiting for /api/health...";

  return (
    <div
      role="status"
      aria-live="polite"
      className={cn(
        "mb-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border px-4 py-3 text-[0.8125rem] font-medium",
        isOffline
          ? "border-status-bad/30 bg-status-bad-soft text-status-bad"
          : "border-status-warn/30 bg-status-warn-soft text-status-warn",
      )}
    >
      <div className="flex items-center gap-2.5">
        <Icon
          className={cn("size-4 shrink-0", isRestarting && retrying && "motion-safe:animate-spin")}
          strokeWidth={1.75}
          aria-hidden="true"
        />
        <span>
          {isOffline
            ? offlineMessage
            : isRestarting
              ? restartingMessage
              : `Telemetry stream stale (>${STALE_SECONDS}s without heartbeat). Reconnecting...`}
        </span>
      </div>
      {onRetry && (
        <button
          type="button"
          onClick={() => void handleRetry()}
          disabled={retrying}
          className="inline-flex min-h-11 items-center gap-1.5 rounded-md border border-current/25 px-3 py-1 text-[0.8125rem] font-medium transition-colors hover:bg-card/40 active:scale-[0.98] disabled:opacity-60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-9"
        >
          <RefreshCw
            className={cn("size-3.5 shrink-0", retrying && "motion-safe:animate-spin")}
            strokeWidth={1.75}
            aria-hidden="true"
          />
          <span>{retrying ? "Checking..." : "Retry"}</span>
        </button>
      )}
    </div>
  );
}
