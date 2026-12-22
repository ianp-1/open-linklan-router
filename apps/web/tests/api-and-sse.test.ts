import { afterEach, describe, expect, test } from "bun:test";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import {
  ApiRequestError,
  createRouterApi,
  resolveRequestTimeoutMs,
  setUnauthorizedListener,
} from "@/api/client";
import type {
  BootstrapSnapshot,
  ClientsResponse,
  LcdSettings,
  ObservabilityStatus,
  OtaStatus,
  PowerChargingStatus,
  PowerThermalsStatus,
  RouterStatus,
  SmsThreadsResponse,
  SseEsimProgressData,
  TelemetryHistory,
  WanStatus,
} from "@/api/types";
import {
  applyBootstrapIfFresh,
  applySseEventToCache,
  getBootstrapMutationEpoch,
  mergeTelemetryHistory,
  notifyBootstrapMutation,
  syncBootstrapCache,
} from "@/hooks/sseCacheReducer";
import { deriveFreshnessState } from "@/hooks/useRouterTelemetry";
import {
  applyBootstrapToCache,
  BOOTSTRAP_CACHE_KEY,
  BOOTSTRAP_MAX_AGE_MS,
  clearPersistedCache,
  consumeInlineAuthMeta,
  consumeInlineBootstrap,
  hydrateBootstrapCache,
  MAX_PERSISTED_HISTORY_SAMPLES,
  persistBootstrapCache,
} from "@/lib/queryCache";
import {
  classifyRsrp,
  findTelemetryGaps,
  normalizeSignalQuality,
  normalizeStockLcdMode,
  parseSseText,
  safeEnumLabel,
} from "@/lib/sse";
import { SseClient } from "@/lib/sseClient";
import {
  installFakeClock,
  MockDocument,
  MockEventSource,
  readFixture,
  readFixtureText,
} from "./test-helpers";

const origFetch = globalThis.fetch;
const origEventSource = globalThis.EventSource;
const origDocument = globalThis.document;
let restoreClock: (() => void) | null = null;

const TELEMETRY_PAYLOAD = {
  type: "Telemetry" as const,
  data: {
    timestamp: "2026-12-17T09:42:00.000Z",
    dl_mbps: 162.5,
    ul_mbps: 38.2,
    rsrp: -81,
    sinr: 21.0,
    rsrq: -8,
    rssi: -54,
    signal_quality: "strong" as const,
    ca_summary: "n78 100 MHz + n41 60 MHz",
    primary_band: "n78",
    carrier_name: "TestCarrier 5G",
    network_mode: "5G NR SA",
    event_marker: "CA shift",
  },
};

afterEach(() => {
  setUnauthorizedListener(null);
  MockEventSource.instances = [];
  globalThis.fetch = origFetch;
  globalThis.EventSource = origEventSource;
  globalThis.document = origDocument;
  restoreClock?.();
  restoreClock = null;
});

describe("API client", () => {
  test("intercepts 401, skips auth endpoints, attaches idempotency keys, and resolves timeouts", async () => {
    let unauthorizedCount = 0;
    let capturedHeaders: Headers | null = null;
    setUnauthorizedListener(() => {
      unauthorizedCount++;
    });

    globalThis.fetch = (async (_url: RequestInfo | URL, init?: RequestInit) => {
      capturedHeaders = new Headers(init?.headers);
      return new Response(
        JSON.stringify({ code: "unauthorized", message: "Session expired", retryable: false }),
        { status: 401, headers: { "Content-Type": "application/json" } },
      );
    }) as typeof fetch;

    const api = createRouterApi("http://127.0.0.1:9090");
    await expect(api.getStatus()).rejects.toBeInstanceOf(ApiRequestError);
    expect(unauthorizedCount).toBe(1);

    await expect(api.setAirplaneMode(true)).rejects.toBeInstanceOf(ApiRequestError);
    expect(capturedHeaders?.get("X-Idempotency-Key")).toBeTruthy();
    expect(capturedHeaders?.get("Idempotency-Key")).toBeTruthy();
    expect(unauthorizedCount).toBe(2);

    await expect(api.login("wrong-password")).rejects.toBeInstanceOf(ApiRequestError);
    expect(unauthorizedCount).toBe(2);

    expect(resolveRequestTimeoutMs({ method: "GET", url: "http://127.0.0.1/api/esim/euicc" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/modem/plmn-scan" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/ota/check" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/services/tailscale" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/services/doh" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/wan/wifi/scan" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/wan/ethernet/role" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "GET", url: "http://127.0.0.1/api/wan" })).toBe(10_000);
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/system/debloat" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "GET", url: "http://127.0.0.1/api/status" })).toBe(10_000);
  });

  test("sends remember_me flag on login and setupPassword requests", async () => {
    const sent: Array<{ path: string; body: unknown }> = [];
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = input instanceof Request ? input.url : String(input);
      const bodyText =
        input instanceof Request ? await input.text() : typeof init?.body === "string" ? init.body : "";
      const path = new URL(url).pathname;
      sent.push({ path, body: bodyText ? JSON.parse(bodyText) : undefined });
      const payload =
        path === "/api/auth/setup"
          ? { setup_complete: true, user: "admin" }
          : { authenticated: true, expires_at: "2027-01-01T00:00:00.000Z" };
      return new Response(JSON.stringify(payload), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }) as typeof fetch;

    const api = createRouterApi("http://127.0.0.1:9090");
    await api.login("secret");
    await api.login("secret", true);
    await api.setupPassword("secret", true);

    expect(sent).toEqual([
      { path: "/api/auth/login", body: { password: "secret", remember_me: false } },
      { path: "/api/auth/login", body: { password: "secret", remember_me: true } },
      { path: "/api/auth/setup", body: { password: "secret", remember_me: true } },
    ]);
  });
});

describe("Direct single-tab SseClient", () => {
  test("marks stale after 5s, reopens with backoff, waits for frame before live, and handles visibility", () => {
    const clock = installFakeClock();
    restoreClock = clock.restore;
    const doc = new MockDocument();
    globalThis.EventSource = MockEventSource as unknown as typeof EventSource;
    globalThis.document = doc as unknown as Document;

    const statuses: string[] = [];
    const events: string[] = [];
    let resumeCount = 0;

    const client = new SseClient({
      enabled: true,
      esimDownloadActive: false,
      onEvent: (e) => events.push(e.type),
      onStatusChange: (s) => statuses.push(s),
      onResumeRefresh: () => resumeCount++,
    });

    client.start();
    const first = MockEventSource.instances[0];
    first?.emitOpen();
    first?.emit("Telemetry", TELEMETRY_PAYLOAD);
    expect(statuses.at(-1)).toBe("live");
    expect(events).toEqual(["Telemetry"]);
    expect(resumeCount).toBe(0);

    clock.advance(6000);
    expect(statuses.at(-1)).toBe("stale");
    expect(first?.readyState).toBe(MockEventSource.CLOSED);

    const second = MockEventSource.instances[1];
    second?.emitOpen();
    expect(statuses.at(-1)).toBe("stale");
    expect(resumeCount).toBe(0);
    second?.emit("Telemetry", TELEMETRY_PAYLOAD);
    expect(statuses.at(-1)).toBe("live");
    expect(resumeCount).toBe(1);

    doc.setVisibility("hidden");
    expect(second?.readyState).toBe(MockEventSource.CLOSED);
    doc.setVisibility("visible");
    expect(resumeCount).toBe(2);
    expect(MockEventSource.instances.length).toBeGreaterThanOrEqual(3);

    client.reconnect();
    expect(MockEventSource.instances.length).toBeGreaterThanOrEqual(4);
    client.dispose();
  });

  test("triggers onResumeRefresh on offline -> live recovery after real frame", async () => {
    const clock = installFakeClock();
    restoreClock = clock.restore;
    globalThis.EventSource = MockEventSource as unknown as typeof EventSource;
    globalThis.fetch = (async () => new Response("{}", { status: 200 })) as unknown as typeof fetch;

    const statuses: string[] = [];
    let resumeCount = 0;
    const client = new SseClient({
      enabled: true,
      esimDownloadActive: false,
      onEvent: () => {},
      onStatusChange: (s) => statuses.push(s),
      onResumeRefresh: () => resumeCount++,
    });

    client.start();
    MockEventSource.instances[0]?.emitOpen();
    expect(statuses.at(-1)).toBe("live");
    expect(resumeCount).toBe(0);

    MockEventSource.instances[0]?.emitError(true);
    await Promise.resolve();
    expect(statuses.at(-1)).toBe("offline");

    clock.advance(4000);
    const reconnected = MockEventSource.instances[1];
    reconnected?.emitOpen();
    expect(statuses.at(-1)).toBe("offline");
    expect(resumeCount).toBe(0);

    reconnected?.emit("Telemetry", TELEMETRY_PAYLOAD);
    expect(statuses.at(-1)).toBe("live");
    expect(resumeCount).toBe(1);
    client.dispose();
  });

  test("probes /api/health on EventSource.CLOSED to catch 401 session expiry", async () => {
    const clock = installFakeClock();
    restoreClock = clock.restore;
    globalThis.EventSource = MockEventSource as unknown as typeof EventSource;

    let healthStatus = 200;
    let unauthCount = 0;
    globalThis.fetch = (async () => new Response("{}", { status: healthStatus })) as unknown as typeof fetch;

    const statuses: string[] = [];
    const client = new SseClient({
      enabled: true,
      esimDownloadActive: false,
      onEvent: () => {},
      onStatusChange: (s) => statuses.push(s),
      onUnauthorized: () => unauthCount++,
    });

    client.start();
    MockEventSource.instances[0]?.emitError(true);
    await Promise.resolve();
    await Promise.resolve();
    expect(statuses.at(-1)).toBe("offline");
    expect(unauthCount).toBe(0);

    clock.advance(4000);
    healthStatus = 401;
    MockEventSource.instances[1]?.emitError(true);
    await Promise.resolve();
    await Promise.resolve();
    expect(unauthCount).toBe(1);
    client.dispose();
  });
});

describe("SSE parser, signal classification, and cache reducer", () => {
  test("parses all 9 variants and handles malformed frames safely", () => {
    const seenTypes = new Set<string>();
    let pingCount = 0;
    for (const rel of [
      "sse/telemetry-and-heartbeat.txt",
      "sse/esim-download-progress.txt",
      "sse/sms-otp-and-ota.txt",
    ]) {
      for (const frame of parseSseText(readFixtureText(rel))) {
        if (frame.kind === "ping") pingCount++;
        if (frame.kind === "event") seenTypes.add(frame.event);
      }
    }
    expect(pingCount).toBeGreaterThanOrEqual(3);
    expect(seenTypes).toEqual(
      new Set([
        "Telemetry",
        "Power",
        "Clients",
        "EsimProgress",
        "SmsReceived",
        "OtaState",
        "LcdSettings",
        "WanState",
        "ControlsEvent",
        "RouterAlert",
      ]),
    );

    const wanFrames = parseSseText(
      'id: 21\nevent: WanState\ndata: {"type":"WanState","data":{"timestamp":"2026-12-19T12:00:00Z","active_wan":"ethernet","active_iface":"eth0","mode":"auto_failover","failover_active":false,"ethernet_role":"wan","captive_state":"assist_active","assist_remaining_s":120,"wifi_radio_enabled":false,"wifi_wan_ssid":null,"wifi_concurrency":"idle","quiet_ap":false}}\n\n',
    );
    expect(wanFrames).toHaveLength(1);
    expect(wanFrames[0]?.kind).toBe("event");
    if (wanFrames[0]?.kind === "event") {
      expect(wanFrames[0].event).toBe("WanState");
    }

    const bad = parseSseText(
      'id: 9\nevent: UnknownFuture\ndata: {"type":"UnknownFuture","data":{}}\n\nid: 10\nevent: Telemetry\ndata: {bad json\n\n',
    );
    expect(bad.map((f) => f.kind)).toEqual(["unknown", "unknown"]);
  });

  test("classifies SignalQuality thresholds, unknown enums, and warm-ring gaps", () => {
    expect(classifyRsrp(-85)).toBe("strong");
    expect(classifyRsrp(-95)).toBe("good");
    expect(classifyRsrp(-105)).toBe("fair");
    expect(classifyRsrp(-106)).toBe("weak");
    expect(classifyRsrp(Number.NaN)).toBe("weak");

    const fallback = readFixture<Record<string, string>>("unknown-enum-fallback.json");
    expect(normalizeSignalQuality(-84, fallback.signal_quality)).toBe("strong");
    expect(normalizeStockLcdMode(fallback.stock_lcd_mode)).toBe("apps_lcd");
    expect(safeEnumLabel(fallback.client_connection)).toBe("Usb4 Ethernet");

    const history = readFixture<TelemetryHistory>("telemetry-history.json");
    expect(findTelemetryGaps(history.samples)).toEqual([]);
    expect(findTelemetryGaps([...history.samples.slice(0, 3), history.samples[10]])).toEqual([3]);
  });

  test("applies all SSE variants to React Query cache and derives restarting state", () => {
    const qc = new QueryClient();
    qc.setQueryData(["status"], readFixture<RouterStatus>("status.json"));
    qc.setQueryData(["telemetry-history"], readFixture<TelemetryHistory>("telemetry-history.json"));
    qc.setQueryData(["clients"], readFixture<ClientsResponse>("clients.json"));
    qc.setQueryData(["sms-threads"], readFixture<SmsThreadsResponse>("sms-threads.json"));
    qc.setQueryData(["power-charging"], readFixture<PowerChargingStatus>("power-charging.json"));
    qc.setQueryData(["power-thermals"], readFixture<PowerThermalsStatus>("power-thermals.json"));
    qc.setQueryData(["ota-status"], readFixture<OtaStatus>("ota-status.json"));
    qc.setQueryData(["lcd-settings"], readFixture<LcdSettings>("lcd-settings.json"));

    applySseEventToCache(qc, TELEMETRY_PAYLOAD);
    expect(qc.getQueryData<RouterStatus>(["status"])?.dl_mbps).toBe(162.5);
    expect(qc.getQueryData<TelemetryHistory>(["telemetry-history"])?.samples).toHaveLength(120);

    for (const rel of ["sse/esim-download-progress.txt", "sse/sms-otp-and-ota.txt"]) {
      for (const f of parseSseText(readFixtureText(rel))) {
        if (f.kind === "event") applySseEventToCache(qc, f.payload);
      }
    }
    expect(qc.getQueryData<SseEsimProgressData>(["esim-progress"])?.phase).toBe("complete");
    expect(qc.getQueryData<OtaStatus>(["ota-status"])?.active_slot).toBe("b");
    expect(qc.getQueryData<OtaStatus>(["ota-status"])?.progress).toBeNull();
    expect(qc.getQueryData<LcdSettings>(["lcd-settings"])?.otp_overlay_enabled).toBe(true);

    applySseEventToCache(qc, {
      type: "OtaState",
      data: {
        timestamp: "2026-12-19T14:30:00Z",
        active_slot: "a",
        trial_slot: null,
        channel: "beta",
        trial_active: false,
        trial_attempts: 0,
        trial_seconds_remaining: 0,
        trial_status: "idle",
        pending_version: "1.0.1",
        last_rollback_reason: null,
        progress: {
          phase: "downloading",
          percent: 51,
          bytes_downloaded: 2_500_000,
          total_bytes: 5_000_000,
          target_version: "1.0.1",
          detail: "Downloading firmware",
        },
      },
    });
    expect(qc.getQueryData<OtaStatus>(["ota-status"])?.progress?.percent).toBe(51);
    expect(qc.getQueryData<OtaStatus>(["ota-status"])?.progress?.phase).toBe("downloading");

    expect(
      deriveFreshnessState({
        sseStatus: "live",
        ota: { trial_active: true, trial_status: "running" } as OtaStatus,
        rebooting: false,
      }),
    ).toBe("restarting");
  });

  test("derives desk_preset when Power SSE updates smart charging fields", () => {
    const qc = new QueryClient();
    const initial = readFixture<PowerChargingStatus>("power-charging.json");
    qc.setQueryData(["power-charging"], {
      ...initial,
      enable_sc: true,
      sc_tuisoc: 80,
      desk_preset: "daily_80",
    });

    applySseEventToCache(qc, {
      type: "Power",
      data: {
        timestamp: "2026-12-21T14:50:00Z",
        battery_pct: 64,
        charging_state: "Capped",
        charging_watts: 0,
        enable_sc: true,
        sc_tuisoc: 50,
        charge_full_design_anomaly: false,
        highest_temp_c: 44.2,
        thermals: [],
      },
    });
    expect(qc.getQueryData<PowerChargingStatus>(["power-charging"])?.desk_preset).toBe("desk_50");

    applySseEventToCache(qc, {
      type: "Power",
      data: {
        timestamp: "2026-12-21T14:50:01Z",
        battery_pct: 64,
        charging_state: "Charging",
        charging_watts: 6.5,
        enable_sc: false,
        sc_tuisoc: 100,
        charge_full_design_anomaly: false,
        highest_temp_c: 44.5,
        thermals: [],
      },
    });
    expect(qc.getQueryData<PowerChargingStatus>(["power-charging"])?.desk_preset).toBe("off");
  });

  test("applies WanState SSE events to status and wan caches and invalidates on transition", () => {
    const qc = new QueryClient();
    const invalidated: string[] = [];
    const origInvalidate = qc.invalidateQueries.bind(qc);
    qc.invalidateQueries = ((filters?: { queryKey?: unknown[] }) => {
      invalidated.push(String(filters?.queryKey?.[0] ?? ""));
      return origInvalidate(filters);
    }) as typeof qc.invalidateQueries;

    qc.setQueryData(["status"], readFixture<RouterStatus>("status.json"));
    qc.setQueryData(["wan"], readFixture<WanStatus>("wan.json"));

    applySseEventToCache(qc, {
      type: "WanState",
      data: {
        timestamp: "2026-12-19T12:01:00Z",
        active_wan: "ethernet",
        active_iface: "eth0",
        mode: "auto_failover",
        failover_active: false,
        ethernet_role: "wan",
        captive_state: "assist_active",
        assist_remaining_s: 150,
        wifi_radio_enabled: false,
        wifi_wan_ssid: null,
        wifi_concurrency: "idle",
        quiet_ap: true,
      },
    });

    const status = qc.getQueryData<RouterStatus>(["status"]);
    const wan = qc.getQueryData<WanStatus>(["wan"]);
    expect(status?.active_wan).toBe("ethernet");
    expect(status?.wan_failover_active).toBe(false);
    expect(status?.captive_portal_active).toBe(true);
    expect(status?.ethernet_role).toBe("wan");
    expect(status?.wifi_wan_ssid).toBeNull();
    expect(wan?.active_wan).toBe("ethernet");
    expect(wan?.active_iface).toBe("eth0");
    expect(wan?.captive_portal.state).toBe("assist_active");
    expect(wan?.captive_portal.assist_remaining_s).toBe(150);
    expect(wan?.wifi.radio_enabled).toBe(false);
    expect(wan?.wifi.concurrency).toBe("idle");
    expect(wan?.ethernet.quiet_ap).toBe(true);
    expect(invalidated).toEqual(["wan"]);
  });

  test("invalidates sms-threads on SmsReceived when cache is empty or fetching", () => {
    const smsFrame = parseSseText(readFixtureText("sse/sms-otp-and-ota.txt")).find(
      (f) => f.kind === "event" && f.event === "SmsReceived",
    );
    expect(smsFrame?.kind).toBe("event");
    if (smsFrame?.kind !== "event") return;

    const coldQc = new QueryClient();
    const invalidated: string[] = [];
    const origInvalidate = coldQc.invalidateQueries.bind(coldQc);
    coldQc.invalidateQueries = ((filters?: { queryKey?: unknown[] }) => {
      invalidated.push(String(filters?.queryKey?.[0] ?? ""));
      return origInvalidate(filters);
    }) as typeof coldQc.invalidateQueries;
    applySseEventToCache(coldQc, smsFrame.payload);
    expect(invalidated).toEqual(["sms-threads"]);

    const warmQc = new QueryClient();
    const warmInvalidated: string[] = [];
    const origWarmInvalidate = warmQc.invalidateQueries.bind(warmQc);
    warmQc.invalidateQueries = ((filters?: { queryKey?: unknown[] }) => {
      warmInvalidated.push(String(filters?.queryKey?.[0] ?? ""));
      return origWarmInvalidate(filters);
    }) as typeof warmQc.invalidateQueries;
    warmQc.setQueryData(["sms-threads"], readFixture<SmsThreadsResponse>("sms-threads.json"));
    applySseEventToCache(warmQc, smsFrame.payload);
    expect(warmInvalidated).toEqual([]);
  });

  test("seeds sms-threads on SmsReceived so in-flight empty GET cannot clobber it", async () => {
    const smsFrame = parseSseText(readFixtureText("sse/sms-otp-and-ota.txt")).find(
      (f) => f.kind === "event" && f.event === "SmsReceived",
    );
    expect(smsFrame?.kind).toBe("event");
    if (smsFrame?.kind !== "event" || smsFrame.payload.type !== "SmsReceived") return;

    const msg = smsFrame.payload.data.message;
    const qc = new QueryClient();
    let fetchCount = 0;
    let resolveFirst: ((v: SmsThreadsResponse) => void) | null = null;
    const obs = new QueryObserver<SmsThreadsResponse>(qc, {
      queryKey: ["sms-threads"],
      staleTime: 60_000,
      queryFn: () => {
        fetchCount++;
        if (fetchCount === 1) {
          return new Promise<SmsThreadsResponse>((resolve) => {
            resolveFirst = resolve;
          });
        }
        return Promise.resolve({
          total_unread: smsFrame.payload.type === "SmsReceived" ? smsFrame.payload.data.unread_count : 1,
          threads: [
            {
              thread_id: msg.thread_id,
              address: msg.address,
              last_message_at: msg.timestamp,
              unread_count: msg.unread ? 1 : 0,
              latest_otp_code: msg.otp_code,
              messages: [msg],
            },
          ],
        });
      },
    });
    const unsub = obs.subscribe(() => {});
    try {
      expect(fetchCount).toBe(1);
      expect(qc.getQueryState(["sms-threads"])?.fetchStatus).toBe("fetching");
      expect(qc.getQueryData(["sms-threads"])).toBeUndefined();

      applySseEventToCache(qc, smsFrame.payload);
      expect(resolveFirst).not.toBeNull();
      resolveFirst?.({ total_unread: 0, threads: [] });
      await new Promise((r) => setTimeout(r, 15));

      expect(fetchCount).toBe(2);
      const ids = qc
        .getQueryData<SmsThreadsResponse>(["sms-threads"])
        ?.threads.flatMap((t) => t.messages.map((m) => m.id));
      expect(ids).toContain(msg.id);
    } finally {
      unsub();
      qc.clear();
    }
  });

  test("hydrates non-secret bootstrap cache, enforces expiry, and clears cleanly", () => {
    const store = new Map<string, string>();
    const prevWindow = (globalThis as { window?: unknown }).window;
    (globalThis as { window?: unknown }).window = {
      localStorage: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => void store.set(k, v),
        removeItem: (k: string) => void store.delete(k),
      },
    };
    try {
      const fixture = readFixture<BootstrapSnapshot>("bootstrap.json");
      const withExtraSecret = {
        ...fixture,
        sms_threads: { secret: "should-not-persist" },
        passphrase: "wifi-secret-password",
      } as BootstrapSnapshot;
      const now = 1_700_000_000_000;
      persistBootstrapCache(withExtraSecret, now);
      const savedRaw = store.get(BOOTSTRAP_CACHE_KEY) ?? "";
      expect(savedRaw).not.toContain("should-not-persist");
      expect(savedRaw).not.toContain("wifi-secret-password");

      const qc = new QueryClient();
      expect(hydrateBootstrapCache(qc, now + 30_000)).toBe(true);
      expect(qc.getQueryData<RouterStatus>(["status"])?.device_name).toBe(fixture.status.device_name);
      expect(qc.getQueryData<ObservabilityStatus>(["observability-settings"])?.service_name).toBe(
        fixture.observability.service_name,
      );
      expect(qc.getQueryState(["status"])?.dataUpdatedAt).toBe(0);

      const directQc = new QueryClient();
      applyBootstrapToCache(directQc, fixture, now);
      expect(directQc.getQueryState(["status"])?.dataUpdatedAt).toBe(now);

      const expiredQc = new QueryClient();
      expect(hydrateBootstrapCache(expiredQc, now + BOOTSTRAP_MAX_AGE_MS + 1)).toBe(false);
      expect(store.has(BOOTSTRAP_CACHE_KEY)).toBe(false);

      persistBootstrapCache(fixture, now);
      clearPersistedCache();
      expect(store.has(BOOTSTRAP_CACHE_KEY)).toBe(false);

      const sampleTemplate = fixture.history.samples[0];
      if (sampleTemplate) {
        const longHistory: BootstrapSnapshot = {
          ...fixture,
          history: {
            ...fixture.history,
            samples: Array.from({ length: 120 }, (_, i) => ({ ...sampleTemplate, dl_mbps: i })),
          },
        };
        persistBootstrapCache(longHistory, now);
        const persisted = JSON.parse(store.get(BOOTSTRAP_CACHE_KEY) ?? "{}") as {
          data: BootstrapSnapshot;
        };
        expect(persisted.data.history.samples).toHaveLength(MAX_PERSISTED_HISTORY_SAMPLES);
        expect(persisted.data.history.samples[0]?.dl_mbps).toBe(120 - MAX_PERSISTED_HISTORY_SAMPLES);
        expect(persisted.data.history.samples.at(-1)?.dl_mbps).toBe(119);
      }
    } finally {
      if (prevWindow === undefined) delete (globalThis as { window?: unknown }).window;
      else (globalThis as { window?: unknown }).window = prevWindow;
    }
  });

  test("consumes inline auth meta and bootstrap script once and removes them from DOM", () => {
    const store = new Map<string, string>();
    const prevWindow = (globalThis as { window?: unknown }).window;
    let metaRemoved = false;
    let scriptRemoved = false;
    const fixture = readFixture<BootstrapSnapshot>("bootstrap.json");
    (globalThis as { window?: unknown }).window = {
      localStorage: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => void store.set(k, v),
        removeItem: (k: string) => void store.delete(k),
      },
    };
    globalThis.document = {
      querySelector: (sel: string) =>
        sel === 'meta[name="linklan-auth"]' && !metaRemoved
          ? {
              getAttribute: (name: string) => (name === "content" ? "login" : null),
              remove: () => {
                metaRemoved = true;
              },
            }
          : null,
      getElementById: (id: string) =>
        id === "__LINKLAN_BOOTSTRAP__" && !scriptRemoved
          ? {
              textContent: JSON.stringify(fixture),
              remove: () => {
                scriptRemoved = true;
              },
            }
          : null,
    } as unknown as Document;

    try {
      expect(consumeInlineAuthMeta()).toBe("login");
      expect(metaRemoved).toBe(true);
      expect(consumeInlineAuthMeta()).toBeNull();

      const qc = new QueryClient();
      expect(consumeInlineBootstrap(qc, 1234)).toBe(true);
      expect(scriptRemoved).toBe(true);
      expect(qc.getQueryData<BootstrapSnapshot>(["bootstrap"])?.status.device_name).toBe(
        fixture.status.device_name,
      );
      expect(qc.getQueryData<RouterStatus>(["status"])?.device_name).toBe(fixture.status.device_name);
      expect(qc.getQueryState(["bootstrap"])?.dataUpdatedAt).toBe(1234);
      expect(consumeInlineBootstrap(qc, 1234)).toBe(false);
    } finally {
      if (prevWindow === undefined) delete (globalThis as { window?: unknown }).window;
      else (globalThis as { window?: unknown }).window = prevWindow;
    }
  });

  test("mergeTelemetryHistory prepends older samples and preserves newer SSE samples", () => {
    const fixture = readFixture<TelemetryHistory>("telemetry-history.json");
    const serverFull: TelemetryHistory = {
      ...fixture,
      capacity: 120,
      samples: fixture.samples.slice(0, 118),
    };
    const inlineTail = fixture.samples.slice(90, 118);
    const liveNewer = fixture.samples.slice(118, 120).map((s, idx) => ({
      ...s,
      dl_mbps: 250 + idx,
      event_marker: idx === 1 ? "Live SSE" : null,
    }));
    const prev: TelemetryHistory = {
      capacity: 120,
      samples: [...inlineTail, ...liveNewer],
    };

    const merged = mergeTelemetryHistory(prev, serverFull);
    expect(merged.samples).toHaveLength(120);
    expect(merged.samples[0]?.timestamp).toBe(fixture.samples[0]?.timestamp);
    expect(merged.samples[117]?.timestamp).toBe(fixture.samples[117]?.timestamp);
    expect(merged.samples[118]?.dl_mbps).toBe(250);
    expect(merged.samples[119]?.dl_mbps).toBe(251);
    expect(merged.samples[119]?.event_marker).toBe("Live SSE");

    const serverNewer = mergeTelemetryHistory(
      { ...fixture, samples: fixture.samples.slice(90, 100) },
      fixture,
    );
    expect(serverNewer.samples).toHaveLength(120);

    const dedupFormat = mergeTelemetryHistory(
      {
        ...fixture,
        samples: [{ ...fixture.samples[0], timestamp: "2026-12-17T09:39:19.420Z" }],
      },
      {
        ...fixture,
        samples: [{ ...fixture.samples[0], timestamp: "2026-12-17T09:39:19.42Z" }],
      },
    );
    expect(dedupFormat.samples).toHaveLength(1);
  });

  test("deduplicates replayed SmsReceived messages in sms-threads cache without incrementing unread", () => {
    const smsFrame = parseSseText(readFixtureText("sse/sms-otp-and-ota.txt")).find(
      (f) => f.kind === "event" && f.event === "SmsReceived",
    );
    expect(smsFrame?.kind).toBe("event");
    if (smsFrame?.kind !== "event" || smsFrame.payload.type !== "SmsReceived") return;

    const qc = new QueryClient();
    const initial = readFixture<SmsThreadsResponse>("sms-threads.json");
    qc.setQueryData(["sms-threads"], initial);

    const targetThreadId = smsFrame.payload.data.message.thread_id;
    const beforeThread = initial.threads.find((t) => t.thread_id === targetThreadId);
    const beforeLen = beforeThread?.messages.length ?? 0;
    const beforeUnread = beforeThread?.unread_count ?? 0;

    // Deliver a brand-new unread message on an existing thread, then replay the exact same msg.id.
    const freshEvent = {
      type: "SmsReceived" as const,
      data: {
        ...smsFrame.payload.data,
        unread_count: initial.total_unread + 1,
        message: {
          ...smsFrame.payload.data.message,
          id: "msg_dedup_check_999",
          unread: true,
        },
      },
    };

    applySseEventToCache(qc, freshEvent);
    const afterFirst = qc
      .getQueryData<SmsThreadsResponse>(["sms-threads"])
      ?.threads.find((t) => t.thread_id === targetThreadId);
    expect(afterFirst?.messages.length).toBe(beforeLen + 1);
    expect(afterFirst?.unread_count).toBe(beforeUnread + 1);

    // Replay the exact same SmsReceived event (same msg.id) -> must not duplicate message or bump unread.
    applySseEventToCache(qc, freshEvent);
    const afterReplay = qc
      .getQueryData<SmsThreadsResponse>(["sms-threads"])
      ?.threads.find((t) => t.thread_id === targetThreadId);
    expect(afterReplay?.messages.length).toBe(beforeLen + 1);
    expect(afterReplay?.unread_count).toBe(beforeUnread + 1);
    expect(afterReplay?.messages.filter((m) => m.id === "msg_dedup_check_999")).toHaveLength(1);
  });

  test("invalidates ota-check and ota-status when OtaState progress reaches complete", () => {
    const qc = new QueryClient();
    const invalidated: string[] = [];
    const origInvalidate = qc.invalidateQueries.bind(qc);
    qc.invalidateQueries = ((filters?: { queryKey?: unknown[] }) => {
      invalidated.push(String(filters?.queryKey?.[0] ?? ""));
      return origInvalidate(filters);
    }) as typeof qc.invalidateQueries;

    const baseOta = { ...readFixture<OtaStatus>("ota-status.json"), trial_active: false };
    qc.setQueryData(["ota-status"], baseOta);

    applySseEventToCache(qc, {
      type: "OtaState",
      data: {
        timestamp: "2026-12-21T12:00:00Z",
        active_slot: "a",
        trial_slot: null,
        channel: "stable",
        trial_active: false,
        trial_attempts: 0,
        trial_seconds_remaining: 0,
        trial_status: "idle",
        pending_version: "1.2.1",
        last_rollback_reason: null,
        progress: {
          phase: "downloading",
          percent: 60,
          bytes_downloaded: 3_000_000,
          total_bytes: 5_000_000,
          target_version: "1.2.1",
          detail: "Downloading",
        },
      },
    });
    expect(invalidated).toEqual([]);

    applySseEventToCache(qc, {
      type: "OtaState",
      data: {
        timestamp: "2026-12-21T12:00:10Z",
        active_slot: "a",
        trial_slot: "b",
        channel: "stable",
        trial_active: false,
        trial_attempts: 0,
        trial_seconds_remaining: 0,
        trial_status: "idle",
        pending_version: "1.2.1",
        last_rollback_reason: null,
        progress: {
          phase: "complete",
          percent: 100,
          bytes_downloaded: 5_000_000,
          total_bytes: 5_000_000,
          target_version: "1.2.1",
          detail: "Complete",
        },
      },
    });
    expect(invalidated).toEqual(["ota-check", "ota-status"]);
  });

  test("syncBootstrapCache merges telemetry-history and ignores stale bootstrap after mutation", async () => {
    const qc = new QueryClient();
    const base = readFixture<BootstrapSnapshot>("bootstrap.json");
    const fullHistory = readFixture<TelemetryHistory>("telemetry-history.json");

    // Seed initial bootstrap with full 120-sample history + a newer live SSE sample.
    const newerSample = {
      ...fullHistory.samples[119],
      timestamp: "2026-12-17T09:50:00.000Z",
      dl_mbps: 312.4,
      event_marker: "Fresh SSE",
    };
    const initialSnap: BootstrapSnapshot = {
      ...base,
      history: { capacity: 120, samples: [...fullHistory.samples.slice(1), newerSample] },
    };
    qc.setQueryData(["bootstrap"], initialSnap);
    syncBootstrapCache(qc, initialSnap);

    // A shorter bootstrap history payload must merge instead of truncating cached history.
    const shortHistorySnap: BootstrapSnapshot = {
      ...base,
      history: { capacity: 120, samples: fullHistory.samples.slice(90, 120) },
    };
    syncBootstrapCache(qc, shortHistorySnap);
    const mergedHistory = qc.getQueryData<TelemetryHistory>(["telemetry-history"]);
    expect(mergedHistory?.samples).toHaveLength(120);
    expect(mergedHistory?.samples.at(-1)?.dl_mbps).toBe(312.4);

    // Start an in-flight bootstrap fetch, then complete a mutation updating power-charging.
    let resolveBootstrap: ((snap: BootstrapSnapshot) => void) | null = null;
    let observedSignalAborted = false;
    const obs = new QueryObserver<BootstrapSnapshot>(qc, {
      queryKey: ["bootstrap"],
      staleTime: Number.POSITIVE_INFINITY,
      queryFn: async ({ signal }) => {
        const startEpoch = getBootstrapMutationEpoch(qc);
        signal.addEventListener("abort", () => {
          observedSignalAborted = true;
        });
        const snap = await new Promise<BootstrapSnapshot>((resolve) => {
          resolveBootstrap = resolve;
        });
        return applyBootstrapIfFresh(qc, snap, startEpoch, signal.aborted);
      },
    });
    const unsub = obs.subscribe(() => {});
    try {
      void qc.invalidateQueries({ queryKey: ["bootstrap"] });
      await Promise.resolve();
      expect(resolveBootstrap).not.toBeNull();

      const startEpochBeforeMut = getBootstrapMutationEpoch(qc);
      notifyBootstrapMutation(qc);
      const mutatedCharging: PowerChargingStatus = {
        ...base.charging,
        enable_sc: true,
        sc_tuisoc: 50,
        desk_preset: "desk_50",
      };
      qc.setQueryData(["power-charging"], mutatedCharging);

      // Stale bootstrap resolves with pre-mutation charging data (sc_tuisoc: 80).
      const staleSnap: BootstrapSnapshot = {
        ...base,
        charging: { ...base.charging, enable_sc: true, sc_tuisoc: 80, desk_preset: "daily_80" },
      };
      resolveBootstrap?.(staleSnap);
      await new Promise((r) => setTimeout(r, 15));

      expect(observedSignalAborted).toBe(true);
      expect(qc.getQueryData<PowerChargingStatus>(["power-charging"])?.sc_tuisoc).toBe(50);

      // Direct epoch guard also refuses stale bootstrap even if signal wasn't aborted.
      applyBootstrapIfFresh(qc, staleSnap, startEpochBeforeMut, false);
      expect(qc.getQueryData<PowerChargingStatus>(["power-charging"])?.sc_tuisoc).toBe(50);
    } finally {
      unsub();
      qc.clear();
    }
  });
});
