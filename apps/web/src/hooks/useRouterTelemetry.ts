import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type ApiRequestError, routerApi, setUnauthorizedListener } from "@/api/client";
import type {
  AuthMode,
  BootstrapSnapshot,
  ClientsResponse,
  FreshnessState,
  LcdSettings,
  ObservabilityStatus,
  OtaStatus,
  PowerChargingStatus,
  PowerThermalsStatus,
  RouterStatus,
  SseEvent,
  TelemetryHistory,
} from "@/api/types";
import {
  applyBootstrapIfFresh,
  applySseEventToCache,
  getBootstrapMutationEpoch,
  mergeTelemetryHistory,
  resetBootstrapCache,
} from "@/hooks/sseCacheReducer";
import { MAX_PERSISTED_HISTORY_SAMPLES } from "@/lib/queryCache";
import { SseClient, type SseClientOptions, type SseConnectionStatus } from "@/lib/sseClient";
import { recordClientLog } from "@/lib/telemetry";

export { applySseEventToCache, mergeTelemetryHistory } from "@/hooks/sseCacheReducer";

export function deriveFreshnessState(params: {
  sseStatus: SseConnectionStatus;
  ota?: OtaStatus;
  rebooting: boolean;
}): FreshnessState {
  if (params.rebooting || params.ota?.trial_active || params.ota?.trial_status === "running") {
    return "restarting";
  }
  if (params.sseStatus === "offline") return "offline";
  if (params.sseStatus === "stale") return "stale";
  return "live";
}

export interface UseRouterTelemetryOptions {
  initialAuthMode?: AuthMode;
  hasInitialBootstrap?: boolean;
  onLiveToast?: (message: string) => void;
}

export function useRouterTelemetry(options: UseRouterTelemetryOptions = {}) {
  const queryClient = useQueryClient();
  const [authMode, setAuthMode] = useState<AuthMode>(options.initialAuthMode ?? "authenticated");
  const [sseStatus, setSseStatus] = useState<SseConnectionStatus>("live");
  const [esimDownloadActive, setEsimDownloadActive] = useState(false);
  const [rebooting, setRebooting] = useState(false);
  const hasAuthedRef = useRef(Boolean(options.hasInitialBootstrap));
  const historyBackfillDoneRef = useRef(false);
  const sseRef = useRef<SseClient | null>(null);
  const onLiveToastRef = useRef(options.onLiveToast);
  onLiveToastRef.current = options.onLiveToast;

  const handleUnauthorized = useCallback(() => {
    const nextMode: AuthMode = hasAuthedRef.current ? "reauth" : "login";
    resetBootstrapCache(queryClient, nextMode === "login");
    recordClientLog("warn", `Auth transition: ${nextMode}`, {
      "auth.mode": nextMode,
      "auth.reason": "unauthorized",
    });
    setAuthMode(nextMode);
  }, [queryClient]);

  useEffect(() => {
    setUnauthorizedListener(handleUnauthorized);
    return () => setUnauthorizedListener(null);
  }, [handleUnauthorized]);

  const enabled = authMode === "authenticated" || authMode === "reauth";

  const bootstrapQuery = useQuery<BootstrapSnapshot, ApiRequestError>({
    queryKey: ["bootstrap"],
    queryFn: async ({ signal }) => {
      const startEpoch = getBootstrapMutationEpoch(queryClient);
      const snap = await routerApi.getBootstrap(signal);
      return applyBootstrapIfFresh(queryClient, snap, startEpoch, signal.aborted);
    },
    enabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: (count, err) => (err.status === 401 ? false : count < 1),
  });

  const obsEnabled = enabled && Boolean(bootstrapQuery.data);
  const statusQuery = useQuery<RouterStatus, ApiRequestError>({
    queryKey: ["status"],
    queryFn: routerApi.getStatus,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const historyQuery = useQuery<TelemetryHistory, ApiRequestError>({
    queryKey: ["telemetry-history"],
    queryFn: () => routerApi.getTelemetryHistory(),
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const clientsQuery = useQuery<ClientsResponse, ApiRequestError>({
    queryKey: ["clients"],
    queryFn: routerApi.getClients,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const chargingQuery = useQuery<PowerChargingStatus, ApiRequestError>({
    queryKey: ["power-charging"],
    queryFn: routerApi.getPowerCharging,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const thermalsQuery = useQuery<PowerThermalsStatus, ApiRequestError>({
    queryKey: ["power-thermals"],
    queryFn: routerApi.getPowerThermals,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const otaQuery = useQuery<OtaStatus, ApiRequestError>({
    queryKey: ["ota-status"],
    queryFn: routerApi.getOtaStatus,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const lcdQuery = useQuery<LcdSettings, ApiRequestError>({
    queryKey: ["lcd-settings"],
    queryFn: routerApi.getLcdSettings,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const observabilityQuery = useQuery<ObservabilityStatus, ApiRequestError>({
    queryKey: ["observability-settings"],
    queryFn: routerApi.getObservabilitySettings,
    enabled: obsEnabled,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });

  useEffect(() => {
    if (bootstrapQuery.data) {
      hasAuthedRef.current = true;
    }
  }, [bootstrapQuery.data]);

  useEffect(() => {
    if (
      !options.hasInitialBootstrap ||
      authMode !== "authenticated" ||
      historyBackfillDoneRef.current ||
      typeof window === "undefined"
    ) {
      return;
    }
    const cached = queryClient.getQueryData<TelemetryHistory>(["telemetry-history"]);
    if (!cached || cached.samples.length > MAX_PERSISTED_HISTORY_SAMPLES) {
      historyBackfillDoneRef.current = true;
      return;
    }

    let cancelled = false;
    const runBackfill = () => {
      if (cancelled || historyBackfillDoneRef.current) return;
      historyBackfillDoneRef.current = true;
      void routerApi
        .getTelemetryHistory()
        .then((fetched) => {
          if (cancelled) return;
          queryClient.setQueryData<TelemetryHistory>(["telemetry-history"], (prev) =>
            mergeTelemetryHistory(prev, fetched),
          );
        })
        .catch(() => {
          // Non-fatal background backfill; keep inline samples intact.
        });
    };

    if (typeof window.requestIdleCallback === "function") {
      const idleId = window.requestIdleCallback(runBackfill, { timeout: 1500 });
      return () => {
        cancelled = true;
        window.cancelIdleCallback(idleId);
      };
    }
    const timerId = window.setTimeout(runBackfill, 1500);
    return () => {
      cancelled = true;
      window.clearTimeout(timerId);
    };
  }, [authMode, options.hasInitialBootstrap, queryClient]);

  const onSseEvent = useCallback(
    (event: SseEvent) => {
      if (event.type === "EsimProgress") setEsimDownloadActive(event.data.active);
      applySseEventToCache(queryClient, event);
      if (event.type === "RouterAlert") {
        const { title, message } = event.data.alert;
        onLiveToastRef.current?.(message ? `${title}: ${message}` : title);
      } else if (event.type === "SmsReceived") {
        const otp = event.data.otp_code ?? event.data.message.otp_code;
        const from = event.data.message.address;
        onLiveToastRef.current?.(otp ? `OTP ${otp} from ${from}` : `New SMS from ${from}`);
      }
    },
    [queryClient],
  );

  const onResumeRefresh = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: ["bootstrap"] });
  }, [queryClient]);

  const sseOptions = useMemo<SseClientOptions>(
    () => ({
      enabled: authMode === "authenticated" && Boolean(bootstrapQuery.data),
      esimDownloadActive,
      onEvent: onSseEvent,
      onStatusChange: (nextStatus) => {
        setSseStatus(nextStatus);
        const severity = nextStatus === "live" ? "info" : nextStatus === "connecting" ? "debug" : "warn";
        recordClientLog(severity, `SSE status transition: ${nextStatus}`, { "sse.status": nextStatus });
      },
      onResumeRefresh,
      onUnauthorized: handleUnauthorized,
    }),
    [authMode, bootstrapQuery.data, esimDownloadActive, handleUnauthorized, onResumeRefresh, onSseEvent],
  );
  const sseOptionsRef = useRef(sseOptions);
  sseOptionsRef.current = sseOptions;

  useEffect(() => {
    const client = new SseClient(sseOptionsRef.current);
    sseRef.current = client;
    client.start();
    return () => {
      client.dispose();
      sseRef.current = null;
    };
  }, []);

  useEffect(() => {
    sseRef.current?.updateOptions(sseOptions);
  }, [sseOptions]);

  const freshness = useMemo(
    () => deriveFreshnessState({ sseStatus, ota: otaQuery.data, rebooting }),
    [otaQuery.data, rebooting, sseStatus],
  );

  const handleAuthSuccess = useCallback(() => {
    hasAuthedRef.current = true;
    recordClientLog("info", "Auth transition: authenticated", { "auth.mode": "authenticated" });
    setAuthMode("authenticated");
    void queryClient.invalidateQueries();
  }, [queryClient]);

  const handleSignOutCleanup = useCallback(() => {
    hasAuthedRef.current = false;
    resetBootstrapCache(queryClient, true);
    recordClientLog("info", "Auth transition: signed_out", { "auth.mode": "login" });
    setAuthMode("login");
  }, [queryClient]);

  return {
    authMode,
    setAuthMode,
    handleAuthSuccess,
    handleSignOutCleanup,
    freshness,
    setRebooting,
    status: statusQuery.data,
    history: historyQuery.data,
    clients: clientsQuery.data,
    charging: chargingQuery.data,
    thermals: thermalsQuery.data,
    ota: otaQuery.data,
    lcd: lcdQuery.data,
    observability: observabilityQuery.data,
    refreshAll: () => {
      sseRef.current?.reconnect();
      return queryClient.invalidateQueries({ queryKey: ["bootstrap"] });
    },
  };
}
