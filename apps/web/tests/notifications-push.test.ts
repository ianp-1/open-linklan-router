import { afterEach, describe, expect, test } from "bun:test";
import { QueryClient } from "@tanstack/react-query";
import { createRouterApi } from "@/api/client";
import type {
  RouterAlertEvent,
  RouterAlertsResponse,
  SseEvent,
  WebPushSubscriptionsResponse,
  WebPushVapidKeyResponse,
} from "@/api/types";
import { applySseEventToCache } from "@/hooks/sseCacheReducer";
import {
  clearAll,
  getNotificationSnapshot,
  MAX_IN_APP_NOTIFICATIONS,
  markAllRead,
  markNotificationRead,
  resetNotificationStore,
  seedRecentAlerts,
} from "@/lib/notifications";
import { parseSseText } from "@/lib/sse";
import {
  arrayBufferToBase64Url,
  detectWebPushSupport,
  extractSubscriptionPayload,
  urlBase64ToUint8Array,
} from "@/lib/webPush";
import { readFixture, readFixtureText } from "./test-helpers";

const origFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = origFetch;
  resetNotificationStore();
});

describe("Web Push capability detection and key encoding", () => {
  test("detectWebPushSupport covers all 4 discriminated states", () => {
    expect(
      detectWebPushSupport({
        isSecureContext: true,
        hasServiceWorker: true,
        hasPushManager: true,
        hasNotification: true,
        userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/131.0.0.0",
        platform: "MacIntel",
        maxTouchPoints: 0,
        isStandalone: false,
      }),
    ).toBe("supported");

    expect(
      detectWebPushSupport({
        isSecureContext: false,
        hasServiceWorker: true,
        hasPushManager: true,
        hasNotification: true,
        userAgent: "Mozilla/5.0 Chrome/131.0.0.0",
        platform: "Win32",
        maxTouchPoints: 0,
        isStandalone: false,
      }),
    ).toBe("insecure_context");

    expect(
      detectWebPushSupport({
        isSecureContext: true,
        hasServiceWorker: true,
        hasPushManager: false,
        hasNotification: false,
        userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Safari/604.1",
        platform: "iPhone",
        maxTouchPoints: 5,
        isStandalone: false,
      }),
    ).toBe("ios_install_required");

    expect(
      detectWebPushSupport({
        isSecureContext: true,
        hasServiceWorker: true,
        hasPushManager: false,
        hasNotification: false,
        userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Safari/605.1.15",
        platform: "MacIntel",
        maxTouchPoints: 5,
        isStandalone: false,
      }),
    ).toBe("ios_install_required");

    expect(
      detectWebPushSupport({
        isSecureContext: true,
        hasServiceWorker: true,
        hasPushManager: true,
        hasNotification: true,
        userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Safari/604.1",
        platform: "iPhone",
        maxTouchPoints: 5,
        isStandalone: true,
      }),
    ).toBe("supported");

    expect(
      detectWebPushSupport({
        isSecureContext: true,
        hasServiceWorker: false,
        hasPushManager: false,
        hasNotification: false,
        userAgent: "Mozilla/5.0 (X11; Linux x86_64) CustomWebView/1.0",
        platform: "Linux x86_64",
        maxTouchPoints: 0,
        isStandalone: false,
      }),
    ).toBe("unsupported");
  });

  test("urlBase64ToUint8Array decodes unpadded base64url VAPID public keys and round-trips", () => {
    const vapidFixture = readFixture<WebPushVapidKeyResponse>("services-push-vapid-key.json");
    const decodedKey = urlBase64ToUint8Array(vapidFixture.public_key);
    expect(decodedKey).toBeInstanceOf(Uint8Array);
    expect(decodedKey.length).toBe(65);
    expect(decodedKey[0]).toBe(0x04);
    expect(arrayBufferToBase64Url(decodedKey.buffer)).toBe(vapidFixture.public_key);

    const urlSafeBytes = urlBase64ToUint8Array("-_8");
    expect(Array.from(urlSafeBytes)).toEqual([0xfb, 0xff]);
  });

  test("extractSubscriptionPayload serializes p256dh and auth to base64url without padding", () => {
    const p256dhBytes = new Uint8Array([0x04, 0xfb, 0xff, 0x10, 0x20]).buffer;
    const authBytes = new Uint8Array([0xaa, 0xbb, 0xcc, 0xdd]).buffer;
    const fakeSub = {
      endpoint: "https://push.example.invalid/send/abc123",
      getKey: (name: PushEncryptionKeyName) => (name === "p256dh" ? p256dhBytes : authBytes),
    } as unknown as PushSubscription;

    const payload = extractSubscriptionPayload(fakeSub, "  Travel Browser  ");
    expect(payload).toEqual({
      endpoint: "https://push.example.invalid/send/abc123",
      keys: {
        p256dh: arrayBufferToBase64Url(p256dhBytes),
        auth: arrayBufferToBase64Url(authBytes),
      },
      label: "Travel Browser",
    });

    const missingKeysSub = {
      endpoint: "https://push.example.invalid/send/empty",
      getKey: () => null,
    } as unknown as PushSubscription;
    expect(() => extractSubscriptionPayload(missingKeysSub)).toThrow("missing encryption keys");
  });
});

describe("RouterAlert and SmsReceived SSE cache reducer and notification store", () => {
  test("updates services-alerts query cache and notification store with dedup and read controls", () => {
    const qc = new QueryClient();
    const initialAlerts = readFixture<RouterAlertsResponse>("services-alerts.json");
    qc.setQueryData(["services-alerts"], initialAlerts);

    seedRecentAlerts(initialAlerts.recent_alerts);
    expect(getNotificationSnapshot().items).toHaveLength(1);
    expect(getNotificationSnapshot().unreadCount).toBe(0);

    const frames = parseSseText(readFixtureText("sse/sms-otp-and-ota.txt"));
    const routerAlertFrame = frames.find((f) => f.kind === "event" && f.event === "RouterAlert");
    const smsFrame = frames.find((f) => f.kind === "event" && f.event === "SmsReceived");
    expect(routerAlertFrame?.kind).toBe("event");
    expect(smsFrame?.kind).toBe("event");
    if (routerAlertFrame?.kind !== "event" || smsFrame?.kind !== "event") return;

    applySseEventToCache(qc, routerAlertFrame.payload);
    applySseEventToCache(qc, routerAlertFrame.payload);

    const cachedAlerts = qc.getQueryData<RouterAlertsResponse>(["services-alerts"]);
    expect(cachedAlerts?.recent_alerts[0]?.id).toBe("al_wan_failover_1");
    expect(cachedAlerts?.recent_alerts.filter((a) => a.id === "al_wan_failover_1")).toHaveLength(1);
    expect(getNotificationSnapshot().unreadCount).toBe(1);

    applySseEventToCache(qc, smsFrame.payload);
    applySseEventToCache(qc, smsFrame.payload);

    const snap = getNotificationSnapshot();
    expect(snap.unreadCount).toBe(2);
    expect(snap.items[0]?.type).toBe("sms");
    if (snap.items[0]?.type === "sms") {
      expect(snap.items[0].otpCode).toBe("482910");
      expect(snap.items[0].threadId).toBe("thr_001");
    }

    markNotificationRead(snap.items[0].id);
    expect(getNotificationSnapshot().unreadCount).toBe(1);

    markAllRead();
    expect(getNotificationSnapshot().unreadCount).toBe(0);

    clearAll();
    expect(getNotificationSnapshot().items).toHaveLength(0);
  });

  test("caps recent alerts in cache and notification store at 32 items", () => {
    const qc = new QueryClient();
    const initialAlerts = readFixture<RouterAlertsResponse>("services-alerts.json");
    qc.setQueryData(["services-alerts"], { ...initialAlerts, recent_alerts: [] });

    for (let i = 0; i < 40; i += 1) {
      const alert: RouterAlertEvent = {
        id: `al_burst_${i}`,
        kind: "thermal_throttle",
        severity: "warn",
        title: `Thermal #${i}`,
        message: `Stage ${i}`,
        timestamp: new Date(1_797_500_000_000 + i * 1000).toISOString(),
        dispatched_sinks: ["web_push"],
        queued_retries: 0,
      };
      const event: SseEvent = {
        type: "RouterAlert",
        data: { timestamp: alert.timestamp, alert },
      };
      applySseEventToCache(qc, event);
    }

    expect(qc.getQueryData<RouterAlertsResponse>(["services-alerts"])?.recent_alerts).toHaveLength(
      MAX_IN_APP_NOTIFICATIONS,
    );
    expect(getNotificationSnapshot().items).toHaveLength(MAX_IN_APP_NOTIFICATIONS);
    expect(getNotificationSnapshot().unreadCount).toBe(MAX_IN_APP_NOTIFICATIONS);
  });

  test("wires Web Push REST endpoints in createRouterApi", async () => {
    const calls: Array<{ method: string; url: string }> = [];
    const subsFixture = readFixture<WebPushSubscriptionsResponse>("services-push-subscriptions.json");
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const req = input instanceof Request ? input : null;
      const url = req ? req.url : String(input);
      const method = req ? req.method : (init?.method ?? "GET");
      calls.push({ method, url });
      return new Response(JSON.stringify(subsFixture), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }) as typeof fetch;

    const api = createRouterApi("http://127.0.0.1:9090");
    await api.getPushVapidKey();
    await api.getPushSubscriptions();
    await api.subscribeWebPush({
      endpoint: "https://push.example.invalid/send/xyz",
      keys: { p256dh: "abc", auth: "def" },
      label: "Laptop",
    });
    await api.deletePushSubscription("wp_0123456789ab");

    expect(calls).toEqual([
      { method: "GET", url: "http://127.0.0.1:9090/api/services/push/vapid-key" },
      { method: "GET", url: "http://127.0.0.1:9090/api/services/push/subscriptions" },
      { method: "POST", url: "http://127.0.0.1:9090/api/services/push/subscriptions" },
      { method: "DELETE", url: "http://127.0.0.1:9090/api/services/push/subscriptions/wp_0123456789ab" },
    ]);
  });
});
