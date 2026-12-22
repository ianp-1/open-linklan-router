import type { QueryClient } from "@tanstack/react-query";
import type {
  BootstrapSnapshot,
  ClientsResponse,
  ControlsState,
  LcdSettings,
  OtaStatus,
  PowerChargingStatus,
  PowerThermalsStatus,
  RfDiagnosticsResponse,
  RouterAlertsResponse,
  RouterStatus,
  SmsThreadsResponse,
  SseControlsEventData,
  SseEsimProgressData,
  SseEvent,
  TelemetryHistory,
  TelemetrySample,
  WanStatus,
} from "@/api/types";
import { pushRouterAlert, pushSmsNotification, resetNotificationStore } from "@/lib/notifications";
import { applyBootstrapToCache, clearPersistedCache, persistBootstrapCache } from "@/lib/queryCache";
import { inferDeskChargePreset } from "@/lib/sse";

const MAX_HISTORY_SAMPLES = 120;
const MAX_RECENT_ALERTS = 32;

function appendBounded<T>(items: readonly T[], next: T, cap: number): T[] {
  const len = items.length;
  if (len < cap) {
    const out = new Array<T>(len + 1);
    for (let i = 0; i < len; i += 1) out[i] = items[i];
    out[len] = next;
    return out;
  }
  const offset = len - cap + 1;
  const out = new Array<T>(cap);
  for (let i = 0; i < cap - 1; i += 1) out[i] = items[offset + i];
  out[cap - 1] = next;
  return out;
}

function patchQuery<T>(queryClient: QueryClient, key: readonly unknown[], updater: (prev: T) => T): void {
  const prev = queryClient.getQueryData<T>(key);
  if (prev !== undefined) {
    queryClient.setQueryData<T>(key, updater(prev));
  }
}

export function mergeTelemetryHistory(
  prev: TelemetryHistory | undefined,
  incoming: TelemetryHistory,
): TelemetryHistory {
  if (!prev || prev.samples.length === 0) return incoming;
  const byTime = new Map<number | string, { ms: number; sample: TelemetrySample }>();
  for (let i = 0; i < incoming.samples.length; i += 1) {
    const sample = incoming.samples[i];
    const ms = Date.parse(sample.timestamp);
    byTime.set(Number.isFinite(ms) ? ms : sample.timestamp, { ms, sample });
  }
  for (let i = 0; i < prev.samples.length; i += 1) {
    const sample = prev.samples[i];
    const ms = Date.parse(sample.timestamp);
    const key = Number.isFinite(ms) ? ms : sample.timestamp;
    if (!byTime.has(key)) byTime.set(key, { ms, sample });
  }
  const entries = Array.from(byTime.values());
  entries.sort((a, b) =>
    Number.isFinite(a.ms) && Number.isFinite(b.ms)
      ? a.ms - b.ms
      : a.sample.timestamp.localeCompare(b.sample.timestamp),
  );
  const cap = incoming.capacity > 0 ? incoming.capacity : MAX_HISTORY_SAMPLES;
  const start = entries.length > cap ? entries.length - cap : 0;
  const samples = new Array<TelemetrySample>(entries.length - start);
  for (let i = 0; i < samples.length; i += 1) samples[i] = entries[start + i].sample;
  return { ...incoming, samples };
}

const bootstrapMutationEpochs = new WeakMap<QueryClient, number>();

export function getBootstrapMutationEpoch(queryClient: QueryClient): number {
  return bootstrapMutationEpochs.get(queryClient) ?? 0;
}

export function notifyBootstrapMutation(queryClient: QueryClient): number {
  const next = getBootstrapMutationEpoch(queryClient) + 1;
  bootstrapMutationEpochs.set(queryClient, next);
  if (queryClient.getQueryData(["bootstrap"]) !== undefined) {
    void queryClient.cancelQueries({ queryKey: ["bootstrap"] });
  }
  return next;
}

export function syncBootstrapCache(queryClient: QueryClient, snap: BootstrapSnapshot): BootstrapSnapshot {
  const prevHistory = queryClient.getQueryData<TelemetryHistory>(["telemetry-history"]);
  const mergedHistory = mergeTelemetryHistory(prevHistory, snap.history);
  const mergedSnap: BootstrapSnapshot =
    mergedHistory === snap.history ? snap : { ...snap, history: mergedHistory };
  applyBootstrapToCache(queryClient, mergedSnap);
  persistBootstrapCache(mergedSnap);
  return mergedSnap;
}

export function applyBootstrapIfFresh(
  queryClient: QueryClient,
  snap: BootstrapSnapshot,
  startEpoch: number,
  aborted = false,
): BootstrapSnapshot {
  if (aborted || getBootstrapMutationEpoch(queryClient) !== startEpoch) {
    const existing = queryClient.getQueryData<BootstrapSnapshot>(["bootstrap"]);
    if (existing) return existing;
  }
  return syncBootstrapCache(queryClient, snap);
}

export function resetBootstrapCache(queryClient: QueryClient, clearQueries: boolean): void {
  clearPersistedCache();
  if (clearQueries) {
    queryClient.clear();
    resetNotificationStore();
  }
}

export function applySseEventToCache(queryClient: QueryClient, event: SseEvent): void {
  switch (event.type) {
    case "Telemetry": {
      const d = event.data;
      patchQuery<RouterStatus>(queryClient, ["status"], (prev) => ({
        ...prev,
        dl_mbps: d.dl_mbps,
        ul_mbps: d.ul_mbps,
        rsrp: d.rsrp,
        sinr: d.sinr,
        rsrq: d.rsrq,
        rssi: d.rssi,
        signal_quality: d.signal_quality,
        ca_summary: d.ca_summary,
        primary_band: d.primary_band,
        carrier_name: d.carrier_name,
        network_mode: d.network_mode,
        timestamp: d.timestamp,
        ...(d.rf_score !== undefined ? { rf_score: d.rf_score } : {}),
        ...(d.ca_bandwidth_mhz !== undefined ? { ca_bandwidth_mhz: d.ca_bandwidth_mhz } : {}),
      }));
      patchQuery<RfDiagnosticsResponse>(queryClient, ["rf-diagnostics"], (prev) => ({
        ...prev,
        timestamp: d.timestamp,
        network_mode: d.network_mode,
        primary_band: d.primary_band,
        ca_summary: d.ca_summary,
        ...(d.rf_score != null ? { rf_score: d.rf_score } : {}),
        ...(d.ca_bandwidth_mhz != null ? { ca_bandwidth_mhz: d.ca_bandwidth_mhz } : {}),
        lte_anchor:
          prev.lte_anchor && d.lte_rsrp != null ? { ...prev.lte_anchor, rsrp: d.lte_rsrp } : prev.lte_anchor,
        nr_leg: prev.nr_leg && d.nr_rsrp != null ? { ...prev.nr_leg, rsrp: d.nr_rsrp } : prev.nr_leg,
      }));
      if (d.event_marker) {
        void queryClient.invalidateQueries({ queryKey: ["rf-diagnostics"], refetchType: "active" });
        void queryClient.invalidateQueries({ queryKey: ["rf-auto"], refetchType: "active" });
      }
      patchQuery<TelemetryHistory>(queryClient, ["telemetry-history"], (prev) => ({
        ...prev,
        samples: appendBounded(
          prev.samples,
          {
            timestamp: d.timestamp,
            dl_mbps: d.dl_mbps,
            ul_mbps: d.ul_mbps,
            rsrp: d.rsrp,
            sinr: d.sinr,
            signal_quality: d.signal_quality,
            ca_summary: d.ca_summary,
            primary_band: d.primary_band,
            event_marker: d.event_marker,
          },
          MAX_HISTORY_SAMPLES,
        ),
      }));
      break;
    }
    case "Power": {
      const d = event.data;
      patchQuery<PowerChargingStatus>(queryClient, ["power-charging"], (prev) => ({
        ...prev,
        battery_pct: d.battery_pct,
        charging_state: d.charging_state,
        charging_watts: d.charging_watts,
        ...(d.router_watts !== undefined ? { router_watts: d.router_watts } : {}),
        enable_sc: d.enable_sc,
        sc_tuisoc: d.sc_tuisoc,
        desk_preset: inferDeskChargePreset(d.enable_sc, d.sc_tuisoc),
        charge_full_design_anomaly: d.charge_full_design_anomaly,
      }));
      patchQuery<PowerThermalsStatus>(queryClient, ["power-thermals"], (prev) => ({
        ...prev,
        highest_temp_c: d.highest_temp_c,
        zones: d.thermals,
      }));
      patchQuery<RouterStatus>(queryClient, ["status"], (prev) => ({
        ...prev,
        battery_pct: d.battery_pct,
        charging_state: d.charging_state,
        ...(d.router_watts !== undefined ? { router_watts: d.router_watts } : {}),
        enable_sc: d.enable_sc,
        sc_tuisoc: d.sc_tuisoc,
      }));
      break;
    }
    case "Clients": {
      const d = event.data;
      let blockedCount = 0;
      for (let i = 0; i < d.clients.length; i += 1) {
        if (d.clients[i].blocked) blockedCount += 1;
      }
      queryClient.setQueryData<ClientsResponse>(["clients"], {
        total_count: d.total_count,
        blocked_count: blockedCount,
        clients: d.clients,
      });
      patchQuery<RouterStatus>(queryClient, ["status"], (prev) => ({
        ...prev,
        clients_count: d.total_count,
      }));
      break;
    }
    case "OtaState": {
      const d = event.data;
      const prevOta = queryClient.getQueryData<OtaStatus>(["ota-status"]);
      if (prevOta) {
        queryClient.setQueryData<OtaStatus>(["ota-status"], {
          ...prevOta,
          active_slot: d.active_slot,
          trial_slot: d.trial_slot,
          channel: d.channel,
          trial_active: d.trial_active,
          trial_attempts: d.trial_attempts,
          trial_seconds_remaining: d.trial_seconds_remaining,
          trial_status: d.trial_status,
          pending_version: d.pending_version,
          last_rollback_reason: d.last_rollback_reason,
          progress: d.progress ?? null,
        });
      }
      if ((prevOta?.trial_active && !d.trial_active) || d.progress?.phase === "complete") {
        void queryClient.invalidateQueries({ queryKey: ["ota-check"] });
        void queryClient.invalidateQueries({ queryKey: ["ota-status"] });
      }
      break;
    }
    case "LcdSettings": {
      const { otp_overlay_enabled, stealth, brightness, screen_timeout_s } = event.data;
      queryClient.setQueryData<LcdSettings>(["lcd-settings"], {
        otp_overlay_enabled,
        stealth,
        brightness,
        screen_timeout_s,
      });
      break;
    }
    case "EsimProgress": {
      queryClient.setQueryData<SseEsimProgressData>(["esim-progress"], event.data);
      if (event.data.phase === "complete") {
        void queryClient.invalidateQueries({ queryKey: ["esim-euicc"] });
        void queryClient.invalidateQueries({ queryKey: ["esim-notifications"] });
      }
      break;
    }
    case "SmsReceived": {
      const d = event.data;
      const prevState = queryClient.getQueryState<SmsThreadsResponse>(["sms-threads"]);
      const needsInvalidate = !prevState?.data || prevState.fetchStatus === "fetching";
      queryClient.setQueryData<SmsThreadsResponse>(["sms-threads"], (prev) => {
        const msg = d.message;
        const makeThread = () => ({
          thread_id: msg.thread_id,
          address: msg.address,
          last_message_at: msg.timestamp,
          unread_count: msg.unread ? 1 : 0,
          latest_otp_code: d.otp_code ?? msg.otp_code,
          messages: [msg],
        });
        if (!prev) return { total_unread: d.unread_count, threads: [makeThread()] };
        const idx = prev.threads.findIndex((t) => t.thread_id === msg.thread_id);
        const threads = [...prev.threads];
        if (idx >= 0) {
          const target = threads[idx];
          if (target.messages.some((m) => m.id === msg.id)) return { ...prev, total_unread: d.unread_count };
          threads[idx] = {
            ...target,
            last_message_at: msg.timestamp,
            unread_count: target.unread_count + (msg.unread ? 1 : 0),
            latest_otp_code: d.otp_code ?? msg.otp_code ?? target.latest_otp_code,
            messages: [...target.messages, msg],
          };
        } else {
          threads.unshift(makeThread());
        }
        return { total_unread: d.unread_count, threads };
      });
      if (needsInvalidate) void queryClient.invalidateQueries({ queryKey: ["sms-threads"] });
      pushSmsNotification(d);
      break;
    }
    case "RouterAlert": {
      const alert = event.data.alert;
      patchQuery<RouterAlertsResponse>(queryClient, ["services-alerts"], (prev) => ({
        ...prev,
        recent_alerts: [alert, ...prev.recent_alerts.filter((item) => item.id !== alert.id)].slice(
          0,
          MAX_RECENT_ALERTS,
        ),
      }));
      pushRouterAlert(alert);
      break;
    }
    case "WanState": {
      const d = event.data;
      const prevWan = queryClient.getQueryData<WanStatus>(["wan"]);
      patchQuery<RouterStatus>(queryClient, ["status"], (prev) => ({
        ...prev,
        active_wan: d.active_wan,
        wan_failover_active: d.failover_active,
        captive_portal_active: d.captive_state !== "clear",
        ethernet_role: d.ethernet_role,
        wifi_wan_ssid: d.wifi_wan_ssid,
      }));
      if (prevWan) {
        queryClient.setQueryData<WanStatus>(["wan"], {
          ...prevWan,
          mode: d.mode,
          active_wan: d.active_wan,
          active_iface: d.active_iface,
          failover_active: d.failover_active,
          updated_at: d.timestamp,
          wifi: {
            ...prevWan.wifi,
            radio_enabled: d.wifi_radio_enabled,
            connected_ssid: d.wifi_wan_ssid,
            concurrency: d.wifi_concurrency,
          },
          ethernet: { ...prevWan.ethernet, role: d.ethernet_role, quiet_ap: d.quiet_ap },
          captive_portal: {
            ...prevWan.captive_portal,
            state: d.captive_state,
            assist_remaining_s: d.assist_remaining_s,
          },
        });
        if (
          prevWan.active_wan !== d.active_wan ||
          prevWan.ethernet.role !== d.ethernet_role ||
          prevWan.captive_portal.state !== d.captive_state ||
          prevWan.wifi.connected_ssid !== d.wifi_wan_ssid
        ) {
          void queryClient.invalidateQueries({ queryKey: ["wan"] });
        }
      }
      break;
    }
    case "ControlsEvent": {
      const d = event.data;
      queryClient.setQueryData<SseControlsEventData>(["controls-last-event"], d);
      patchQuery<ControlsState>(queryClient, ["controls"], (prev) => ({
        ...prev,
        preset: d.preset,
        intercept_power_button: d.intercept_power_button,
        runtime: {
          ...prev.runtime,
          last_trigger: d.trigger ?? prev.runtime.last_trigger,
          last_action: d.action ?? prev.runtime.last_action,
          last_feedback: d.feedback ?? prev.runtime.last_feedback,
          last_event_at: d.timestamp,
        },
      }));
      if (d.kind === "config_updated") void queryClient.invalidateQueries({ queryKey: ["controls"] });
      break;
    }
  }
}
