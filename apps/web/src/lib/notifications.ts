import { useSyncExternalStore } from "react";
import type { RouterAlertEvent, RouterAlertKind, SseSmsReceivedData } from "@/api/types";

export const MAX_IN_APP_NOTIFICATIONS = 32;

export type NotificationSeverity = "info" | "warn" | "critical";

export interface RouterAlertNotificationItem {
  type: "router_alert";
  id: string;
  alertId: string;
  kind: RouterAlertKind;
  severity: NotificationSeverity;
  title: string;
  body: string;
  timestamp: string;
  read: boolean;
  route: "/services/automation";
  dispatchedSinks: string[];
}

export interface SmsNotificationItem {
  type: "sms";
  id: string;
  messageId: string;
  threadId: string;
  address: string;
  severity: NotificationSeverity;
  title: string;
  body: string;
  otpCode: string | null;
  timestamp: string;
  read: boolean;
  route: "/internet/sms";
}

export type InAppNotificationItem = RouterAlertNotificationItem | SmsNotificationItem;

export interface NotificationStoreSnapshot {
  items: readonly InAppNotificationItem[];
  unreadCount: number;
}

const listeners = new Set<() => void>();

let snapshot: NotificationStoreSnapshot = {
  items: [],
  unreadCount: 0,
};

function emit(): void {
  for (const listener of listeners) {
    listener();
  }
}

function setItems(nextItems: InAppNotificationItem[]): void {
  const capped = nextItems.slice(0, MAX_IN_APP_NOTIFICATIONS);
  let unreadCount = 0;
  for (const item of capped) {
    if (!item.read) unreadCount += 1;
  }
  snapshot = { items: capped, unreadCount };
  emit();
}

function toAlertItem(alert: RouterAlertEvent, read: boolean): RouterAlertNotificationItem {
  return {
    type: "router_alert",
    id: `alert:${alert.id}`,
    alertId: alert.id,
    kind: alert.kind,
    severity: alert.severity,
    title: alert.title,
    body: alert.message,
    timestamp: alert.timestamp,
    read,
    route: "/services/automation",
    dispatchedSinks: alert.dispatched_sinks,
  };
}

export function subscribeNotifications(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getNotificationSnapshot(): NotificationStoreSnapshot {
  return snapshot;
}

export function useNotifications(): NotificationStoreSnapshot {
  return useSyncExternalStore(subscribeNotifications, getNotificationSnapshot, getNotificationSnapshot);
}

export function pushRouterAlert(alert: RouterAlertEvent): boolean {
  const itemId = `alert:${alert.id}`;
  if (snapshot.items.some((item) => item.id === itemId)) {
    return false;
  }
  setItems([toAlertItem(alert, false), ...snapshot.items]);
  return true;
}

export function pushSmsNotification(data: SseSmsReceivedData): boolean {
  const msg = data.message;
  const itemId = `sms:${msg.id}`;
  if (snapshot.items.some((item) => item.id === itemId)) {
    return false;
  }
  const otpCode = data.otp_code ?? msg.otp_code ?? null;
  const item: SmsNotificationItem = {
    type: "sms",
    id: itemId,
    messageId: msg.id,
    threadId: msg.thread_id,
    address: msg.address,
    severity: otpCode || msg.is_flash ? "warn" : "info",
    title: otpCode ? `OTP ${otpCode} from ${msg.address}` : `SMS from ${msg.address}`,
    body: msg.body,
    otpCode,
    timestamp: msg.timestamp || data.timestamp,
    read: false,
    route: "/internet/sms",
  };
  setItems([item, ...snapshot.items]);
  return true;
}

export function seedRecentAlerts(alerts: readonly RouterAlertEvent[]): void {
  if (alerts.length === 0) return;
  const existingIds = new Set(snapshot.items.map((item) => item.id));
  const additions: InAppNotificationItem[] = [];
  for (const alert of alerts) {
    const id = `alert:${alert.id}`;
    if (!existingIds.has(id)) {
      existingIds.add(id);
      additions.push(toAlertItem(alert, true));
    }
  }
  if (additions.length === 0) return;
  const merged = [...snapshot.items, ...additions].sort((a, b) => {
    const aMs = Date.parse(a.timestamp);
    const bMs = Date.parse(b.timestamp);
    if (Number.isFinite(aMs) && Number.isFinite(bMs) && aMs !== bMs) {
      return bMs - aMs;
    }
    return b.timestamp.localeCompare(a.timestamp);
  });
  setItems(merged);
}

export function markNotificationRead(id: string): void {
  let changed = false;
  const next = snapshot.items.map((item) => {
    if (item.id === id && !item.read) {
      changed = true;
      return { ...item, read: true };
    }
    return item;
  });
  if (changed) {
    setItems(next);
  }
}

export function markAllRead(): void {
  if (snapshot.unreadCount === 0) return;
  setItems(snapshot.items.map((item) => (item.read ? item : { ...item, read: true })));
}

export function clearAll(): void {
  if (snapshot.items.length === 0) return;
  setItems([]);
}

export function resetNotificationStore(): void {
  snapshot = { items: [], unreadCount: 0 };
  emit();
}
