import { MutationCache, QueryCache, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import { Route, Switch, useLocation } from "wouter";
import { ApiRequestError, routerApi } from "@/api/client";
import type { SectionId, ThemeMode } from "@/api/types";
import { FreshnessBanner } from "@/components/FreshnessBanner";
import { MobileBottomNav, SidebarNav } from "@/components/SidebarNav";
import { TelemetryErrorBoundary } from "@/components/TelemetryErrorBoundary";
import { TopHeader } from "@/components/TopHeader";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { ConsoleUiProvider, useConfirmPrompt, useToast } from "@/contexts/ConsoleUiContext";
import { useRouterTelemetry } from "@/hooks/useRouterTelemetry";
import { NAV_SECTION_BY_ID, resolveLegacyPath, resolveSection } from "@/lib/navigation";
import { prefetchSection } from "@/lib/prefetch";
import {
  clearPersistedCache,
  consumeInlineAuthMeta,
  consumeInlineBootstrap,
  hydrateBootstrapCache,
} from "@/lib/queryCache";
import {
  recordClientLog,
  recordNavigationSpan,
  setTelemetryAppVersion,
  setTelemetryEnabled,
  setTelemetryPending,
} from "@/lib/telemetry";
import { DashboardPage } from "@/pages/DashboardPage";

const loadInternetPage = () => import("@/pages/InternetPage");
const loadNetworkPage = () => import("@/pages/NetworkPage");
const loadServicesPage = () => import("@/pages/ServicesPage");
const loadSettingsPage = () => import("@/pages/SettingsPage");
const loadAuthDialog = () => import("@/components/AuthDialog");

const InternetPage = lazy(loadInternetPage);
const NetworkPage = lazy(loadNetworkPage);
const ServicesPage = lazy(loadServicesPage);
const SettingsPage = lazy(loadSettingsPage);

type AuthDialogComponent = typeof import("@/components/AuthDialog").AuthDialog;
const initialAuthDialogPromise =
  typeof document !== "undefined" && document.querySelector('meta[name="linklan-auth"]')
    ? loadAuthDialog()
    : null;

function LazyAuthDialog(props: Parameters<AuthDialogComponent>[0]) {
  const [DialogComp, setDialogComp] = useState<AuthDialogComponent | null>(null);
  useEffect(() => {
    let active = true;
    const promise = initialAuthDialogPromise ?? loadAuthDialog();
    void promise.then((mod) => {
      if (active) setDialogComp(() => mod.AuthDialog);
    });
    return () => {
      active = false;
    };
  }, []);
  return DialogComp ? <DialogComp {...props} /> : null;
}

function prefetchPageChunk(section: SectionId): void {
  switch (section) {
    case "internet":
      void loadInternetPage();
      break;
    case "network":
      void loadNetworkPage();
      break;
    case "services":
      void loadServicesPage();
      break;
    case "settings":
      void loadSettingsPage();
      break;
    case "dashboard":
      break;
    default: {
      const _exhaustive: never = section;
      void _exhaustive;
      break;
    }
  }
}

function SectionLoadingFallback() {
  return (
    <section className="space-y-5" aria-busy="true" aria-label="Loading section">
      <div className="flex items-center gap-2">
        <Skeleton className="h-9 w-28 rounded-lg" />
        <Skeleton className="h-9 w-28 rounded-lg" />
        <Skeleton className="h-9 w-24 rounded-lg" />
      </div>
      <Card>
        <CardHeader className="gap-3">
          <Skeleton className="h-5 w-44" />
          <Skeleton className="h-6 w-24 rounded-full" />
        </CardHeader>
        <CardContent className="space-y-3">
          <Skeleton className="h-11 w-full rounded-lg" />
          <Skeleton className="h-11 w-full rounded-lg" />
          <Skeleton className="h-20 w-full rounded-lg" />
        </CardContent>
      </Card>
    </section>
  );
}

function safeStringifyKey(key: readonly unknown[] | undefined): string {
  if (!key) return "unnamed";
  try {
    return JSON.stringify(key);
  } catch {
    return String(key);
  }
}

function extractQueryApiAttrs(
  error: unknown,
  base: Record<string, string>,
): { severity: "debug" | "warn" | "error"; attrs: Record<string, string>; summary: string } {
  const attrs: Record<string, string> = { ...base };
  const isApiErr = error instanceof ApiRequestError;
  const status = isApiErr ? error.status : undefined;
  if (status !== undefined) attrs["http.status"] = String(status);
  if (isApiErr && error.apiError?.code) attrs["api.code"] = error.apiError.code;
  if (isApiErr && error.apiError?.request_id) attrs["api.request_id"] = error.apiError.request_id;
  const summary = error instanceof Error ? error.message : String(error);
  const severity = status === 401 ? "debug" : status === undefined || status >= 500 ? "error" : "warn";
  return { severity, attrs, summary };
}

const queryClient = new QueryClient({
  queryCache: new QueryCache({
    onError: (error, query) => {
      const key = safeStringifyKey(query.queryKey);
      const { severity, attrs, summary } = extractQueryApiAttrs(error, {
        "log.source": "react_query.query",
        "query.key": key,
      });
      recordClientLog(severity, `Query failed (${key}): ${summary}`, attrs);
    },
  }),
  mutationCache: new MutationCache({
    onError: (error, _variables, _context, mutation) => {
      const key = safeStringifyKey(mutation.options.mutationKey);
      const { severity, attrs, summary } = extractQueryApiAttrs(error, {
        "log.source": "react_query.mutation",
        "mutation.key": key,
      });
      recordClientLog(severity, `Mutation failed (${key}): ${summary}`, attrs);
    },
  }),
  defaultOptions: {
    queries: {
      staleTime: 60_000,
      gcTime: 10 * 60_000,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
  },
});
const initialInlineAuthMode = consumeInlineAuthMeta();
let initialInlineBootstrap = false;
if (initialInlineAuthMode) {
  clearPersistedCache();
} else {
  initialInlineBootstrap = consumeInlineBootstrap(queryClient);
  if (!initialInlineBootstrap) {
    hydrateBootstrapCache(queryClient);
  }
}

const THEME_STORAGE_KEY = "open-linklan.theme";

function getInitialTheme(): ThemeMode {
  if (typeof window === "undefined") return "light";
  const param = new URLSearchParams(window.location.search).get("theme");
  if (param === "dark" || param === "light") return param;
  try {
    const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "dark" || saved === "light") return saved;
  } catch {
    // Ignore storage access errors
  }
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function ConsoleShell() {
  const [location, setLocation] = useLocation();
  const [theme, setTheme] = useState<ThemeMode>(getInitialTheme);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const requestConfirm = useConfirmPrompt();
  const showToast = useToast();

  const telemetry = useRouterTelemetry({
    initialAuthMode: initialInlineAuthMode ?? "authenticated",
    hasInitialBootstrap: initialInlineBootstrap,
    onLiveToast: showToast,
  });
  const search = typeof window !== "undefined" ? window.location.search : "";
  const legacyRedirect = resolveLegacyPath(location, search);
  const activeSection = resolveSection(legacyRedirect ?? location);

  useEffect(() => {
    if (legacyRedirect) {
      setLocation(legacyRedirect, { replace: true });
    }
  }, [legacyRedirect, setLocation]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", theme === "dark");
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  const toggleTheme = useCallback(() => {
    setTheme((prev) => {
      const next: ThemeMode = prev === "dark" ? "light" : "dark";
      try {
        window.localStorage.setItem(THEME_STORAGE_KEY, next);
      } catch {
        // Ignore storage write errors
      }
      return next;
    });
  }, []);

  useEffect(() => {
    if (telemetry.authMode !== "authenticated") {
      setTelemetryPending();
      return;
    }
    if (telemetry.observability) {
      setTelemetryEnabled(telemetry.observability.enabled);
    }
  }, [telemetry.authMode, telemetry.observability]);

  const handlePrefetchSection = useCallback((sec: SectionId, sub?: string) => {
    prefetchPageChunk(sec);
    prefetchSection(queryClient, sec, sub);
  }, []);

  useEffect(() => {
    if (telemetry.authMode !== "authenticated") return;
    const warmChunks = () => {
      void loadInternetPage();
      void loadNetworkPage();
      void loadServicesPage();
      void loadSettingsPage();
    };
    const timer = window.setTimeout(warmChunks, 0);
    return () => window.clearTimeout(timer);
  }, [telemetry.authMode]);

  useEffect(() => {
    setTelemetryAppVersion(telemetry.status?.version ?? telemetry.ota?.current_version ?? null);
  }, [telemetry.status?.version, telemetry.ota?.current_version]);

  useEffect(() => {
    const name = telemetry.status?.device_name?.trim();
    document.title = name ? `open-linklan | ${name} Console` : "open-linklan | Router Console";
  }, [telemetry.status?.device_name]);

  useEffect(() => {
    recordNavigationSpan(location, activeSection);
  }, [location, activeSection]);

  const handleSignOut = async () => {
    recordClientLog("info", "Shell action: sign out", { "ui.action": "sign_out" });
    try {
      await routerApi.logout();
    } catch {
      // Clear local session state even if cookie expired
    }
    telemetry.handleSignOutCleanup();
  };

  const paZone =
    telemetry.thermals?.zones.find((z) => z.key === "mtktsbtsnrpa") ?? telemetry.thermals?.zones[0];

  const dashboard = (
    <DashboardPage
      status={telemetry.status}
      history={telemetry.history}
      clients={telemetry.clients}
      charging={telemetry.charging}
      thermals={telemetry.thermals}
      freshness={telemetry.freshness}
      navigate={setLocation}
      onPrefetchSection={handlePrefetchSection}
    />
  );

  return (
    <div className="min-h-dvh w-full overflow-x-clip bg-background text-foreground">
      <div className="flex min-h-dvh w-full">
        <SidebarNav
          activeSection={activeSection}
          freshness={telemetry.freshness}
          deviceName={telemetry.status?.device_name}
          trialSecondsRemaining={telemetry.ota?.trial_seconds_remaining}
          batteryPct={telemetry.status?.battery_pct ?? null}
          paTempC={paZone ? paZone.temp_c : null}
          mobileOpen={mobileNavOpen}
          onCloseMobile={() => setMobileNavOpen(false)}
          onNavigateSection={(sec) => setLocation(NAV_SECTION_BY_ID[sec].defaultPath)}
          onPrefetchSection={handlePrefetchSection}
          onSignOut={() => void handleSignOut()}
        />

        <div className="flex min-h-dvh min-w-0 flex-1 flex-col">
          <div className="mx-auto w-full max-w-[1280px] flex-1 px-4 pb-8 sm:px-8 lg:pb-10">
            <TopHeader
              activeSection={activeSection}
              freshness={telemetry.freshness}
              theme={theme}
              onOpenMobileNav={() => setMobileNavOpen(true)}
              onToggleTheme={toggleTheme}
              onNavigate={setLocation}
              onPrefetchSection={handlePrefetchSection}
              onToast={showToast}
            />
            <FreshnessBanner
              freshness={telemetry.freshness}
              lanIp={telemetry.status?.lan_ip}
              usbIp={telemetry.status?.usb_ip}
              trialSecondsRemaining={telemetry.ota?.trial_seconds_remaining}
              onRetry={() => void telemetry.refreshAll()}
            />

            <main className="@container min-w-0">
              {legacyRedirect ? (
                <SectionLoadingFallback />
              ) : (
                <Suspense fallback={<SectionLoadingFallback />}>
                  <Switch>
                    <Route path="/">{dashboard}</Route>
                    <Route path="/internet/:sub?">
                      {(params) => (
                        <InternetPage
                          activeSub={params.sub}
                          status={telemetry.status}
                          freshness={telemetry.freshness}
                          navigate={setLocation}
                          onRequestConfirm={requestConfirm}
                          onToast={showToast}
                        />
                      )}
                    </Route>
                    <Route path="/network/:sub?">
                      {(params) => (
                        <NetworkPage
                          activeSub={params.sub}
                          status={telemetry.status}
                          clients={telemetry.clients}
                          navigate={setLocation}
                          onRequestConfirm={requestConfirm}
                          onToast={showToast}
                        />
                      )}
                    </Route>
                    <Route path="/services/:sub?">
                      {(params) => (
                        <ServicesPage activeSub={params.sub} navigate={setLocation} onToast={showToast} />
                      )}
                    </Route>
                    <Route path="/settings/:sec?">
                      {(params) => (
                        <SettingsPage
                          activeSub={params.sec}
                          status={telemetry.status}
                          charging={telemetry.charging}
                          thermals={telemetry.thermals}
                          lcd={telemetry.lcd}
                          ota={telemetry.ota}
                          navigate={setLocation}
                          onRequestConfirm={requestConfirm}
                          onRebooting={telemetry.setRebooting}
                          onToast={showToast}
                        />
                      )}
                    </Route>
                    <Route>{dashboard}</Route>
                  </Switch>
                </Suspense>
              )}
            </main>
          </div>

          <MobileBottomNav
            activeSection={activeSection}
            onNavigateSection={(sec) => setLocation(NAV_SECTION_BY_ID[sec].defaultPath)}
            onPrefetchSection={handlePrefetchSection}
          />
        </div>
      </div>

      {telemetry.authMode !== "authenticated" && (
        <LazyAuthDialog
          mode={telemetry.authMode}
          deviceName={telemetry.status?.device_name}
          onSuccess={telemetry.handleAuthSuccess}
          onSwitchMode={telemetry.setAuthMode}
        />
      )}
    </div>
  );
}

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <TelemetryErrorBoundary>
        <ConsoleUiProvider>
          <ConsoleShell />
        </ConsoleUiProvider>
      </TelemetryErrorBoundary>
    </QueryClientProvider>
  );
}

export default App;
