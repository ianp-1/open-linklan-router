import type { components } from "@/api/schema";
import type * as T from "@/api/types";
import { recordClientLog, tracedFetch } from "@/lib/telemetry";

type S = components["schemas"];
type HttpMethod = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
type Mut = Exclude<HttpMethod, "GET">;

const SLOW_ANY = [
  "/api/esim/",
  "/api/diagnostics/ping",
  "/api/diagnostics/traceroute",
  "/api/diagnostics/dns",
  "/api/modem/plmn-scan",
  "/api/modem/rf-auto/sweep",
  "/api/modem/rf-auto/preset",
  "/api/modem/plmn-select",
  "/api/modem/reset-defaults",
  "/api/net/",
  "/api/ota/",
  "/api/services/tailscale",
  "/api/services/doh",
  "/api/services/adblock",
  "/api/services/alerts/test",
  "/api/wifi/acs",
  "/api/settings/observability/test",
  "/api/controls/simulate",
  "/api/wan/",
] as const;

const SLOW_MUT = [
  "/api/plugins",
  "/api/vpn/wireguard",
  "/api/vpn/kill-switch",
  "/api/vpn/client-policy",
] as const;

export function resolveRequestTimeoutMs({ method, url }: { method: string; url: string }): number {
  if (method === "POST" && (url.includes("/api/ota/apply") || url.includes("/api/diagnostics/speedtest"))) {
    return 60_000;
  }
  if (
    SLOW_ANY.some((p) => url.includes(p)) ||
    (method !== "GET" && SLOW_MUT.some((p) => url.includes(p))) ||
    (method === "PUT" && url.includes("/api/system/debloat"))
  ) {
    return 30_000;
  }
  return 10_000;
}

export class ApiRequestError extends Error {
  readonly status: number;
  readonly apiError?: T.ApiError;

  constructor(status: number, message: string, apiError?: T.ApiError) {
    super(message);
    this.name = "ApiRequestError";
    this.status = status;
    this.apiError = apiError;
  }
}

let unauthorizedListener: (() => void) | null = null;
export const setUnauthorizedListener = (listener: (() => void) | null): void => {
  unauthorizedListener = listener;
};

const makeIdempotencyKey = (): string =>
  typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
    ? crypto.randomUUID()
    : `req-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;

interface RequestOptions {
  body?: unknown;
  query?: Record<string, string | undefined>;
  skipAuthRedirect?: boolean;
  signal?: AbortSignal;
}

const skipTelemetry = (p: string) => p.includes("/api/telemetry/ingest") || p.includes("/api/events");
const isAbort = (e: unknown) =>
  typeof e === "object" && e !== null && (e as { name?: unknown }).name === "AbortError";
const enc = encodeURIComponent;

export function createRouterApi(baseUrl = "") {
  const req = async <R>(method: HttpMethod, path: string, opts: RequestOptions = {}): Promise<R> => {
    const qs = opts.query
      ? new URLSearchParams(
          Object.entries(opts.query).filter((e): e is [string, string] => e[1] !== undefined),
        ).toString()
      : "";
    const url = `${baseUrl}${path}${qs ? `?${qs}` : ""}`;
    const controller = new AbortController();
    const timeoutMs = resolveRequestTimeoutMs({ method, url });
    const timeout = setTimeout(() => controller.abort(), timeoutMs);
    const onExternalAbort = () => controller.abort();
    if (opts.signal) {
      if (opts.signal.aborted) controller.abort();
      else opts.signal.addEventListener("abort", onExternalAbort, { once: true });
    }
    const headers = new Headers();

    if (method !== "GET") {
      const key = makeIdempotencyKey();
      headers.set("X-Idempotency-Key", key);
      headers.set("Idempotency-Key", key);
    }
    if (opts.body !== undefined) headers.set("Content-Type", "application/json");

    try {
      const requestObj = new Request(url, {
        method,
        body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
      });
      const response = await tracedFetch(requestObj, headers, controller.signal);
      if (response.status === 401 && !opts.skipAuthRedirect) unauthorizedListener?.();
      const text = await response.text();
      if (response.status === 204 && !text) return undefined as R;
      let payload: unknown;
      let parseError: string | undefined;
      try {
        payload = text ? JSON.parse(text) : undefined;
      } catch (err) {
        parseError = err instanceof Error ? err.message : String(err);
      }
      if (!response.ok || payload === undefined) {
        const apiErr = typeof payload === "object" && payload !== null ? (payload as T.ApiError) : undefined;
        const message = apiErr?.message ?? `Request failed (${response.status})`;
        if (!skipTelemetry(path)) {
          const attrs: Record<string, string> = {
            "log.source": "api.client",
            "http.request.method": method,
            "url.path": path,
            "http.response.status_code": String(response.status),
            ...(apiErr?.code ? { "api.code": apiErr.code } : {}),
            ...(apiErr?.request_id ? { "api.request_id": apiErr.request_id } : {}),
            ...(parseError ? { "parse.error": parseError } : {}),
          };
          const sev =
            !response.ok && response.status >= 500 ? "error" : response.status === 401 ? "debug" : "warn";
          const logBody =
            response.ok && parseError
              ? `API JSON parse error: ${method} ${path} (${response.status}): ${parseError}`
              : `API request failed: ${method} ${path} (${response.status}) ${message}`;
          recordClientLog(sev, logBody, attrs);
        }
        throw new ApiRequestError(response.status, message, apiErr);
      }
      return payload as R;
    } catch (err) {
      if (!skipTelemetry(path) && isAbort(err) && !opts.signal?.aborted) {
        recordClientLog("error", `API request timed out: ${method} ${path} after ${timeoutMs}ms`, {
          "log.source": "api.client",
          "http.request.method": method,
          "url.path": path,
          "http.timeout_ms": String(timeoutMs),
        });
      }
      throw err;
    } finally {
      clearTimeout(timeout);
      opts.signal?.removeEventListener("abort", onExternalAbort);
    }
  };

  const g =
    <R>(p: string) =>
    () =>
      req<R>("GET", p);
  const m = <R>(method: Mut, p: string, body?: unknown, opts?: Omit<RequestOptions, "body">) =>
    req<R>(method, p, { ...opts, body });
  const bm =
    <B, R>(method: Mut, p: string) =>
    (body: B) =>
      m<R>(method, p, body);
  const om =
    <B, R>(method: Mut, p: string) =>
    (body: B = {} as B) =>
      m<R>(method, p, body);
  const nm =
    <R>(method: Mut, p: string) =>
    () =>
      m<R>(method, p);
  const im =
    <R>(method: Mut, pre: string, suf = "") =>
    (id: string) =>
      m<R>(method, `${pre}/${enc(id)}${suf}`);

  return {
    getBootstrap: (signal?: AbortSignal) => req<T.BootstrapSnapshot>("GET", "/api/bootstrap", { signal }),
    getStatus: g<T.RouterStatus>("/api/status"),
    getTelemetryHistory: (w?: T.TelemetryHistoryWindow) =>
      req<T.TelemetryHistory>("GET", "/api/telemetry/history", {
        query: w && w !== "live" ? { window: w } : undefined,
      }),
    runSpeedtest: om<T.SpeedtestRequest, T.SpeedtestResponse>("POST", "/api/diagnostics/speedtest"),
    getClients: g<T.ClientsResponse>("/api/clients"),
    getPowerCharging: g<T.PowerChargingStatus>("/api/power/charging"),
    getPowerHardware: g<T.PowerHardwareResponse>("/api/power/hardware"),
    getThermalGovernor: g<T.ThermalGovernorResponse>("/api/power/thermal-governor"),
    getPowerThermals: g<T.PowerThermalsStatus>("/api/power/thermals"),
    getHealth: g<T.HealthStatus>("/api/health"),
    getOtaStatus: g<T.OtaStatus>("/api/ota/status"),
    getLcdSettings: g<T.LcdSettings>("/api/lcd/settings"),
    getControls: g<T.ControlsState>("/api/controls"),
    updateControls: bm<T.ControlsUpdateRequest, T.ControlsState>("PUT", "/api/controls"),
    simulateControl: bm<T.ControlSimulateRequest, T.ControlSimulateResponse>(
      "POST",
      "/api/controls/simulate",
    ),
    getDebloat: g<T.DebloatStatus>("/api/system/debloat"),
    getScheduler: g<T.SchedulerConfig>("/api/services/scheduler"),
    getDiagnosticsBundle: g<T.DiagnosticsBundle>("/api/diagnostics/bundle"),
    getNetDiagnostics: g<T.NetDiagnosticsResponse>("/api/diagnostics/net"),
    runPingDiagnostic: bm<S["PingRequest"], S["PingResponse"]>("POST", "/api/diagnostics/ping"),
    runTracerouteDiagnostic: bm<S["TracerouteRequest"], S["TracerouteResponse"]>(
      "POST",
      "/api/diagnostics/traceroute",
    ),
    runDnsDiagnostic: bm<S["DnsLookupRequest"], S["DnsLookupResponse"]>("POST", "/api/diagnostics/dns"),
    listAuthTokens: g<T.AuthTokenListResponse>("/api/auth/tokens"),
    deleteAuthToken: im<S["AuthTokenRevokedResponse"]>("DELETE", "/api/auth/tokens"),
    changeAuthPassword: bm<S["ChangePasswordRequest"], S["ChangePasswordResponse"]>(
      "PUT",
      "/api/auth/password",
    ),
    updateDeviceSettings: bm<S["UpdateDeviceRequest"], S["UpdateDeviceResponse"]>(
      "PUT",
      "/api/system/device",
    ),
    getNetConfig: g<S["NetConfig"]>("/api/net/config"),
    updateNetConfig: bm<S["NetConfig"], S["NetConfig"]>("PUT", "/api/net/config"),
    getUserFirewall: g<S["UserFirewallConfig"]>("/api/net/firewall"),
    updateUserFirewall: bm<S["UserFirewallConfig"], S["UserFirewallConfig"]>("PUT", "/api/net/firewall"),
    getEuicc: g<T.EuiccInfo>("/api/esim/euicc"),
    getEsimNotifications: g<T.EsimNotificationsResponse>("/api/esim/notifications"),
    getEsimAutoPolicy: g<T.AutoSimPolicyResponse>("/api/esim/auto-policy"),
    updateEsimAutoPolicy: bm<T.AutoSimPolicyConfig, T.AutoSimPolicyResponse>("PUT", "/api/esim/auto-policy"),
    getEsimMetadata: g<T.EsimMetadataListResponse>("/api/esim/metadata"),
    upsertEsimMetadata: (k: string, b: T.EsimProfileMetadataUpdateRequest) =>
      m<T.EsimProfileMetadata>("PUT", `/api/esim/metadata/${enc(k)}`, b),
    deleteEsimMetadata: im<T.EsimMetadataListResponse>("DELETE", "/api/esim/metadata"),
    getSimSlot: g<T.SimSlotStatus>("/api/modem/sim-slot"),
    getModemBands: g<T.ModemBandsState>("/api/modem/bands"),
    getRfDiagnostics: g<T.RfDiagnosticsResponse>("/api/modem/rf-diagnostics"),
    getRfAuto: g<T.RfAutoResponse>("/api/modem/rf-auto"),
    getApns: g<T.ApnListResponse>("/api/modem/apns"),
    getSmsThreads: g<T.SmsThreadsResponse>("/api/sms"),
    getSmsForwarding: g<T.SmsForwardingConfig>("/api/services/sms-forwarding"),
    getSmsForwardingQueue: g<T.SmsForwardQueueStatus>("/api/services/sms-forwarding/queue"),
    getRouterAlerts: g<T.RouterAlertsResponse>("/api/services/alerts"),
    updateRouterAlerts: bm<T.RouterAlertConfig, T.RouterAlertsResponse>("PUT", "/api/services/alerts"),
    testRouterAlert: om<T.RouterAlertTestRequest, T.RouterAlertTestResponse>(
      "POST",
      "/api/services/alerts/test",
    ),
    getPushVapidKey: g<T.WebPushVapidKeyResponse>("/api/services/push/vapid-key"),
    getPushSubscriptions: g<T.WebPushSubscriptionsResponse>("/api/services/push/subscriptions"),
    subscribeWebPush: bm<T.WebPushSubscribeRequest, T.WebPushSubscriptionSummary>(
      "POST",
      "/api/services/push/subscriptions",
    ),
    deletePushSubscription: im<T.WebPushDeleteResponse>("DELETE", "/api/services/push/subscriptions"),
    getConfigProfiles: g<T.ConfigProfilesResponse>("/api/config/profiles"),
    createConfigProfile: bm<T.CreateConfigProfileRequest, T.ConfigProfile>("POST", "/api/config/profiles"),
    restoreConfigProfile: im<T.RestoreConfigProfileResponse>("POST", "/api/config/profiles", "/restore"),
    deleteConfigProfile: im<T.ConfigProfilesResponse>("DELETE", "/api/config/profiles"),
    exportConfigBackup: g<T.ConfigBackupDocument>("/api/config/backup"),
    restoreConfigBackup: bm<T.RestoreConfigBackupRequest, T.RestoreConfigProfileResponse>(
      "POST",
      "/api/config/restore",
    ),
    getSoftAp: g<T.SoftApConfig>("/api/wifi/softap"),
    getTailscale: g<T.TailscaleStatus>("/api/services/tailscale"),
    getDoh: g<T.DohStatus>("/api/services/doh"),
    getAdblock: g<T.AdblockStatus>("/api/services/adblock"),
    getDataplane: g<T.DataplaneStatus>("/api/net/dataplane"),
    getPlugins: g<T.PluginsListResponse>("/api/plugins"),
    getPlugin: (id: string) => req<T.PluginDetail>("GET", `/api/plugins/${enc(id)}`),
    getPluginLogs: (id: string) => req<T.PluginLogsResponse>("GET", `/api/plugins/${enc(id)}/logs`),
    getPluginConfig: (id: string) => req<T.PluginConfigView>("GET", `/api/plugins/${enc(id)}/config`),
    getVpn: g<T.VpnListResponse>("/api/vpn"),
    getWireGuard: g<T.WireGuardConfigStatus>("/api/vpn/wireguard"),
    listWireGuardProfiles: g<T.WireGuardProfilesResponse>("/api/vpn/wireguard/profiles"),
    getTraffic: g<T.TrafficSummary>("/api/traffic"),
    updateTrafficQuota: bm<S["TrafficQuotaUpdateRequest"], T.TrafficSummary>("PUT", "/api/traffic/quota"),
    resetTrafficCounters: bm<S["TrafficResetRequest"], T.TrafficSummary>("POST", "/api/traffic/reset"),
    getObservabilitySettings: g<T.ObservabilityStatus>("/api/settings/observability"),
    testObservabilitySettings: nm<S["ObservabilityTestResponse"]>("POST", "/api/settings/observability/test"),
    updatePowerCharging: bm<T.PowerChargingUpdateRequest, T.PowerChargingStatus>(
      "PUT",
      "/api/power/charging",
    ),
    setPowerTopUp: bm<T.PowerTopUpRequest, T.PowerChargingStatus>("POST", "/api/power/top-up"),
    updateThermalGovernor: bm<T.ThermalGovernorUpdateRequest, T.ThermalGovernorResponse>(
      "PUT",
      "/api/power/thermal-governor",
    ),
    updateLcdSettings: bm<T.LcdSettingsUpdateRequest, T.LcdSettings>("PUT", "/api/lcd/settings"),
    updateDebloat: bm<T.DebloatUpdateRequest, T.DebloatStatus>("PUT", "/api/system/debloat"),
    checkOta: om<T.OtaCheckRequest, T.OtaCheckResponse>("POST", "/api/ota/check"),
    applyOta: om<T.OtaApplyRequest, T.OtaStatus>("POST", "/api/ota/apply"),
    rollbackOta: nm<T.OtaStatus>("POST", "/api/ota/rollback"),
    updateScheduler: bm<T.SchedulerUpdateRequest, T.SchedulerConfig>("PUT", "/api/services/scheduler"),
    createAuthToken: bm<T.CreateAuthTokenRequest, T.AuthTokenCreatedResponse>("POST", "/api/auth/tokens"),
    updateObservabilitySettings: bm<T.ObservabilityUpdateRequest, T.ObservabilityStatus>(
      "PUT",
      "/api/settings/observability",
    ),
    setSimSlot: (slot: 0 | 1) => m<T.SimSlotStatus>("PUT", "/api/modem/sim-slot", { slot }),
    downloadEsim: bm<T.EsimDownloadRequest, T.EsimDownloadAcceptedResponse>("POST", "/api/esim/download"),
    cancelEsimDownload: nm<S["EsimDownloadCancelResponse"]>("POST", "/api/esim/download/cancel"),
    enableEsimProfile: im<T.EsimActionResponse>("POST", "/api/esim/profiles", "/enable"),
    disableEsimProfile: im<T.EsimActionResponse>("POST", "/api/esim/profiles", "/disable"),
    deleteEsimProfile: im<T.EsimActionResponse>("DELETE", "/api/esim/profiles"),
    setEsimNickname: (iccid: string, nickname: string) =>
      m<T.EsimProfile>("PATCH", `/api/esim/profiles/${enc(iccid)}`, { nickname }),
    flushEsimNotifications: nm<T.EsimNotificationFlushResponse>("POST", "/api/esim/notifications/flush"),
    es10bCancel: bm<T.Es10bCancelRequest, T.Es10bCancelResponse>("POST", "/api/esim/es10b/cancel"),
    setNrMode: (nr_mode: T.NrMode) => m<T.NrModeResponse>("PUT", "/api/modem/nr-mode", { nr_mode }),
    setMobileData: bm<T.MobileDataRequest, T.MobileDataRequest>("PUT", "/api/modem/data"),
    setAirplaneMode: (enabled: boolean) =>
      m<{ enabled: boolean; cfun_value: number }>("PUT", "/api/modem/airplane", { enabled }),
    setModemBands: bm<T.SetModemBandsRequest, T.ModemBandsState>("PUT", "/api/modem/bands"),
    resetModemBands: nm<T.ModemBandsState>("POST", "/api/modem/bands/reset"),
    resetModemDefaults: nm<S["ModemResetDefaultsResponse"]>("POST", "/api/modem/reset-defaults"),
    setCellLock: bm<T.CellLockRequest, T.CellLockState>("PUT", "/api/modem/cell-lock"),
    clearCellLock: nm<T.CellLockState>("DELETE", "/api/modem/cell-lock"),
    updateRfAuto: bm<T.RfAutoConfig, T.RfAutoResponse>("PUT", "/api/modem/rf-auto"),
    applyRfPreset: bm<T.RfPresetRequest, T.RfAutoResponse>("POST", "/api/modem/rf-auto/preset"),
    triggerRfSweep: nm<T.RfSweepResponse>("POST", "/api/modem/rf-auto/sweep"),
    clearRfMap: nm<T.RfAutoResponse>("DELETE", "/api/modem/rf-auto/map"),
    setSignalFinder: bm<T.SignalFinderRequest, T.SignalFinderResponse>("POST", "/api/modem/signal-finder"),
    plmnScan: nm<T.PlmnScanResponse>("POST", "/api/modem/plmn-scan"),
    selectPlmn: bm<S["PlmnSelectRequest"], S["PlmnSelectResponse"]>("POST", "/api/modem/plmn-select"),
    sendUssd: (code: string) => m<T.UssdResponse>("POST", "/api/modem/ussd", { code }),
    saveApn: bm<T.UpdateApnRequest, T.ApnListResponse>("PUT", "/api/modem/apns"),
    deleteApn: (id: number) => m<T.ApnListResponse>("DELETE", `/api/modem/apns/${enc(String(id))}`),
    sendAtCommand: (command: string) => m<T.AtCommandResponse>("POST", "/api/modem/at", { command }),
    resetModem: nm<T.ActionAcceptedResponse>("POST", "/api/modem/reset"),
    sendSms: bm<T.SendSmsRequest, T.SmsMessage>("POST", "/api/sms"),
    markSmsRead: bm<T.MarkSmsReadRequest, T.SmsThreadsResponse>("POST", "/api/sms/read"),
    deleteSms: (q: { id?: string; message_id?: string; thread_id?: string }) =>
      m<T.DeleteSmsResponse>("DELETE", "/api/sms", undefined, {
        query: { thread_id: q.thread_id, message_id: q.message_id ?? q.id },
      }),
    updateSmsForwarding: bm<T.SmsForwardingUpdateRequest, T.SmsForwardingConfig>(
      "PUT",
      "/api/services/sms-forwarding",
    ),
    testSmsForwarding: (sink?: T.SmsForwardingSinkName) =>
      m<T.SmsForwardTestResponse>("POST", "/api/services/sms-forwarding/test", sink ? { sink } : {}),
    updateClient: (id: string, body: T.UpdateClientRequest) =>
      m<T.ConnectedClient>("PATCH", `/api/clients/${enc(id)}`, body),
    setClientBlocked: (id: string, blocked: boolean) =>
      m<T.ConnectedClient>("POST", `/api/clients/${enc(id)}/block`, { blocked }),
    updateSoftAp: bm<T.SoftApUpdateRequest, T.SoftApConfig>("PUT", "/api/wifi/softap"),
    triggerWifiAcs: om<T.WifiAcsRequest, T.WifiAcsResponse>("POST", "/api/wifi/acs"),
    updateTailscale: bm<T.TailscaleUpdateRequest, T.TailscaleStatus>("PUT", "/api/services/tailscale"),
    tailscaleUp: nm<T.TailscaleStatus>("POST", "/api/services/tailscale/up"),
    tailscaleDown: nm<T.TailscaleStatus>("POST", "/api/services/tailscale/down"),
    tailscaleLogin: (body?: T.TailscaleLoginRequest) =>
      m<T.TailscaleLoginResponse>("POST", "/api/services/tailscale/login", body),
    updateDoh: bm<T.DohUpdateRequest, T.DohStatus>("PUT", "/api/services/doh"),
    updateAdblock: bm<T.AdblockUpdateRequest, T.AdblockStatus>("PUT", "/api/services/adblock"),
    updateDataplane: bm<T.DataplaneUpdateRequest, T.DataplaneStatus>("PUT", "/api/net/dataplane"),
    installPlugin: bm<T.PluginInstallRequest, T.PluginDetail>("POST", "/api/plugins"),
    uninstallPlugin: im<void>("DELETE", "/api/plugins"),
    startPlugin: im<T.PluginDetail>("POST", "/api/plugins", "/start"),
    stopPlugin: im<T.PluginDetail>("POST", "/api/plugins", "/stop"),
    restartPlugin: im<T.PluginDetail>("POST", "/api/plugins", "/restart"),
    updatePluginConfig: (id: string, body: T.PluginConfigUpdateRequest) =>
      m<T.PluginConfigView>("PUT", `/api/plugins/${enc(id)}/config`, body),
    updateWireGuard: bm<T.WireGuardUpdateRequest, T.WireGuardConfigStatus>("PUT", "/api/vpn/wireguard"),
    wireGuardUp: nm<T.WireGuardConfigStatus>("POST", "/api/vpn/wireguard/up"),
    wireGuardDown: nm<T.WireGuardConfigStatus>("POST", "/api/vpn/wireguard/down"),
    upsertWireGuardProfile: bm<T.WireGuardProfileUpsertRequest, T.WireGuardProfilesResponse>(
      "POST",
      "/api/vpn/wireguard/profiles",
    ),
    deleteWireGuardProfile: im<T.WireGuardProfilesResponse>("DELETE", "/api/vpn/wireguard/profiles"),
    importWireGuardConf: bm<T.WireGuardImportConfRequest, T.WireGuardProfilesResponse>(
      "POST",
      "/api/vpn/wireguard/import-conf",
    ),
    setVpnKillSwitch: bm<T.VpnKillSwitchRequest, T.VpnListResponse>("PUT", "/api/vpn/kill-switch"),
    setClientVpnPolicy: bm<T.ClientVpnPolicyRequest, T.ClientVpnPolicyEntry>("PUT", "/api/vpn/client-policy"),
    setClientVpnRoute: bm<T.ClientRouteRequest, T.ClientRouteEntry>("PUT", "/api/vpn/client-routes"),
    deleteClientVpnRoute: (r: T.ClientRouteDeleteRequest) =>
      m<void>("DELETE", "/api/vpn/client-routes", undefined, { query: { ip: r.ip } }),
    getWan: g<T.WanStatus>("/api/wan"),
    updateWanPolicy: bm<T.WanPolicyUpdateRequest, T.WanStatus>("PUT", "/api/wan/policy"),
    getWanWifiScan: g<T.WifiWanScanResponse>("/api/wan/wifi/scan"),
    scanWanWifi: nm<T.WifiWanScanResponse>("POST", "/api/wan/wifi/scan"),
    getWanWifiProfiles: g<T.WifiWanProfilesResponse>("/api/wan/wifi/profiles"),
    connectWanWifi: bm<T.WifiWanConnectRequest, T.WanStatus>("POST", "/api/wan/wifi/connect"),
    disconnectWanWifi: nm<T.WanStatus>("POST", "/api/wan/wifi/disconnect"),
    deleteWanWifiProfile: im<T.WifiWanProfilesResponse>("DELETE", "/api/wan/wifi/profiles"),
    updateEthernetRole: bm<T.EthernetRoleUpdateRequest, T.WanStatus>("PUT", "/api/wan/ethernet/role"),
    updateEthernetIp: bm<T.EthernetIpConfig, T.WanStatus>("PUT", "/api/wan/ethernet/ip"),
    updateWanMac: bm<T.WanMacUpdateRequest, T.WanStatus>("PUT", "/api/wan/mac"),
    cloneWanWifiClientMac: bm<T.WifiCloneClientMacRequest, T.WanStatus>(
      "POST",
      "/api/wan/wifi/clone-client-mac",
    ),
    setCaptivePortalAssist: bm<T.CaptivePortalAssistRequest, T.WanStatus>(
      "POST",
      "/api/wan/captive-portal/assist",
    ),
    login: (password: string, remember_me = false) =>
      m<T.AuthSessionResponse>(
        "POST",
        "/api/auth/login",
        { password, remember_me },
        { skipAuthRedirect: true },
      ),
    setupPassword: (password: string, remember_me = false) =>
      m<T.AuthSetupResponse>(
        "POST",
        "/api/auth/setup",
        { password, remember_me },
        { skipAuthRedirect: true },
      ),
    logout: () => m<T.AuthSessionResponse>("POST", "/api/auth/logout", undefined, { skipAuthRedirect: true }),
    rebootSystem: nm<T.ActionAcceptedResponse>("POST", "/api/system/reboot"),
  };
}

export const routerApi = createRouterApi();
