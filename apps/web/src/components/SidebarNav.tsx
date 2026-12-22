import { Globe, LayoutGrid, LogOut, Settings, Shield, Wifi } from "lucide-react";
import { lazy, memo, Suspense, useEffect, useId, useState } from "react";
import type { FreshnessState, SectionId } from "@/api/types";
import { Button } from "@/components/ui/button";
import { NAV_SECTIONS } from "@/lib/navigation";
import { STALE_WATCHDOG_MS } from "@/lib/sse";
import { cn } from "@/lib/utils";

const MobileNavDialog = lazy(() => import("@/components/MobileNavDialog"));

interface SidebarNavProps {
  activeSection: SectionId;
  freshness: FreshnessState;
  deviceName?: string | null;
  trialSecondsRemaining?: number | null;
  batteryPct: number | null;
  paTempC: number | null;
  mobileOpen: boolean;
  onCloseMobile: () => void;
  onNavigateSection: (section: SectionId) => void;
  onPrefetchSection?: (section: SectionId) => void;
  onSignOut: () => void;
}

const SECTION_ICONS: Readonly<Record<SectionId, typeof LayoutGrid>> = {
  dashboard: LayoutGrid,
  internet: Globe,
  network: Wifi,
  services: Shield,
  settings: Settings,
};

const NAV_ITEMS = NAV_SECTIONS.map((section) => ({
  id: section.id,
  label: section.label,
  icon: SECTION_ICONS[section.id],
}));

const STALE_SECONDS = Math.round(STALE_WATCHDOG_MS / 1000);

function getFreshnessMeta(
  freshness: FreshnessState,
  trialSecondsRemaining?: number | null,
): { label: string; dotClass: string } {
  switch (freshness) {
    case "live":
      return { label: "Live · 1 Hz", dotClass: "bg-status-good" };
    case "stale":
      return { label: `Stale (>${STALE_SECONDS}s)`, dotClass: "bg-status-warn" };
    case "restarting":
      return {
        label:
          trialSecondsRemaining != null && trialSecondsRemaining > 0
            ? `Restarting (${trialSecondsRemaining}s)`
            : "Restarting",
        dotClass: "bg-status-warn",
      };
    case "offline":
      return { label: "Offline", dotClass: "bg-status-bad" };
  }
}

function BrandMark() {
  const uid = useId();
  const bgId = `${uid}-bg`;
  const relayId = `${uid}-relay`;
  return (
    <svg
      width="32"
      height="32"
      viewBox="0 0 1024 1024"
      fill="none"
      aria-hidden="true"
      className="size-8 shrink-0"
    >
      <defs>
        <linearGradient id={bgId} x1="0" y1="0" x2="0" y2="1024" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#0A7CFF" />
          <stop offset="100%" stopColor="#0052C2" />
        </linearGradient>
        <linearGradient id={relayId} x1="0" y1="246" x2="0" y2="778" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#EBF6FF" />
          <stop offset="100%" stopColor="#C2E3FF" />
        </linearGradient>
      </defs>
      <rect width="1024" height="1024" rx="224" fill={`url(#${bgId})`} />
      <g>
        <path
          d="M 438 324 H 629 M 395 700 H 586"
          fill="none"
          stroke={`url(#${relayId})`}
          strokeWidth="44"
          strokeLinecap="butt"
        />
        <path
          d="M 404.6 404.6 L 619.4 619.4"
          fill="none"
          stroke="#FFFFFF"
          strokeWidth="56"
          strokeLinecap="butt"
        />
        <circle cx="700" cy="324" r="78" fill={`url(#${relayId})`} />
        <circle cx="324" cy="700" r="78" fill={`url(#${relayId})`} />
        <circle cx="324" cy="324" r="94" fill="none" stroke="#FFFFFF" strokeWidth="52" />
        <circle cx="700" cy="700" r="94" fill="none" stroke="#FFFFFF" strokeWidth="52" />
      </g>
    </svg>
  );
}

function SidebarBody({
  activeSection,
  freshness,
  deviceName,
  trialSecondsRemaining,
  batteryPct,
  paTempC,
  onNavigateSection,
  onPrefetchSection,
  onSignOut,
}: Omit<SidebarNavProps, "mobileOpen" | "onCloseMobile">) {
  const activeFreshness = getFreshnessMeta(freshness, trialSecondsRemaining);
  const displayName = deviceName?.trim() || "Router";

  return (
    <div className="flex h-full flex-col justify-between">
      <div>
        <div className="flex items-center gap-3 px-5 pt-7 pb-6">
          <BrandMark />
          <div className="min-w-0">
            <div className="text-[1.125rem] leading-tight font-semibold tracking-[-0.02em] text-foreground">
              open-linklan
            </div>
            <div className="mt-0.5 text-[0.8125rem] leading-tight text-muted-foreground">
              {displayName} Local Router
            </div>
          </div>
        </div>

        <nav className="flex flex-col gap-1 px-3" aria-label="Router sections">
          {NAV_ITEMS.map(({ id, label, icon: Icon }) => {
            const isActive = activeSection === id;
            return (
              <button
                key={id}
                type="button"
                onClick={() => onNavigateSection(id)}
                onMouseEnter={() => onPrefetchSection?.(id)}
                onFocus={() => onPrefetchSection?.(id)}
                onTouchStart={() => onPrefetchSection?.(id)}
                aria-current={isActive ? "page" : undefined}
                className={cn(
                  "flex min-h-11 w-full items-center gap-3 rounded-lg px-3 py-2 text-left text-sm font-medium outline-none active:scale-[0.99] focus-visible:ring-2 focus-visible:ring-ring",
                  isActive
                    ? "bg-accent text-accent-foreground"
                    : "text-muted-foreground hover:bg-muted/70 hover:text-foreground",
                )}
              >
                <Icon className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
                <span className="truncate">{label}</span>
              </button>
            );
          })}
        </nav>
      </div>

      <div className="flex flex-col gap-2.5 border-t border-border p-4">
        <div
          className="flex items-center gap-2 px-0.5 text-[0.8125rem] text-muted-foreground tabular-nums"
          title={activeFreshness.label}
        >
          <span className={cn("size-2 shrink-0 rounded-full", activeFreshness.dotClass)} aria-hidden="true" />
          <span className="sr-only">{activeFreshness.label}: </span>
          <span className="truncate">
            {displayName}
            {batteryPct !== null ? ` · ${batteryPct}%` : ""}
            {paTempC !== null ? ` · ${paTempC.toFixed(1)}°C` : ""}
          </span>
        </div>

        <Button
          type="button"
          variant="ghost"
          onClick={onSignOut}
          className="w-full justify-start text-muted-foreground hover:text-foreground"
        >
          <LogOut className="size-4" strokeWidth={1.75} aria-hidden="true" />
          <span>Sign Out</span>
        </Button>
      </div>
    </div>
  );
}

export const SidebarNav = memo(function SidebarNav({
  mobileOpen,
  onCloseMobile,
  onNavigateSection,
  onPrefetchSection,
  onSignOut,
  ...bodyProps
}: SidebarNavProps) {
  const [mobileMounted, setMobileMounted] = useState(mobileOpen);
  useEffect(() => {
    if (mobileOpen) setMobileMounted(true);
  }, [mobileOpen]);

  return (
    <>
      <aside className="sticky top-0 hidden h-dvh w-[236px] shrink-0 flex-col border-r border-border bg-rail lg:flex">
        <SidebarBody
          {...bodyProps}
          onNavigateSection={onNavigateSection}
          onPrefetchSection={onPrefetchSection}
          onSignOut={onSignOut}
        />
      </aside>

      {mobileMounted && (
        <Suspense fallback={null}>
          <MobileNavDialog open={mobileOpen} onClose={onCloseMobile}>
            <SidebarBody
              {...bodyProps}
              onNavigateSection={(sec) => {
                onNavigateSection(sec);
                onCloseMobile();
              }}
              onPrefetchSection={onPrefetchSection}
              onSignOut={() => {
                onCloseMobile();
                onSignOut();
              }}
            />
          </MobileNavDialog>
        </Suspense>
      )}
    </>
  );
});

export const MobileBottomNav = memo(function MobileBottomNav({
  activeSection,
  onNavigateSection,
  onPrefetchSection,
}: {
  activeSection: SectionId;
  onNavigateSection: (section: SectionId) => void;
  onPrefetchSection?: (section: SectionId) => void;
}) {
  return (
    <nav
      aria-label="Mobile sections"
      className="mobile-tab-bar sticky bottom-0 z-30 mt-auto w-full border-t border-border bg-card/95 pb-[env(safe-area-inset-bottom)] backdrop-blur-md lg:hidden"
    >
      <div className="grid w-full grid-cols-5">
        {NAV_ITEMS.map(({ id, label, icon: Icon }) => {
          const isActive = activeSection === id;
          return (
            <button
              key={id}
              type="button"
              onClick={() => onNavigateSection(id)}
              onMouseEnter={() => onPrefetchSection?.(id)}
              onFocus={() => onPrefetchSection?.(id)}
              onTouchStart={() => onPrefetchSection?.(id)}
              aria-current={isActive ? "page" : undefined}
              className={cn(
                "flex min-h-14 flex-col items-center justify-center gap-0.5 px-0.5 py-1.5 text-[0.8125rem] leading-tight outline-none active:scale-[0.97] focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
                isActive
                  ? "font-semibold text-primary-text"
                  : "font-medium text-muted-foreground hover:text-foreground",
              )}
            >
              <span
                className={cn(
                  "flex items-center justify-center rounded-full px-3 py-0.5 transition-colors duration-150",
                  isActive ? "bg-accent text-accent-foreground" : "bg-transparent",
                )}
              >
                <Icon className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
              </span>
              <span className="max-w-full whitespace-nowrap">{label}</span>
            </button>
          );
        })}
      </div>
    </nav>
  );
});
