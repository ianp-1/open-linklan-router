import type { WebPushSubscribeRequest } from "@/api/types";

export type WebPushSupportState = "supported" | "ios_install_required" | "insecure_context" | "unsupported";

export interface WebPushEnv {
  isSecureContext?: boolean;
  hasServiceWorker?: boolean;
  hasPushManager?: boolean;
  hasNotification?: boolean;
  userAgent?: string;
  platform?: string;
  maxTouchPoints?: number;
  isStandalone?: boolean;
}

export type SubscribeBrowserResult =
  { ok: true; payload: WebPushSubscribeRequest } | { ok: false; reason: string };

export interface UnsubscribeBrowserResult {
  unsubscribed: boolean;
  endpoint: string | null;
}

const SW_URL = "/sw.js";
const SW_SCOPE = "/";
const LOCAL_SUB_ID_KEY = "open-linklan.webpush.sub-id";

function readBrowserEnv(overrides?: WebPushEnv): Required<WebPushEnv> {
  const win = typeof window !== "undefined" ? window : undefined;
  const nav = typeof navigator !== "undefined" ? navigator : undefined;
  const standaloneNav = nav as (Navigator & { standalone?: boolean }) | undefined;

  const isSecureContext = overrides?.isSecureContext ?? Boolean(win?.isSecureContext);
  const hasServiceWorker = overrides?.hasServiceWorker ?? Boolean(nav && "serviceWorker" in nav);
  const hasPushManager = overrides?.hasPushManager ?? Boolean(win && "PushManager" in win);
  const hasNotification = overrides?.hasNotification ?? typeof Notification !== "undefined";
  const userAgent = overrides?.userAgent ?? nav?.userAgent ?? "";
  const platform = overrides?.platform ?? nav?.platform ?? "";
  const maxTouchPoints = overrides?.maxTouchPoints ?? nav?.maxTouchPoints ?? 0;
  const isStandalone =
    overrides?.isStandalone ??
    Boolean(standaloneNav?.standalone || win?.matchMedia?.("(display-mode: standalone)").matches);

  return {
    isSecureContext,
    hasServiceWorker,
    hasPushManager,
    hasNotification,
    userAgent,
    platform,
    maxTouchPoints,
    isStandalone,
  };
}

function isIosDevice(env: Pick<Required<WebPushEnv>, "userAgent" | "platform" | "maxTouchPoints">): boolean {
  if (/iP(?:hone|ad|od)/i.test(env.userAgent)) return true;
  return env.platform === "MacIntel" && env.maxTouchPoints > 1;
}

export function detectWebPushSupport(overrides?: WebPushEnv): WebPushSupportState {
  const env = readBrowserEnv(overrides);
  if (!env.isSecureContext) {
    return "insecure_context";
  }
  if (isIosDevice(env) && !env.isStandalone && (!env.hasPushManager || !env.hasNotification)) {
    return "ios_install_required";
  }
  if (env.hasServiceWorker && env.hasPushManager && env.hasNotification) {
    return "supported";
  }
  return "unsupported";
}

export function urlBase64ToUint8Array(base64String: string): Uint8Array<ArrayBuffer> {
  const trimmed = base64String.trim();
  const padding = "=".repeat((4 - (trimmed.length % 4)) % 4);
  const base64 = (trimmed + padding).replace(/-/g, "+").replace(/_/g, "/");
  const raw = atob(base64);
  const buffer = new ArrayBuffer(raw.length);
  const output = new Uint8Array(buffer);
  for (let i = 0; i < raw.length; i += 1) {
    output[i] = raw.charCodeAt(i);
  }
  return output;
}

export function arrayBufferToBase64Url(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  for (let i = 0; i < bytes.byteLength; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function extractSubscriptionPayload(sub: PushSubscription, label?: string): WebPushSubscribeRequest {
  const dhBuf = sub.getKey("p256dh");
  const saltBuf = sub.getKey("auth");
  if (!dhBuf || !saltBuf || dhBuf.byteLength === 0 || saltBuf.byteLength === 0) {
    throw new Error("Push subscription is missing encryption keys.");
  }
  const cleanLabel = label?.trim();
  return {
    endpoint: sub.endpoint,
    keys: {
      p256dh: arrayBufferToBase64Url(dhBuf),
      auth: arrayBufferToBase64Url(saltBuf),
    },
    ...(cleanLabel ? { label: cleanLabel } : {}),
  };
}

export function defaultBrowserLabel(userAgent?: string): string {
  const ua = userAgent ?? (typeof navigator !== "undefined" ? navigator.userAgent : "");
  const browser = /Edg\//i.test(ua)
    ? "Edge"
    : /Firefox\//i.test(ua)
      ? "Firefox"
      : /Chrome\/|CriOS\//i.test(ua)
        ? "Chrome"
        : /Safari\//i.test(ua)
          ? "Safari"
          : "Browser";
  const os = /iP(?:hone|ad|od)/i.test(ua)
    ? "iOS"
    : /Android/i.test(ua)
      ? "Android"
      : /Mac OS X/i.test(ua)
        ? "macOS"
        : /Windows/i.test(ua)
          ? "Windows"
          : /Linux/i.test(ua)
            ? "Linux"
            : "";
  return os ? `${browser} on ${os}` : browser;
}

export function saveLocalSubscriptionId(id: string | null): void {
  if (typeof window === "undefined") return;
  try {
    if (id) {
      window.localStorage.setItem(LOCAL_SUB_ID_KEY, id);
    } else {
      window.localStorage.removeItem(LOCAL_SUB_ID_KEY);
    }
  } catch {
    // Ignore storage access restrictions
  }
}

export function readLocalSubscriptionId(): string | null {
  if (typeof window === "undefined") return null;
  try {
    return window.localStorage.getItem(LOCAL_SUB_ID_KEY);
  } catch {
    return null;
  }
}

export async function getCurrentPushEndpoint(): Promise<string | null> {
  if (detectWebPushSupport() !== "supported") return null;
  try {
    const reg = await navigator.serviceWorker.getRegistration(SW_SCOPE);
    if (!reg?.pushManager) return null;
    const sub = await reg.pushManager.getSubscription();
    return sub?.endpoint ?? null;
  } catch {
    return null;
  }
}

export async function subscribeThisBrowser(
  vapidPublicKey: string,
  label?: string,
): Promise<SubscribeBrowserResult> {
  const support = detectWebPushSupport();
  if (support === "insecure_context") {
    return { ok: false, reason: "HTTPS is required to register Web Push in this browser." };
  }
  if (support === "ios_install_required") {
    return { ok: false, reason: "Add open-linklan to your iOS Home Screen before enabling Web Push." };
  }
  if (support !== "supported") {
    return { ok: false, reason: "This browser does not support Web Push notifications." };
  }
  if (!vapidPublicKey.trim()) {
    return { ok: false, reason: "Router VAPID public key is unavailable." };
  }

  try {
    const permission =
      Notification.permission === "default"
        ? await Notification.requestPermission()
        : Notification.permission;
    if (permission !== "granted") {
      return { ok: false, reason: "Notification permission was not granted in this browser." };
    }

    const reg = await navigator.serviceWorker.register(SW_URL, { scope: SW_SCOPE });
    const readyReg = (await navigator.serviceWorker.ready) ?? reg;
    let sub = await readyReg.pushManager.getSubscription();
    if (!sub) {
      sub = await readyReg.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: urlBase64ToUint8Array(vapidPublicKey),
      });
    }
    const payload = extractSubscriptionPayload(sub, label?.trim() || defaultBrowserLabel());
    return { ok: true, payload };
  } catch (err) {
    const message = err instanceof Error ? err.message : "Failed to subscribe this browser.";
    return { ok: false, reason: message };
  }
}

export async function unsubscribeThisBrowser(): Promise<UnsubscribeBrowserResult> {
  if (detectWebPushSupport() !== "supported") {
    return { unsubscribed: false, endpoint: null };
  }
  try {
    const reg = await navigator.serviceWorker.getRegistration(SW_SCOPE);
    const sub = await reg?.pushManager?.getSubscription();
    if (!sub) {
      return { unsubscribed: false, endpoint: null };
    }
    const endpoint = sub.endpoint;
    const unsubscribed = await sub.unsubscribe();
    return { unsubscribed, endpoint };
  } catch {
    return { unsubscribed: false, endpoint: null };
  }
}
