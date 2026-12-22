import type {
  ClientLogEvent,
  ClientSpanEvent,
  ClientTelemetryBatch,
  ObservabilityLogLevel,
} from "@/api/types";

import {
  CONSOLE_MAX_PER_WINDOW,
  CONSOLE_WINDOW_MS,
  getSessionId,
  installRuntimeDiagnosticHooks,
  RateLimiter,
} from "@/lib/telemetryHooks";

const MAX_SPANS = 120;
const MAX_LOGS = 160;
const FLUSH_THRESHOLD = 15;
const FLUSH_INTERVAL_MS = 10_000;
const MAX_LOG_BODY_LEN = 2048;
const MAX_STATUS_MSG_LEN = 512;

export type TelemetryMode = "pending" | "enabled" | "disabled";

export interface WebTraceContext {
  traceId: string;
  spanId: string;
  traceparent: string;
}

let telemetryMode: TelemetryMode = "pending";
let telemetryBaseUrl = "";
let telemetryAppVersion: string | null = null;
let hooksInstalled = false;
let uninstallHooks: (() => void) | null = null;
let inConsoleHook = false;
let flushing = false;
let flushTimer: ReturnType<typeof setInterval> | null = null;

const spanQueue: ClientSpanEvent[] = [];
const logQueue: ClientLogEvent[] = [];

const AUTH_HEADER_RE = /(authorization\s*:\s*)(?:bearer\s+|basic\s+)?(?:"[^"]*"|'[^']*'|[^\s,;'"}\]]+)/gi;
const BEARER_RE = /(\bbearer\s+)[^\s,;'"}\]]+/gi;
const KV_SECRET_RE =
  /(\b(?:wpa_passphrase|pre_shared_key|linklan_session|passphrase|password|secret|token|psk|imei|iccid|eid|imsi|msisdn|cookie|session)\s*=\s*)(?:"[^"]*"|'[^']*'|[^\s&,;'"}\]]+)/gi;
const LLK_TOKEN_RE = /\bllk_[A-Za-z0-9_-]+/g;
const TSKEY_RE = /\btskey-[A-Za-z0-9_-]+/gi;
const LPA_CODE_RE = /lpa:1\$[^\s,;'"}\]]+/gi;

const FAST_SECRET_HINT_RE = /[:=]|bearer\s|llk_|tskey-|lpa:1\$/i;

export function redactTelemetryText(input: string): string {
  if (!input || !FAST_SECRET_HINT_RE.test(input)) return input || "";
  return input
    .replace(AUTH_HEADER_RE, "$1[REDACTED]")
    .replace(BEARER_RE, "$1[REDACTED]")
    .replace(KV_SECRET_RE, "$1[REDACTED]")
    .replace(LLK_TOKEN_RE, "[REDACTED]")
    .replace(TSKEY_RE, "[REDACTED]")
    .replace(LPA_CODE_RE, "[REDACTED]");
}

function redactAttributes(attributes: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(attributes)) {
    out[key] = redactTelemetryText(value);
  }
  return out;
}

function randomHex(byteCount: number): string {
  const bytes = new Uint8Array(byteCount);
  if (typeof globalThis.crypto?.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < byteCount; i++) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  let nonZero = false;
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    if (bytes[i] !== 0) nonZero = true;
    out += bytes[i].toString(16).padStart(2, "0");
  }
  if (!nonZero) {
    return `${out.slice(0, -1)}1`;
  }
  return out;
}

export function nowUnixNs(): number {
  return Math.trunc(Date.now()) * 1_000_000;
}

export function createTraceContext(): WebTraceContext {
  const traceId = randomHex(16);
  const spanId = randomHex(8);
  return {
    traceId,
    spanId,
    traceparent: `00-${traceId}-${spanId}-01`,
  };
}

export function setTelemetryPending(baseUrl = telemetryBaseUrl): void {
  telemetryMode = "pending";
  telemetryBaseUrl = baseUrl;
}

export function setTelemetryAppVersion(version: string | null | undefined): void {
  const trimmed = version?.trim();
  telemetryAppVersion = trimmed ? trimmed : null;
}

export function getTelemetryMode(): TelemetryMode {
  return telemetryMode;
}

export function setTelemetryEnabled(enabled: boolean, baseUrl = telemetryBaseUrl): void {
  telemetryBaseUrl = baseUrl;
  if (enabled) {
    telemetryMode = "enabled";
    if (spanQueue.length > 0 || logQueue.length > 0) {
      void flushTelemetry();
    }
    return;
  }
  telemetryMode = "disabled";
  spanQueue.length = 0;
  logQueue.length = 0;
}

export function isTelemetryEnabled(): boolean {
  return telemetryMode === "enabled";
}

export function getTelemetryQueueSizes(): { spans: number; logs: number } {
  return { spans: spanQueue.length, logs: logQueue.length };
}

function pushBounded<T>(queue: T[], item: T, cap: number): void {
  if (queue.length >= cap) {
    queue.shift();
  }
  queue.push(item);
}

function maybeFlush(): void {
  if (telemetryMode === "enabled" && spanQueue.length + logQueue.length >= FLUSH_THRESHOLD) {
    void flushTelemetry();
  }
}

function pushLog(
  severity: ObservabilityLogLevel,
  body: string,
  attributes: Record<string, string>,
  traceId?: string,
  spanId?: string,
  timestampUnixNs = nowUnixNs(),
  alreadyRedactedAttrs = false,
): void {
  const enriched: Record<string, string> = alreadyRedactedAttrs
    ? { ...attributes }
    : redactAttributes(attributes);
  if (!("session.id" in enriched)) {
    enriched["session.id"] = getSessionId();
  }
  if (!("ui.route" in enriched) && typeof window !== "undefined" && window.location?.pathname) {
    enriched["ui.route"] = redactTelemetryText(window.location.pathname);
  }
  pushBounded(
    logQueue,
    {
      timestamp_unix_ns: timestampUnixNs,
      severity,
      body: redactTelemetryText(body).slice(0, MAX_LOG_BODY_LEN),
      trace_id: traceId ?? null,
      span_id: spanId ?? null,
      attributes: enriched,
    },
    MAX_LOGS,
  );
}

function apiLogSeverity(status: number, method: string, isError: boolean): ObservabilityLogLevel {
  if (isError) return "error";
  if (status >= 400) return "warn";
  const upperMethod = method.toUpperCase();
  if (upperMethod !== "GET" && upperMethod !== "HEAD") return "info";
  return "debug";
}

export interface ApiSpanInput {
  traceId: string;
  spanId: string;
  method: string;
  path: string;
  status: number;
  startUnixNs: number;
  endUnixNs: number;
  errorMessage?: string;
}

export function recordApiSpan(input: ApiSpanInput): void {
  if (telemetryMode === "disabled") return;
  if (input.path.includes("/api/telemetry/ingest") || input.path.includes("/api/events")) {
    return;
  }
  const safePath = redactTelemetryText(input.path);
  const attributes = redactAttributes({
    "http.request.method": input.method,
    "url.path": input.path,
    "http.response.status_code": String(input.status),
  });
  const endUnixNs = Math.max(input.endUnixNs, input.startUnixNs);
  const isError = input.status === 0 || input.status >= 500 || Boolean(input.errorMessage);
  const statusMessage = input.errorMessage
    ? redactTelemetryText(input.errorMessage).slice(0, MAX_STATUS_MSG_LEN)
    : null;
  pushBounded(
    spanQueue,
    {
      trace_id: input.traceId,
      span_id: input.spanId,
      parent_span_id: null,
      name: `${input.method} ${safePath}`,
      kind: "client",
      start_unix_ns: input.startUnixNs,
      end_unix_ns: endUnixNs,
      status_code: isError ? "error" : "ok",
      status_message: statusMessage,
      attributes,
    },
    MAX_SPANS,
  );
  const logBody = input.errorMessage
    ? `${input.method} ${input.path} -> ${input.status} (${input.errorMessage})`
    : `${input.method} ${input.path} -> ${input.status}`;
  pushLog(
    apiLogSeverity(input.status, input.method, isError),
    logBody,
    attributes,
    input.traceId,
    input.spanId,
    endUnixNs,
    true,
  );
  maybeFlush();
}

export function recordNavigationSpan(route: string, section: string): void {
  if (telemetryMode === "disabled") return;
  const ctx = createTraceContext();
  const now = nowUnixNs();
  const safeRoute = redactTelemetryText(route);
  const attributes = redactAttributes({
    "ui.route": route,
    "ui.section": section,
  });
  pushBounded(
    spanQueue,
    {
      trace_id: ctx.traceId,
      span_id: ctx.spanId,
      parent_span_id: null,
      name: `UI navigate ${safeRoute}`,
      kind: "internal",
      start_unix_ns: now,
      end_unix_ns: now,
      status_code: "ok",
      status_message: null,
      attributes,
    },
    MAX_SPANS,
  );
  pushLog("info", `UI navigate ${route}`, attributes, ctx.traceId, ctx.spanId, now, true);
  maybeFlush();
}

export function recordClientLog(
  severity: ObservabilityLogLevel,
  body: string,
  attributes: Record<string, string> = {},
  traceId?: string,
  spanId?: string,
): void {
  if (telemetryMode === "disabled") return;
  pushLog(severity, body, attributes, traceId, spanId);
  maybeFlush();
}

export async function tracedFetch(req: Request, headers: Headers, signal: AbortSignal): Promise<Response> {
  const ctx = createTraceContext();
  if (!headers.has("traceparent")) {
    headers.set("traceparent", ctx.traceparent);
  }
  const path = (() => {
    try {
      return new URL(req.url, "http://localhost").pathname;
    } catch {
      return req.url;
    }
  })();
  const startNs = nowUnixNs();
  try {
    const resp = await fetch(req, {
      credentials: "same-origin",
      headers,
      signal,
    });
    recordApiSpan({
      traceId: ctx.traceId,
      spanId: ctx.spanId,
      method: req.method,
      path,
      status: resp.status,
      startUnixNs: startNs,
      endUnixNs: nowUnixNs(),
    });
    return resp;
  } catch (err) {
    recordApiSpan({
      traceId: ctx.traceId,
      spanId: ctx.spanId,
      method: req.method,
      path,
      status: 0,
      startUnixNs: startNs,
      endUnixNs: nowUnixNs(),
      errorMessage: err instanceof Error ? err.message : String(err),
    });
    throw err;
  }
}

export async function flushTelemetry(overrideBaseUrl?: string): Promise<void> {
  if (telemetryMode !== "enabled" || flushing) return;
  if (spanQueue.length === 0 && logQueue.length === 0) return;

  const base = (overrideBaseUrl ?? telemetryBaseUrl).replace(/\/+$/, "");
  const spans = spanQueue.splice(0, spanQueue.length);
  const logs = logQueue.splice(0, logQueue.length);
  const batch: ClientTelemetryBatch = {
    source: "web",
    ...(telemetryAppVersion ? { app_version: telemetryAppVersion } : {}),
    spans,
    logs,
  };

  flushing = true;
  try {
    const resp = await fetch(`${base}/api/telemetry/ingest`, {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(batch),
      keepalive: true,
    });
    if (resp.status === 401) {
      setTelemetryEnabled(false);
      return;
    }
    if (resp.ok) {
      const data = (await resp.json().catch(() => null)) as { enabled?: boolean } | null;
      if (data && data.enabled === false) {
        setTelemetryEnabled(false);
      }
    }
  } catch {
    // Drop quietly on transient network failure so UI never stalls.
  } finally {
    flushing = false;
  }
}

function formatConsoleArgs(args: unknown[]): string {
  return args
    .map((arg) => {
      if (typeof arg === "string") return arg;
      if (arg instanceof Error) return arg.message || arg.name;
      try {
        return JSON.stringify(arg) ?? String(arg);
      } catch {
        return String(arg);
      }
    })
    .join(" ");
}

export function installGlobalErrorHooks(): void {
  if (hooksInstalled || typeof window === "undefined") return;
  hooksInstalled = true;

  const consoleRateLimiter = new RateLimiter(CONSOLE_MAX_PER_WINDOW, CONSOLE_WINDOW_MS);

  const onWindowError = (event: ErrorEvent): void => {
    if (
      !event.message &&
      event.target &&
      typeof HTMLElement !== "undefined" &&
      event.target instanceof HTMLElement
    ) {
      return;
    }
    const msg = event.message || "Unhandled window error";
    recordClientLog("error", msg, {
      "error.source": event.filename || "window",
      "error.line": String(event.lineno ?? 0),
    });
  };
  window.addEventListener("error", onWindowError);

  const onUnhandledRejection = (event: PromiseRejectionEvent): void => {
    const reason = event.reason instanceof Error ? event.reason.message : String(event.reason);
    recordClientLog("error", `Unhandled promise rejection: ${reason}`, {
      "error.source": "unhandledrejection",
    });
  };
  window.addEventListener("unhandledrejection", onUnhandledRejection);

  const restoreConsole: Array<() => void> = [];
  const interceptConsole = (method: "error" | "warn"): void => {
    const raw = console[method];
    const original = raw.bind(console);
    console[method] = (...args: unknown[]) => {
      original(...args);
      if (inConsoleHook || telemetryMode === "disabled") return;
      inConsoleHook = true;
      try {
        const limit = consoleRateLimiter.take();
        if (limit.droppedBeforeRollover > 0) {
          recordClientLog(
            "warn",
            `Console log rate limit exceeded (dropped ${limit.droppedBeforeRollover} messages in ${CONSOLE_WINDOW_MS / 1000}s)`,
            {
              "log.source": "console.rate_limit",
              "log.dropped": String(limit.droppedBeforeRollover),
            },
          );
        }
        if (!limit.allowed) return;
        recordClientLog(method, formatConsoleArgs(args), { "log.source": `console.${method}` });
      } catch {
        // Never allow telemetry hooks to break or recurse inside console calls.
      } finally {
        inConsoleHook = false;
      }
    };
    restoreConsole.push(() => {
      console[method] = raw;
    });
  };
  interceptConsole("error");
  interceptConsole("warn");

  const stopRuntimeHooks = installRuntimeDiagnosticHooks(
    recordClientLog,
    flushTelemetry,
    redactTelemetryText,
  );

  const onPageHide = (): void => {
    void flushTelemetry();
  };
  window.addEventListener("pagehide", onPageHide);

  flushTimer = setInterval(() => {
    void flushTelemetry();
  }, FLUSH_INTERVAL_MS);
  if (typeof flushTimer === "object" && flushTimer !== null && "unref" in flushTimer) {
    (flushTimer as { unref?: () => void }).unref?.();
  }

  uninstallHooks = () => {
    window.removeEventListener("error", onWindowError);
    window.removeEventListener("unhandledrejection", onUnhandledRejection);
    window.removeEventListener("pagehide", onPageHide);
    for (const restore of restoreConsole) {
      restore();
    }
    stopRuntimeHooks();
    if (flushTimer !== null) {
      clearInterval(flushTimer);
      flushTimer = null;
    }
    hooksInstalled = false;
  };
}

export function uninstallGlobalErrorHooks(): void {
  uninstallHooks?.();
  uninstallHooks = null;
}
