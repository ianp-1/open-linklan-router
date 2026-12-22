import type { ReactNode } from "react";
import type { ConnectedClient } from "@/api/types";
import { Badge } from "@/components/ui/badge";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

export type StatusTone = "good" | "warn" | "bad" | "accent" | "neutral";

const TONE_MAP: Record<StatusTone, { badge: string; dot: string }> = {
  good: { badge: "bg-status-good-soft text-status-good", dot: "bg-status-good" },
  warn: { badge: "bg-status-warn-soft text-status-warn", dot: "bg-status-warn" },
  bad: { badge: "bg-status-bad-soft text-status-bad", dot: "bg-status-bad" },
  accent: { badge: "bg-primary/12 text-primary-text", dot: "bg-primary" },
  neutral: { badge: "bg-muted text-muted-foreground", dot: "bg-muted-foreground/60" },
};

export function StatusBadge({
  tone = "neutral",
  label,
  dot = true,
  className,
}: {
  tone?: StatusTone;
  label: ReactNode;
  dot?: boolean;
  className?: string;
}) {
  const styles = TONE_MAP[tone];
  return (
    <Badge className={cn(styles.badge, className)}>
      {dot && <span className={cn("size-1.5 shrink-0 rounded-full", styles.dot)} aria-hidden="true" />}
      {label}
    </Badge>
  );
}

export function formatConnectionLabel(connection: ConnectedClient["connection"], short = false): string {
  switch (connection) {
    case "usb-rndis":
      return short ? "USB-C" : "USB-C RNDIS";
    case "wifi-5g":
      return short ? "5 GHz" : "5 GHz Wi-Fi";
    case "wifi-2g4":
      return short ? "2.4 GHz" : "2.4 GHz Wi-Fi";
    default:
      return safeEnumLabel(connection);
  }
}
