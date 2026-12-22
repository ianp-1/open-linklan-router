import type { QueryClient } from "@tanstack/react-query";
import type { BootstrapSnapshot } from "@/api/types";

export const BOOTSTRAP_CACHE_KEY = "open-linklan.bootstrap.v1";
export const BOOTSTRAP_MAX_AGE_MS = 10 * 60_000;
export const MAX_PERSISTED_HISTORY_SAMPLES = 30;
const INLINE_BOOTSTRAP_ID = "__LINKLAN_BOOTSTRAP__";
const INLINE_AUTH_META_SELECTOR = 'meta[name="linklan-auth"]';

interface PersistedBootstrapEnvelope {
  savedAt: number;
  data: BootstrapSnapshot;
}

function pickNonSecretBootstrap(data: BootstrapSnapshot): BootstrapSnapshot {
  return {
    status: data.status,
    history: data.history,
    clients: data.clients,
    charging: data.charging,
    thermals: data.thermals,
    ota: data.ota,
    lcd: data.lcd,
    observability: data.observability,
  };
}

function pickPersistedBootstrap(data: BootstrapSnapshot): BootstrapSnapshot {
  const base = pickNonSecretBootstrap(data);
  if (base.history.samples.length <= MAX_PERSISTED_HISTORY_SAMPLES) {
    return base;
  }
  return {
    ...base,
    history: {
      ...base.history,
      samples: base.history.samples.slice(-MAX_PERSISTED_HISTORY_SAMPLES),
    },
  };
}

function isValidBootstrap(value: unknown): value is BootstrapSnapshot {
  if (!value || typeof value !== "object") return false;
  const v = value as Record<string, unknown>;
  return Boolean(
    v.status &&
      typeof v.status === "object" &&
      v.history &&
      v.clients &&
      v.charging &&
      v.thermals &&
      v.ota &&
      v.lcd &&
      v.observability,
  );
}

export function applyBootstrapToCache(
  queryClient: QueryClient,
  data: BootstrapSnapshot,
  updatedAt?: number,
): void {
  const opts = updatedAt !== undefined ? { updatedAt } : undefined;
  queryClient.setQueryData(["status"], data.status, opts);
  queryClient.setQueryData(["telemetry-history"], data.history, opts);
  queryClient.setQueryData(["clients"], data.clients, opts);
  queryClient.setQueryData(["power-charging"], data.charging, opts);
  queryClient.setQueryData(["power-thermals"], data.thermals, opts);
  queryClient.setQueryData(["ota-status"], data.ota, opts);
  queryClient.setQueryData(["lcd-settings"], data.lcd, opts);
  queryClient.setQueryData(["observability-settings"], data.observability, opts);
}

export function persistBootstrapCache(data: BootstrapSnapshot, nowMs = Date.now()): void {
  if (typeof window === "undefined") return;
  try {
    const payload: PersistedBootstrapEnvelope = {
      savedAt: nowMs,
      data: pickPersistedBootstrap(data),
    };
    window.localStorage.setItem(BOOTSTRAP_CACHE_KEY, JSON.stringify(payload));
  } catch {
    // Ignore storage quota or privacy-mode errors.
  }
}

export function consumeInlineAuthMeta(): "login" | "setup" | null {
  if (typeof document === "undefined") return null;
  const meta = document.querySelector(INLINE_AUTH_META_SELECTOR);
  if (!meta) return null;
  const content = meta.getAttribute("content");
  meta.remove();
  return content === "login" || content === "setup" ? content : null;
}

export function consumeInlineBootstrap(queryClient: QueryClient, nowMs = Date.now()): boolean {
  if (typeof document === "undefined") return false;
  const el = document.getElementById(INLINE_BOOTSTRAP_ID);
  if (!el) return false;
  const raw = el.textContent ?? "";
  el.remove();
  if (!raw) return false;
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!isValidBootstrap(parsed)) return false;
    queryClient.setQueryData(["bootstrap"], parsed, { updatedAt: nowMs });
    applyBootstrapToCache(queryClient, parsed, nowMs);
    persistBootstrapCache(parsed, nowMs);
    return true;
  } catch {
    return false;
  }
}

export function hydrateBootstrapCache(queryClient: QueryClient, nowMs = Date.now()): boolean {
  if (typeof window === "undefined") return false;
  try {
    const raw = window.localStorage.getItem(BOOTSTRAP_CACHE_KEY);
    if (!raw) return false;
    const parsed = JSON.parse(raw) as Partial<PersistedBootstrapEnvelope>;
    if (
      typeof parsed.savedAt !== "number" ||
      !Number.isFinite(parsed.savedAt) ||
      nowMs - parsed.savedAt > BOOTSTRAP_MAX_AGE_MS ||
      parsed.savedAt > nowMs + 60_000 ||
      !isValidBootstrap(parsed.data)
    ) {
      window.localStorage.removeItem(BOOTSTRAP_CACHE_KEY);
      return false;
    }
    applyBootstrapToCache(queryClient, pickNonSecretBootstrap(parsed.data), 0);
    return true;
  } catch {
    return false;
  }
}

export function clearPersistedCache(): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.removeItem(BOOTSTRAP_CACHE_KEY);
  } catch {
    // Ignore storage access errors.
  }
}
