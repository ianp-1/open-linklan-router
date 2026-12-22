import { ExternalLink, ShieldAlert } from "lucide-react";
import { useEffect, useState } from "react";
import type { CaptivePortalStatus } from "@/api/types";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { formatCountdownSeconds, isSafePortalUrl } from "@/lib/wan";

const TTL_OPTIONS = [
  { value: 180, label: "3 min" },
  { value: 300, label: "5 min" },
  { value: 600, label: "10 min" },
] as const;

export function CaptivePortalBanner({
  captive,
  isPending,
  onToggleAssist,
}: {
  captive: CaptivePortalStatus;
  isPending: boolean;
  onToggleAssist: (enabled: boolean, ttlS?: number) => void;
}) {
  const [ttlS, setTtlS] = useState(180);
  const [remainingS, setRemainingS] = useState(captive.assist_remaining_s);

  useEffect(() => {
    setRemainingS(captive.assist_remaining_s);
  }, [captive.assist_remaining_s]);

  useEffect(() => {
    if (captive.state !== "assist_active") return;
    const timer = setInterval(() => {
      setRemainingS((prev) => Math.max(0, prev - 1));
    }, 1000);
    return () => clearInterval(timer);
  }, [captive.state]);

  if (captive.state === "clear") return null;

  const isAssistActive = captive.state === "assist_active";
  const portalUrl = isSafePortalUrl(captive.portal_url) ? captive.portal_url : null;

  return (
    <section
      role="status"
      aria-live="polite"
      aria-label="Captive portal assist"
      className="flex flex-col gap-4 rounded-xl border border-status-warn/35 bg-status-warn-soft p-5 sm:flex-row sm:items-center sm:justify-between"
    >
      <div className="flex min-w-0 items-start gap-3">
        <ShieldAlert
          className="mt-0.5 size-5 shrink-0 text-status-warn"
          strokeWidth={1.75}
          aria-hidden="true"
        />
        <div className="min-w-0 space-y-1">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <h2 className="text-base leading-tight font-semibold text-foreground">
              {isAssistActive ? "Captive Portal Assist Active" : "Captive Portal Detected"}
            </h2>
            {isAssistActive && (
              <span className="text-[0.8125rem] font-semibold text-status-warn tabular-nums">
                {formatCountdownSeconds(remainingS)} remaining
              </span>
            )}
          </div>
          <p className="max-w-[65ch] text-[0.8125rem] text-foreground/85">
            {isAssistActive
              ? "Local DoH :53 redirection is temporarily paused so the sign-in page can load. Encryption restores automatically when internet validates or the timer expires."
              : "Upstream requires sign-in before routing traffic. Enable Assist to temporarily pause DoH :53 redirection with automatic restore."}
          </p>
        </div>
      </div>

      <div className="flex shrink-0 flex-wrap items-center gap-2">
        {portalUrl && (
          <Button
            type="button"
            variant="outline"
            onClick={() => window.open(portalUrl, "_blank", "noopener,noreferrer")}
            className="gap-1.5"
          >
            <ExternalLink className="size-4" strokeWidth={1.75} aria-hidden="true" />
            <span>Open Portal</span>
          </Button>
        )}
        {!isAssistActive && (
          <div className="w-[104px]">
            <Select
              aria-label="Captive portal assist duration"
              value={String(ttlS)}
              onChange={(e) => setTtlS(Number(e.target.value))}
            >
              {TTL_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </Select>
          </div>
        )}
        <Button
          type="button"
          variant={isAssistActive ? "outline" : "default"}
          disabled={isPending}
          onClick={() => onToggleAssist(!isAssistActive, isAssistActive ? undefined : ttlS)}
        >
          {isPending ? "Updating…" : isAssistActive ? "Disable Assist" : "Enable Assist"}
        </Button>
      </div>
    </section>
  );
}
