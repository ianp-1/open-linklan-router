import { Bell } from "lucide-react";
import { lazy, Suspense, useEffect, useId, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useNotifications } from "@/lib/notifications";
import { cn } from "@/lib/utils";

const LazyNotificationCenterPanel = lazy(() =>
  import("@/components/NotificationCenterPanel").then((m) => ({
    default: m.NotificationCenterPanel,
  })),
);

interface NotificationCenterPopoverProps {
  onNavigate: (path: string) => void;
  onToast: (msg: string) => void;
}

export function NotificationCenterPopover({ onNavigate, onToast }: NotificationCenterPopoverProps) {
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelId = useId();
  const { items, unreadCount } = useNotifications();

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const hasUnreadCritical = items.some((item) => !item.read && item.severity === "critical");

  return (
    <div ref={containerRef} className="relative">
      <Button
        ref={triggerRef}
        type="button"
        variant="outline"
        size="icon"
        aria-label={unreadCount > 0 ? `Notifications (${unreadCount} unread)` : "Notifications"}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-controls={open ? panelId : undefined}
        data-testid="header-notifications-btn"
        onClick={() => setOpen((prev) => !prev)}
        className="relative size-10 sm:size-9"
      >
        <Bell className="size-4" strokeWidth={1.75} aria-hidden="true" />
        {unreadCount > 0 && (
          <span
            data-testid="header-notifications-badge"
            className={cn(
              "pointer-events-none absolute -top-1.5 -right-1.5 inline-flex h-5 min-w-5 items-center justify-center rounded-full px-1 text-[0.8125rem] leading-none font-semibold tabular-nums",
              hasUnreadCritical ? "bg-destructive-fill text-white" : "bg-primary text-primary-foreground",
            )}
          >
            {unreadCount > 99 ? "99+" : unreadCount}
          </span>
        )}
      </Button>

      {open && (
        <Suspense fallback={null}>
          <LazyNotificationCenterPanel
            panelId={panelId}
            items={items}
            unreadCount={unreadCount}
            hasUnreadCritical={hasUnreadCritical}
            onClose={() => setOpen(false)}
            onNavigate={onNavigate}
            onToast={onToast}
          />
        </Suspense>
      )}
    </div>
  );
}
