import { Menu, Moon, Sun } from "lucide-react";
import { memo } from "react";
import type { FreshnessState, SectionId, ThemeMode } from "@/api/types";
import { ConsoleSearchBar } from "@/components/ConsoleSearchBar";
import { NotificationCenterPopover } from "@/components/NotificationCenterPopover";
import { StatusBadge, type StatusTone } from "@/components/status";
import { Button } from "@/components/ui/button";
import { NAV_SECTION_BY_ID } from "@/lib/navigation";
import { STALE_WATCHDOG_MS } from "@/lib/sse";
import { cn } from "@/lib/utils";

const STALE_SECONDS = Math.round(STALE_WATCHDOG_MS / 1000);

const FRESHNESS_PILL: Record<FreshnessState, { label: string; tone: StatusTone }> = {
  live: { label: "Live", tone: "good" },
  stale: { label: `Stale (>${STALE_SECONDS}s)`, tone: "warn" },
  restarting: { label: "Restarting", tone: "warn" },
  offline: { label: "Offline", tone: "bad" },
};

export const TopHeader = memo(function TopHeader({
  activeSection,
  freshness,
  theme,
  onOpenMobileNav,
  onToggleTheme,
  onNavigate,
  onPrefetchSection,
  onToast,
}: {
  activeSection: SectionId;
  freshness: FreshnessState;
  theme: ThemeMode;
  onOpenMobileNav: () => void;
  onToggleTheme: () => void;
  onNavigate: (path: string) => void;
  onPrefetchSection?: (section: SectionId, sub?: string) => void;
  onToast: (msg: string) => void;
}) {
  const pill = FRESHNESS_PILL[freshness];
  const section = NAV_SECTION_BY_ID[activeSection];

  return (
    <header className="mobile-sticky-header sticky top-0 z-20 -mx-4 mb-4 flex items-center justify-between gap-1.5 border-b border-border/60 bg-background/95 px-3 pt-3.5 pb-3 backdrop-blur-sm sm:-mx-8 sm:gap-3 sm:px-8 sm:pt-6 sm:pb-4 lg:static lg:mx-0 lg:mb-0 lg:border-b-0 lg:bg-transparent lg:px-0 lg:pt-7 lg:pb-6 lg:backdrop-blur-none">
      <div className="flex min-w-0 items-center gap-2 sm:gap-3">
        <Button
          type="button"
          variant="outline"
          size="icon"
          className="size-10 shrink-0 sm:size-9 lg:hidden"
          onClick={onOpenMobileNav}
          aria-label="Open navigation menu"
        >
          <Menu className="size-4" strokeWidth={1.75} aria-hidden="true" />
        </Button>

        <h1 className="truncate text-[1.0625rem] leading-tight font-semibold tracking-[-0.02em] text-foreground sm:text-[1.5rem]">
          {section.compactTitle ? (
            <>
              <span className="sm:hidden">{section.compactTitle}</span>
              <span className="hidden sm:inline">{section.headerTitle}</span>
            </>
          ) : (
            section.headerTitle
          )}
        </h1>
      </div>

      <div className="flex shrink-0 items-center gap-1 sm:gap-2">
        <ConsoleSearchBar onNavigate={onNavigate} onPrefetchSection={onPrefetchSection} />

        <StatusBadge tone={pill.tone} label={pill.label} className="min-h-8 gap-1 px-2 sm:gap-2 sm:px-3" />

        <NotificationCenterPopover onNavigate={onNavigate} onToast={onToast} />

        <Button
          type="button"
          variant="outline"
          size="icon"
          onClick={onToggleTheme}
          aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
          className="relative size-10 sm:size-9"
        >
          <Sun
            className={cn(
              "size-4 transition-[opacity,transform] duration-200",
              theme === "dark" ? "scale-100 opacity-100" : "pointer-events-none absolute scale-50 opacity-0",
            )}
            strokeWidth={1.75}
            aria-hidden="true"
          />
          <Moon
            className={cn(
              "size-4 transition-[opacity,transform] duration-200",
              theme === "light" ? "scale-100 opacity-100" : "pointer-events-none absolute scale-50 opacity-0",
            )}
            strokeWidth={1.75}
            aria-hidden="true"
          />
        </Button>
      </div>
    </header>
  );
});
