import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { ApiRequestError, createRouterApi } from "@/api/client";
import type { ClientTelemetryBatch, ObservabilityStatus } from "@/api/types";
import { TelemetryErrorBoundary } from "@/components/TelemetryErrorBoundary";
import {
  createTraceContext,
  flushTelemetry,
  getTelemetryMode,
  getTelemetryQueueSizes,
  installGlobalErrorHooks,
  isTelemetryEnabled,
  recordApiSpan,
  recordClientLog,
  recordNavigationSpan,
  redactTelemetryText,
  setTelemetryAppVersion,
  setTelemetryEnabled,
  setTelemetryPending,
  uninstallGlobalErrorHooks,
} from "@/lib/telemetry";
import { getSessionId, installRuntimeDiagnosticHooks, RateLimiter } from "@/lib/telemetryHooks";
import { installFakeClock, readFixture } from "./test-helpers";

const origFetch = globalThis.fetch;
const origRequest = globalThis.Request;
const origWindow = globalThis.window;
const origDocument = globalThis.document;
const origNavigator = globalThis.navigator;
const origHTMLElement = globalThis.HTMLElement;
const origPerformanceObserver = globalThis.PerformanceObserver;
const origPerformance = globalThis.performance;

class FakeEventTarget {
  private listeners = new Map<string, Set<(ev: Event) => void>>();

  addEventListener(
    type: string,
    fn: (ev: Event) => void,
    _capture?: boolean | AddEventListenerOptions,
  ): void {
    const set = this.listeners.get(type) ?? new Set();
    set.add(fn);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, fn: (ev: Event) => void): void {
    this.listeners.get(type)?.delete(fn);
  }

  dispatch(type: string, event: Record<string, unknown> = {}): void {
    for (const fn of this.listeners.get(type) ?? []) {
      fn(event as unknown as Event);
    }
  }
}

function captureIngestBatches(batches: ClientTelemetryBatch[]): typeof fetch {
  return (async (_input: RequestInfo | URL, init?: RequestInit) => {
    if (typeof init?.body === "string") {
      batches.push(JSON.parse(init.body) as ClientTelemetryBatch);
    }
    return new Response(JSON.stringify({ enabled: true, accepted_spans: 1, accepted_logs: 1, dropped: 0 }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  }) as typeof fetch;
}

beforeEach(() => {
  setTelemetryAppVersion(null);
  setTelemetryEnabled(false);
});

afterEach(() => {
  uninstallGlobalErrorHooks();
  setTelemetryEnabled(false);
  globalThis.fetch = origFetch;
  globalThis.Request = origRequest;
  (globalThis as Record<string, unknown>).window = origWindow;
  (globalThis as Record<string, unknown>).document = origDocument;
  (globalThis as Record<string, unknown>).navigator = origNavigator;
  (globalThis as Record<string, unknown>).HTMLElement = origHTMLElement;
  (globalThis as Record<string, unknown>).PerformanceObserver = origPerformanceObserver;
  (globalThis as Record<string, unknown>).performance = origPerformance;
});

describe("Web OpenTelemetry (OTLP) and traceparent propagation", () => {
  test("attaches W3C traceparent to API calls and emits correlated logs without recursion", async () => {
    const calls: Array<{ url: string; traceparent: string | null; body: string | null }> = [];

    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const req = input instanceof Request ? input : new origRequest(input, init);
      const headers = new Headers(init?.headers ?? req.headers);
      const body = typeof init?.body === "string" ? init.body : null;
      calls.push({ url: req.url, traceparent: headers.get("traceparent"), body });

      if (req.url.endsWith("/api/telemetry/ingest")) {
        return new Response(
          JSON.stringify({ enabled: true, accepted_spans: 1, accepted_logs: 2, dropped: 0 }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response(
        JSON.stringify({ status: "ok", uptime_s: 12, rss_bytes: 1024, fd_count: 8, rild_connected: true }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }) as typeof fetch;

    setTelemetryAppVersion("1.4.2");
    setTelemetryEnabled(true, "http://127.0.0.1:9090");
    const api = createRouterApi("http://127.0.0.1:9090");
    await api.getHealth();

    expect(calls[0]?.traceparent).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);

    const ctx = createTraceContext();
    recordClientLog("error", "Web test error", { view: "diagnostics" }, ctx.traceId, ctx.spanId);
    recordApiSpan({
      traceId: ctx.traceId,
      spanId: ctx.spanId,
      method: "POST",
      path: "/api/telemetry/ingest",
      status: 200,
      startUnixNs: 1000,
      endUnixNs: 2000,
    });
    expect(getTelemetryQueueSizes()).toEqual({ spans: 1, logs: 2 });

    await flushTelemetry("http://127.0.0.1:9090");
    expect(getTelemetryQueueSizes()).toEqual({ spans: 0, logs: 0 });
    expect(calls).toHaveLength(2);

    const batch = JSON.parse(calls[1]?.body ?? "{}") as ClientTelemetryBatch;
    expect(batch.source).toBe("web");
    expect(batch.app_version).toBe("1.4.2");
    expect(batch.spans).toHaveLength(1);
    expect(batch.spans[0]?.name).toBe("GET /api/health");
    expect(batch.logs).toHaveLength(2);
    expect(batch.logs[0]?.severity).toBe("debug");
    expect(batch.logs[0]?.trace_id).toBe(batch.spans[0]?.trace_id);
    expect(batch.logs[0]?.span_id).toBe(batch.spans[0]?.span_id);
    expect(batch.logs[1]?.body).toBe("Web test error");
  });

  test("buffers in pending mode without flushing until enabled, and drops on disable", async () => {
    const ingestBodies: ClientTelemetryBatch[] = [];
    let resolveFlushed!: () => void;
    const flushed = new Promise<void>((resolve) => {
      resolveFlushed = resolve;
    });

    globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      if (typeof init?.body === "string") {
        ingestBodies.push(JSON.parse(init.body) as ClientTelemetryBatch);
      }
      resolveFlushed();
      return new Response(
        JSON.stringify({ enabled: true, accepted_spans: 1, accepted_logs: 1, dropped: 0 }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }) as typeof fetch;

    setTelemetryPending("http://127.0.0.1:9090");
    expect(getTelemetryMode()).toBe("pending");
    expect(isTelemetryEnabled()).toBe(false);

    recordNavigationSpan("/internet", "internet");
    expect(getTelemetryQueueSizes()).toEqual({ spans: 1, logs: 1 });

    await flushTelemetry("http://127.0.0.1:9090");
    expect(ingestBodies).toHaveLength(0);
    expect(getTelemetryQueueSizes()).toEqual({ spans: 1, logs: 1 });

    setTelemetryEnabled(true, "http://127.0.0.1:9090");
    expect(getTelemetryMode()).toBe("enabled");
    expect(isTelemetryEnabled()).toBe(true);
    await flushed;
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(ingestBodies).toHaveLength(1);
    expect(ingestBodies[0]?.spans[0]?.name).toBe("UI navigate /internet");
    expect(ingestBodies[0]?.spans[0]?.kind).toBe("internal");
    expect(ingestBodies[0]?.logs[0]?.severity).toBe("info");
    expect(ingestBodies[0]?.logs[0]?.trace_id).toBe(ingestBodies[0]?.spans[0]?.trace_id);
    expect(ingestBodies[0]?.logs[0]?.span_id).toBe(ingestBodies[0]?.spans[0]?.span_id);
    expect(getTelemetryQueueSizes()).toEqual({ spans: 0, logs: 0 });

    setTelemetryPending("http://127.0.0.1:9090");
    recordClientLog("warn", "Pending warning");
    expect(getTelemetryQueueSizes()).toEqual({ spans: 0, logs: 1 });

    setTelemetryEnabled(false);
    expect(getTelemetryMode()).toBe("disabled");
    expect(getTelemetryQueueSizes()).toEqual({ spans: 0, logs: 0 });
    recordClientLog("error", "Suppressed after disable");
    recordNavigationSpan("/settings", "settings");
    expect(getTelemetryQueueSizes()).toEqual({ spans: 0, logs: 0 });
  });

  test("redacts sensitive credentials and device identifiers across bodies, status messages, and attributes", async () => {
    const sample =
      "token=abc123 password=hunter2 secret=topsecret passphrase=letmein authorization: Bearer eyJ.foo.bar bearer xyz987 imei=000000000000000 iccid=8901000000000000000 eid=89049032000000000000000000000000 key=llk_demo_token_42";
    const redacted = redactTelemetryText(sample);

    for (const secret of [
      "abc123",
      "hunter2",
      "topsecret",
      "letmein",
      "eyJ.foo.bar",
      "xyz987",
      "000000000000000",
      "8901000000000000000",
      "89049032000000000000000000000000",
      "llk_demo_token_42",
    ]) {
      expect(redacted).not.toContain(secret);
    }

    let sentBatch: ClientTelemetryBatch | null = null;
    globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      if (typeof init?.body === "string") {
        sentBatch = JSON.parse(init.body) as ClientTelemetryBatch;
      }
      return new Response(
        JSON.stringify({ enabled: true, accepted_spans: 1, accepted_logs: 2, dropped: 0 }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }) as typeof fetch;

    setTelemetryEnabled(true, "http://127.0.0.1:9090");
    const ctx = createTraceContext();
    recordApiSpan({
      traceId: ctx.traceId,
      spanId: ctx.spanId,
      method: "POST",
      path: "/api/auth/login",
      status: 401,
      startUnixNs: 1000,
      endUnixNs: 2000,
      errorMessage: "password=supersecret llk_span_secret",
    });
    recordClientLog("warn", "Failed with token=tokval", { detail: "authorization: Bearer tokhdr" });
    await flushTelemetry("http://127.0.0.1:9090");

    const serialized = JSON.stringify(sentBatch);
    expect(serialized).not.toContain("supersecret");
    expect(serialized).not.toContain("llk_span_secret");
    expect(serialized).not.toContain("tokval");
    expect(serialized).not.toContain("tokhdr");
    expect(sentBatch?.logs[0]?.severity).toBe("error");
  });

  test("maps API span log severities from status and method", async () => {
    let sentBatch: ClientTelemetryBatch | null = null;
    globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      if (typeof init?.body === "string") {
        sentBatch = JSON.parse(init.body) as ClientTelemetryBatch;
      }
      return new Response(
        JSON.stringify({ enabled: true, accepted_spans: 4, accepted_logs: 4, dropped: 0 }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }) as typeof fetch;

    setTelemetryEnabled(true, "http://127.0.0.1:9090");
    const cases = [
      { method: "GET", path: "/api/status", status: 200, expected: "debug" },
      { method: "POST", path: "/api/system/reboot", status: 200, expected: "info" },
      { method: "GET", path: "/api/missing", status: 404, expected: "warn" },
      { method: "GET", path: "/api/fail", status: 500, expected: "error" },
    ] as const;

    for (const c of cases) {
      const ctx = createTraceContext();
      recordApiSpan({
        traceId: ctx.traceId,
        spanId: ctx.spanId,
        method: c.method,
        path: c.path,
        status: c.status,
        startUnixNs: 1000,
        endUnixNs: 2000,
      });
    }

    await flushTelemetry("http://127.0.0.1:9090");
    expect(sentBatch?.logs.map((l) => l.severity)).toEqual(cases.map((c) => c.expected));
  });

  test("reads default observability fixture with debug log level enabled", () => {
    const initial = readFixture<ObservabilityStatus>("observability.json");
    expect(initial.enabled).toBe(true);
    expect(initial.log_level).toBe("debug");
    expect(initial.endpoint).toBe("https://otel.example.test");
  });

  test("redacts expanded Wi-Fi, telecom, session, Tailscale, and eSIM LPA secrets", () => {
    const sample =
      "psk=wifi_psk_99 pre_shared_key=shared_hex_88 wpa_passphrase=wpa_secret_77 imsi=310410123456789 msisdn=15551234567 cookie=sid_cookie_11 session=raw_sess_22 linklan_session=ll_sess_33 tskey-auth-kAbC123-xyz TSKEY-API-upper999 lpa:1$smdp.example.test$ACTIVATION-CODE-1 LPA:1$SMDP.UPPER.TEST$ACT-2";
    const redacted = redactTelemetryText(sample);
    for (const s of [
      "wifi_psk_99",
      "shared_hex_88",
      "wpa_secret_77",
      "310410123456789",
      "15551234567",
      "sid_cookie_11",
      "raw_sess_22",
      "ll_sess_33",
      "kAbC123-xyz",
      "upper999",
      "ACTIVATION-CODE-1",
      "ACT-2",
    ])
      expect(redacted).not.toContain(s);
    expect(redacted).toMatch(/psk=\[REDACTED\].*pre_shared_key=\[REDACTED\].*imsi=\[REDACTED\]/);
    expect(redacted).toMatch(/cookie=\[REDACTED\].*linklan_session=\[REDACTED\]/);
  });

  test("rate-limits console errors/warns and emits one coalesced drop warning on rollover", async () => {
    const limiter = new RateLimiter(30, 10_000, () => 1_000);
    for (let i = 0; i < 30; i++)
      expect(limiter.take(1_000)).toEqual({ allowed: true, droppedBeforeRollover: 0 });
    expect(limiter.take(2_000)).toEqual({ allowed: false, droppedBeforeRollover: 0 });
    expect(limiter.take(3_000)).toEqual({ allowed: false, droppedBeforeRollover: 0 });
    expect(limiter.take(11_000)).toEqual({ allowed: true, droppedBeforeRollover: 2 });

    const clock = installFakeClock();
    (globalThis as Record<string, unknown>).window = Object.assign(new FakeEventTarget(), {
      location: { pathname: "/network" },
    });
    const batches: ClientTelemetryBatch[] = [];
    globalThis.fetch = captureIngestBatches(batches);
    const origError = console.error;
    const origWarn = console.warn;
    console.error = () => {};
    console.warn = () => {};
    try {
      setTelemetryPending("http://127.0.0.1:9090");
      installGlobalErrorHooks();
      installGlobalErrorHooks();
      for (let i = 0; i < 35; i++) i % 2 === 0 ? console.error(`err-${i}`) : console.warn(`warn-${i}`);
      expect(getTelemetryQueueSizes().logs).toBe(30);
      clock.advance(10_000);
      console.error("after-rollover");
      expect(getTelemetryQueueSizes().logs).toBe(32);
      setTelemetryEnabled(true, "http://127.0.0.1:9090");
      await new Promise((resolve) => setTimeout(resolve, 0));
      const coalesced = batches
        .flatMap((b) => b.logs)
        .find((l) => l.attributes?.["log.source"] === "console.rate_limit");
      expect(coalesced?.severity).toBe("warn");
      expect(coalesced?.attributes?.["log.dropped"]).toBe("5");
      expect(coalesced?.attributes?.["session.id"]).toBe(getSessionId());
      expect(coalesced?.attributes?.["ui.route"]).toBe("/network");
    } finally {
      uninstallGlobalErrorHooks();
      console.error = origError;
      console.warn = origWarn;
      clock.restore();
    }
  });

  test("TelemetryErrorBoundary logs redacted component stack and renders accessible recovery card", async () => {
    (globalThis as Record<string, unknown>).window = Object.assign(new FakeEventTarget(), {
      location: { pathname: "/services", reload: () => {} },
    });
    const batches: ClientTelemetryBatch[] = [];
    globalThis.fetch = captureIngestBatches(batches);
    setTelemetryEnabled(true, "http://127.0.0.1:9090");
    const boom = new TypeError("Render failed token=secret_err_tok");
    const derived = TelemetryErrorBoundary.getDerivedStateFromError(boom);
    expect(derived.hasError).toBe(true);
    const boundary = new TelemetryErrorBoundary({ children: createElement("div", null, "ok") });
    boundary.state = derived;
    const html = renderToStaticMarkup(boundary.render() as ReturnType<typeof createElement>);
    expect(html).toContain('role="alert"');
    expect(html).toContain("Reload Console");
    expect(html).not.toContain("secret_err_tok");
    boundary.componentDidCatch(boom, { componentStack: "\n  at Broken (psk=stack_psk)" });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const entry = batches[0]?.logs[0];
    expect(entry?.severity).toBe("error");
    expect(entry?.attributes?.["error.name"]).toBe("TypeError");
    expect(entry?.attributes?.["error.message"]).not.toContain("secret_err_tok");
    expect(entry?.attributes?.["error.component_stack"]).not.toContain("stack_psk");
    expect(entry?.attributes?.["ui.route"]).toBe("/services");
  });

  test("createRouterApi logs structured API errors, JSON parse errors, timeouts, and skips ingest", async () => {
    const batches: ClientTelemetryBatch[] = [];
    let nextFetch: (req: Request) => Promise<Response> = async () =>
      new Response(
        JSON.stringify({
          code: "MODEM_BUSY",
          message: "Busy token=api_secret",
          retryable: true,
          request_id: "req-42",
        }),
        { status: 503, headers: { "Content-Type": "application/json" } },
      );
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const req = input instanceof Request ? input : new origRequest(input, init);
      return req.url.endsWith("/api/telemetry/ingest")
        ? captureIngestBatches(batches)(input, init)
        : nextFetch(req);
    }) as typeof fetch;
    setTelemetryEnabled(true, "http://127.0.0.1:9090");
    const api = createRouterApi("http://127.0.0.1:9090");
    await expect(api.getHealth()).rejects.toBeInstanceOf(ApiRequestError);
    nextFetch = async () => new Response("{not-json", { status: 200 });
    await expect(api.getHealth()).rejects.toBeInstanceOf(ApiRequestError);
    nextFetch = async () => {
      throw new DOMException("The operation was aborted", "AbortError");
    };
    await expect(api.getHealth()).rejects.toMatchObject({ name: "AbortError" });
    await flushTelemetry("http://127.0.0.1:9090");
    const apiLogs = batches
      .flatMap((b) => b.logs)
      .filter((l) => l.attributes?.["log.source"] === "api.client");
    expect(apiLogs).toHaveLength(3);
    expect(apiLogs[0]?.severity).toBe("error");
    expect(apiLogs[0]?.attributes?.["api.code"]).toBe("MODEM_BUSY");
    expect(apiLogs[0]?.attributes?.["api.request_id"]).toBe("req-42");
    expect(apiLogs[0]?.attributes?.["http.response.status_code"]).toBe("503");
    expect(apiLogs[0]?.body).not.toContain("api_secret");
    expect(apiLogs[1]?.attributes?.["parse.error"]).toBeTruthy();
    expect(apiLogs[1]?.attributes?.["http.response.status_code"]).toBe("200");
    expect(apiLogs[2]?.attributes?.["http.timeout_ms"]).toBe("10000");
    expect(apiLogs[2]?.attributes?.["url.path"]).toBe("/api/health");
  });

  test("runtime diagnostic hooks capture resource, network, lifecycle, CSP, longtask, and boot events", async () => {
    const g = globalThis as Record<string, unknown>;
    let obsCb: ((list: { getEntries: () => Array<{ duration: number; name: string }> }) => void) | null =
      null;
    class MockEl {
      constructor(
        public tagName: string,
        private attrs: Record<string, string>,
      ) {}
      getAttribute = (k: string) => this.attrs[k] ?? null;
    }
    const win = Object.assign(new FakeEventTarget(), {
      innerWidth: 1280,
      innerHeight: 800,
      location: { pathname: "/" },
    });
    const doc = Object.assign(new FakeEventTarget(), {
      visibilityState: "visible",
      readyState: "complete",
      documentElement: { getAttribute: () => "dark", classList: { contains: () => true } },
    });
    const conn = Object.assign(new FakeEventTarget(), { effectiveType: "4g", downlink: 25, rtt: 40 });
    Object.assign(g, {
      window: win,
      document: doc,
      HTMLElement: MockEl,
      navigator: { connection: conn },
      PerformanceObserver: class {
        constructor(cb: typeof obsCb) {
          obsCb = cb;
        }
        observe() {}
        disconnect() {}
      },
      performance: {
        getEntriesByType: () => [{ type: "navigate", domContentLoadedEventEnd: 120.4, loadEventEnd: 340.8 }],
      },
    });
    const recorded: Array<{ severity: string; body: string; attrs: Record<string, string> }> = [];
    let flushes = 0;
    const stop = installRuntimeDiagnosticHooks(
      (s, b, a = {}) => recorded.push({ severity: s, body: b, attrs: a }),
      () => {
        flushes += 1;
      },
      redactTelemetryText,
    );
    try {
      win.dispatch("offline");
      win.dispatch("online");
      win.dispatch("error", {
        target: new MockEl("IMG", { src: "https://router.test/a.png?token=img_secret" }),
      });
      conn.dispatch("change");
      doc.visibilityState = "hidden";
      doc.dispatch("visibilitychange");
      win.dispatch("pageshow", { persisted: true });
      win.dispatch("securitypolicyviolation", {
        effectiveDirective: "script-src",
        blockedURI: "https://evil.test/x.js?psk=csp_secret",
      });
      obsCb?.({
        getEntries: () => [
          { duration: 100, name: "short" },
          ...Array.from({ length: 7 }, (_, i) => ({ duration: 300, name: `t${i}` })),
        ],
      });
      await Promise.resolve();
      const bySrc = (src: string) => recorded.find((r) => r.attrs["log.source"] === src);
      expect(bySrc("network")?.attrs["network.online"]).toBe("false");
      expect(recorded.some((r) => r.severity === "info" && r.attrs["network.online"] === "true")).toBe(true);
      expect(bySrc("resource.error")?.attrs).toMatchObject({ "resource.tag": "IMG" });
      expect(bySrc("resource.error")?.attrs["resource.url"]).not.toContain("img_secret");
      expect(bySrc("network.connection")?.attrs.effectiveType).toBe("4g");
      expect(flushes).toBe(1);
      expect(recorded.some((r) => r.attrs["page.persisted"] === "true")).toBe(true);
      expect(bySrc("csp")?.attrs["csp.blocked_uri"]).not.toContain("csp_secret");
      expect(recorded.filter((r) => r.attrs["log.source"] === "longtask")).toHaveLength(5);
      expect(bySrc("boot")?.attrs).toMatchObject({
        viewport: "1280x800",
        theme: "dark",
        "navigation.type": "navigate",
      });
    } finally {
      stop();
    }
  });

  test("emits zero outbound telemetry requests when disabled (demo mode isolation)", async () => {
    const ingestUrls: string[] = [];
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = input instanceof Request ? input.url : String(input);
      if (url.includes("/api/telemetry/ingest")) ingestUrls.push(url);
      return new Response(JSON.stringify({ code: "ERR", message: "boom", retryable: false }), {
        status: 500,
      });
    }) as typeof fetch;

    setTelemetryEnabled(false);
    recordClientLog("error", "Must drop");
    recordNavigationSpan("/", "dashboard");
    const api = createRouterApi("http://127.0.0.1:9090");
    await expect(api.getHealth()).rejects.toBeInstanceOf(ApiRequestError);
    await flushTelemetry("http://127.0.0.1:9090");

    expect(getTelemetryQueueSizes()).toEqual({ spans: 0, logs: 0 });
    expect(ingestUrls).toHaveLength(0);
  });
});
