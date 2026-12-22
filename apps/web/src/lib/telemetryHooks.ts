import type { ObservabilityLogLevel } from "@/api/types";

const SESSION_STORAGE_KEY = "open-linklan.telemetry-session";
const SESSION_ID_RE = /^web-[0-9a-f]{12}$/;
export const CONSOLE_MAX_PER_WINDOW = 30;
export const CONSOLE_WINDOW_MS = 10_000;
const LONGTASK_MIN_MS = 250;
const RESOURCE_TAGS = new Set(["IMG", "SCRIPT", "LINK"]);

export type TelemetryLogFn = (s: ObservabilityLogLevel, b: string, a?: Record<string, string>) => void;
export class RateLimiter {
  private windowStartMs: number;
  private count = 0;
  private dropped = 0;

  constructor(
    private readonly maxPerWindow: number,
    private readonly windowMs: number,
    private readonly now: () => number = Date.now,
  ) {
    this.windowStartMs = now();
  }

  take(nowMs = this.now()): { allowed: boolean; droppedBeforeRollover: number } {
    if (nowMs < this.windowStartMs || nowMs - this.windowStartMs >= this.windowMs) {
      const droppedBeforeRollover = this.dropped;
      this.windowStartMs = nowMs;
      this.count = 1;
      this.dropped = 0;
      return { allowed: true, droppedBeforeRollover };
    }
    if (this.count < this.maxPerWindow) {
      this.count += 1;
      return { allowed: true, droppedBeforeRollover: 0 };
    }
    this.dropped += 1;
    return { allowed: false, droppedBeforeRollover: 0 };
  }
}

let cachedSessionId: string | null = null;

export function getSessionId(): string {
  if (cachedSessionId) return cachedSessionId;
  const store = typeof window !== "undefined" ? window.sessionStorage : undefined;
  try {
    const stored = store?.getItem(SESSION_STORAGE_KEY);
    if (stored && SESSION_ID_RE.test(stored)) {
      cachedSessionId = stored;
      return stored;
    }
  } catch {
    // Ignore restricted sessionStorage access.
  }
  const bytes = new Uint8Array(6);
  if (typeof globalThis.crypto?.getRandomValues === "function") globalThis.crypto.getRandomValues(bytes);
  else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  cachedSessionId = `web-${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
  try {
    store?.setItem(SESSION_STORAGE_KEY, cachedSessionId);
  } catch {
    // Ignore restricted sessionStorage writes.
  }
  return cachedSessionId;
}

type NetworkInfo = {
  effectiveType?: string;
  downlink?: number;
  rtt?: number;
  addEventListener?: (type: string, listener: () => void) => void;
  removeEventListener?: (type: string, listener: () => void) => void;
};

const validMs = (v: number | undefined): number | null =>
  typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.round(v) : null;

function emitBootSummary(recordLog: TelemetryLogFn): void {
  const el = typeof document !== "undefined" ? document.documentElement : null;
  const attr = el?.getAttribute?.("data-theme");
  const theme =
    attr === "dark" || attr === "light"
      ? attr
      : !el
        ? "unknown"
        : el.classList?.contains("dark")
          ? "dark"
          : "light";
  const viewport =
    typeof window !== "undefined" && typeof window.innerWidth === "number"
      ? `${window.innerWidth}x${window.innerHeight}`
      : "unknown";
  let navType = "unknown";
  let dclMs: number | null = null;
  let loadMs: number | null = null;
  try {
    const entry = performance?.getEntriesByType?.("navigation")[0] as PerformanceNavigationTiming | undefined;
    navType = entry?.type || "unknown";
    dclMs = validMs(entry?.domContentLoadedEventEnd);
    loadMs = validMs(entry?.loadEventEnd);
  } catch {
    // Ignore missing Navigation Timing APIs.
  }
  const attrs: Record<string, string> = { "log.source": "boot", viewport, theme, "navigation.type": navType };
  if (dclMs !== null) attrs["perf.dom_content_loaded_ms"] = String(dclMs);
  if (loadMs !== null) attrs["perf.load_ms"] = String(loadMs);
  recordLog(
    "info",
    `Boot summary: viewport=${viewport} theme=${theme} nav=${navType} dcl=${dclMs ?? "n/a"}ms load=${loadMs ?? "n/a"}ms`,
    attrs,
  );
}

export function installRuntimeDiagnosticHooks(
  recordLog: TelemetryLogFn,
  flush: () => void | Promise<void>,
  redact: (value: string) => string = (value) => value,
): () => void {
  if (typeof window === "undefined") return () => {};
  const cleanups: Array<() => void> = [];
  let disposed = false;
  const listen = <T extends EventTarget>(t: T, type: string, fn: (ev: Event) => void, capture = false) => {
    t.addEventListener(type, fn, capture);
    cleanups.push(() => t.removeEventListener(type, fn, capture));
  };

  listen(
    window,
    "error",
    (event) => {
      if (typeof HTMLElement === "undefined" || !(event.target instanceof HTMLElement)) return;
      const tag = event.target.tagName.toUpperCase();
      if (!RESOURCE_TAGS.has(tag)) return;
      const el = event.target as HTMLElement & { src?: string; href?: string };
      const url = redact(el.getAttribute?.("src") || el.getAttribute?.("href") || el.src || el.href || "");
      recordLog("warn", `Resource load failed: ${tag}${url ? ` ${url}` : ""}`, {
        "log.source": "resource.error",
        "resource.tag": tag,
        "resource.url": url,
      });
    },
    true,
  );
  const net = (t: string, s: ObservabilityLogLevel, v: string) =>
    listen(window, t, () =>
      recordLog(s, `Browser network ${t}`, { "log.source": "network", "network.online": v }),
    );
  net("online", "info", "true");
  net("offline", "warn", "false");

  const conn =
    typeof navigator !== "undefined" ? (navigator as { connection?: NetworkInfo }).connection : undefined;
  if (conn?.addEventListener) {
    listen(conn as unknown as EventTarget, "change", () => {
      const a: Record<string, string> = { "log.source": "network.connection" };
      if (typeof conn.effectiveType === "string") a.effectiveType = conn.effectiveType;
      if (typeof conn.downlink === "number") a.downlink = String(conn.downlink);
      if (typeof conn.rtt === "number") a.rtt = String(conn.rtt);
      recordLog("debug", `Connection change (${a.effectiveType ?? "unknown"})`, a);
    });
  }
  if (typeof document !== "undefined") {
    listen(document, "visibilitychange", () => {
      const s = document.visibilityState;
      recordLog("debug", `Visibility: ${s}`, { "log.source": "lifecycle", "document.visibility_state": s });
      if (s === "hidden") void flush();
    });
  }
  listen(window, "pageshow", (ev) => {
    if (!(ev as { persisted?: boolean }).persisted) return;
    recordLog("debug", "Page restored from bfcache", { "log.source": "lifecycle", "page.persisted": "true" });
  });
  listen(window, "securitypolicyviolation", (event) => {
    const ev = event as { effectiveDirective?: string; violatedDirective?: string; blockedURI?: string };
    const dir = ev.effectiveDirective || ev.violatedDirective || "unknown";
    recordLog("warn", `CSP violation: ${dir}`, {
      "log.source": "csp",
      "csp.directive": dir,
      "csp.blocked_uri": redact(ev.blockedURI || ""),
    });
  });

  if (typeof PerformanceObserver === "function") {
    const limiter = new RateLimiter(5, 60_000);
    try {
      const observer = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          if (entry.duration < LONGTASK_MIN_MS) continue;
          const limit = limiter.take();
          if (!limit.allowed) continue;
          const ms = String(Math.round(entry.duration));
          const a: Record<string, string> = {
            "log.source": "longtask",
            "perf.duration_ms": ms,
            "perf.entry_name": entry.name || "self",
          };
          if (limit.droppedBeforeRollover > 0) a["perf.dropped"] = String(limit.droppedBeforeRollover);
          recordLog("warn", `Long task detected: ${ms}ms`, a);
        }
      });
      observer.observe({ type: "longtask", buffered: true });
      cleanups.push(() => observer.disconnect());
    } catch {
      // Ignore environments without longtask support.
    }
  }

  let bootLogged = false;
  const logBootOnce = () => {
    if (disposed || bootLogged) return;
    bootLogged = true;
    emitBootSummary(recordLog);
  };
  if (typeof document !== "undefined" && document.readyState !== "complete")
    listen(window, "load", logBootOnce);
  else queueMicrotask(logBootOnce);

  return () => {
    disposed = true;
    for (const cleanup of cleanups) cleanup();
  };
}
