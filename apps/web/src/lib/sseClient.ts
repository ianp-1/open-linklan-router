import type { SseEvent } from "@/api/types";
import { parseSseEventJson, STALE_WATCHDOG_MS } from "@/lib/sse";
import { recordClientLog } from "@/lib/telemetry";

const WATCHDOG_TICK_MS = 1000;
const RECONNECT_BASE_MS = 3000;
const RECONNECT_STEP_MS = 2000;
const RECONNECT_MAX_MS = 10_000;

export type SseConnectionStatus = "connecting" | "live" | "stale" | "offline";

export interface SseClientOptions {
  enabled: boolean;
  esimDownloadActive: boolean;
  onEvent: (event: SseEvent) => void;
  onStatusChange: (status: SseConnectionStatus) => void;
  onResumeRefresh?: () => void;
  onUnauthorized?: () => void;
}

const SSE_EVENT_TYPES: readonly SseEvent["type"][] = [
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
];

export class SseClient {
  private es: EventSource | null = null;
  private lastFrameAt = Date.now();
  private status: SseConnectionStatus = "connecting";
  private watchdogTimer: ReturnType<typeof setInterval> | null = null;
  private pausedByVisibility = false;
  private reconnectAttempts = 0;
  private nextReconnectAt = 0;
  private authProbeInFlight = false;
  private disposed = false;

  constructor(private options: SseClientOptions) {}

  start(): void {
    const hidden = typeof document !== "undefined" && document.visibilityState === "hidden";
    this.pausedByVisibility = hidden && !this.options.esimDownloadActive;
    this.open();
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", this.handleVisibility);
    }
    this.watchdogTimer = setInterval(() => this.tick(), WATCHDOG_TICK_MS);
  }

  updateOptions(next: SseClientOptions): void {
    const wasActive = this.isActive();
    this.options = next;
    const hidden = typeof document !== "undefined" && document.visibilityState === "hidden";
    this.pausedByVisibility = hidden && !next.esimDownloadActive;
    if (!this.isActive()) {
      this.close();
      if (!next.enabled) this.setStatus("connecting");
      return;
    }
    if (!wasActive) {
      this.resetBackoff();
      this.open();
    }
  }

  reconnect(): void {
    if (!this.isActive()) return;
    this.resetBackoff();
    this.close();
    this.open();
  }

  dispose(): void {
    this.disposed = true;
    this.close();
    if (this.watchdogTimer) clearInterval(this.watchdogTimer);
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", this.handleVisibility);
    }
  }

  private isActive(): boolean {
    return !this.disposed && this.options.enabled && !this.pausedByVisibility;
  }

  private resetBackoff(): void {
    this.lastFrameAt = Date.now();
    this.reconnectAttempts = 0;
    this.nextReconnectAt = 0;
  }

  private scheduleReconnect(now: number): void {
    const delay = Math.min(RECONNECT_MAX_MS, RECONNECT_BASE_MS + this.reconnectAttempts * RECONNECT_STEP_MS);
    this.reconnectAttempts = Math.min(this.reconnectAttempts + 1, 10);
    this.nextReconnectAt = now + delay;
  }

  private setStatus(next: SseConnectionStatus): void {
    if (this.status === next) return;
    const prev = this.status;
    this.status = next;
    this.options.onStatusChange(next);
    if (next === "live" && (prev === "stale" || prev === "offline")) {
      this.options.onResumeRefresh?.();
    }
  }

  private handleVisibility = (): void => {
    if (typeof document === "undefined") return;
    if (document.visibilityState === "hidden") {
      if (!this.options.esimDownloadActive) {
        this.pausedByVisibility = true;
        this.close();
      }
      return;
    }
    if (this.pausedByVisibility) {
      this.pausedByVisibility = false;
      this.resetBackoff();
      this.options.onResumeRefresh?.();
      this.open();
    }
  };

  private tick(): void {
    if (!this.isActive()) return;
    const now = Date.now();
    if (now - this.lastFrameAt > STALE_WATCHDOG_MS) {
      if (this.status === "live" || this.status === "connecting") this.setStatus("stale");
      if (now >= this.nextReconnectAt) {
        this.scheduleReconnect(now);
        this.close();
        this.open();
      }
    } else if (!this.es && now >= this.nextReconnectAt) {
      this.scheduleReconnect(now);
      this.open();
    }
  }

  private async probeAuthOnClose(): Promise<void> {
    if (this.authProbeInFlight || this.disposed || typeof fetch === "undefined") return;
    this.authProbeInFlight = true;
    try {
      const resp = await fetch("/api/health", { credentials: "same-origin" });
      if (!this.disposed && resp.status === 401) {
        recordClientLog("warn", "SSE auth probe returned 401", { "sse.auth_required": "true" });
        this.options.onUnauthorized?.();
      }
    } catch {
      // Ignore transient offline probe errors
    } finally {
      this.authProbeInFlight = false;
    }
  }

  private open(): void {
    if (!this.isActive() || this.es || typeof EventSource === "undefined") return;
    const es = new EventSource("/api/events", { withCredentials: true });
    this.es = es;

    es.onopen = () => {
      if (this.es !== es) return;
      this.lastFrameAt = Date.now();
      recordClientLog("info", "SSE EventSource opened", { "sse.status": this.status });
      if (this.status === "connecting") this.setStatus("live");
    };

    const handleFrame = (ev: MessageEvent<string>) => {
      if (this.es !== es) return;
      const parsed = parseSseEventJson(ev.data);
      if (!parsed) return;
      this.resetBackoff();
      this.setStatus("live");
      this.options.onEvent(parsed);
    };

    es.onmessage = handleFrame;
    for (const typeName of SSE_EVENT_TYPES) {
      es.addEventListener(typeName, handleFrame as EventListener);
    }

    es.onerror = () => {
      if (this.es !== es) return;
      if (es.readyState === EventSource.CLOSED) {
        recordClientLog("warn", "SSE EventSource closed", { "sse.ready_state": "closed" });
        this.close();
        this.setStatus("offline");
        this.scheduleReconnect(Date.now());
        void this.probeAuthOnClose();
      } else if (Date.now() - this.lastFrameAt > STALE_WATCHDOG_MS) {
        if (this.status !== "stale") {
          recordClientLog("warn", "SSE EventSource stale", { "sse.ready_state": String(es.readyState) });
        }
        this.setStatus("stale");
      }
    };
  }

  private close(): void {
    if (this.es) {
      this.es.close();
      this.es = null;
    }
  }
}
