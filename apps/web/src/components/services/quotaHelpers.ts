import type { components } from "@/api/schema";

type CellularQuota = components["schemas"]["CellularQuota"];
type TrafficQuotaUpdateRequest = components["schemas"]["TrafficQuotaUpdateRequest"];

export type QuotaUnit = "GB" | "MB";

export const BYTES_PER_MB = 1024 * 1024;
export const BYTES_PER_GB = 1024 * 1024 * 1024;

export interface QuotaLimitDraft {
  value: string;
  unit: QuotaUnit;
}

export function bytesToQuotaDraft(bytes: number | null): QuotaLimitDraft {
  if (bytes === null || !Number.isFinite(bytes) || bytes <= 0) {
    return { value: "", unit: "GB" };
  }
  if (bytes >= BYTES_PER_GB && bytes % BYTES_PER_MB === 0) {
    const gb = bytes / BYTES_PER_GB;
    return { value: Number.isInteger(gb) ? String(gb) : gb.toFixed(2).replace(/\.?0+$/, ""), unit: "GB" };
  }
  const mb = bytes / BYTES_PER_MB;
  return { value: Number.isInteger(mb) ? String(mb) : mb.toFixed(1).replace(/\.0$/, ""), unit: "MB" };
}

export function quotaDraftToBytes(
  draft: QuotaLimitDraft,
  label: string,
): { ok: true; value: number | null } | { ok: false; error: string } {
  const trimmed = draft.value.trim();
  if (!trimmed) return { ok: true, value: null };
  if (!/^\d+(?:\.\d{1,3})?$/.test(trimmed)) {
    return { ok: false, error: `${label} must be a positive number or blank for unlimited.` };
  }
  const num = Number(trimmed);
  if (!Number.isFinite(num) || num <= 0) {
    return { ok: false, error: `${label} must be greater than 0, or blank for unlimited.` };
  }
  const factor = draft.unit === "GB" ? BYTES_PER_GB : BYTES_PER_MB;
  return { ok: true, value: Math.round(num * factor) };
}

export function validateQuotaForm(input: {
  daily: QuotaLimitDraft;
  monthly: QuotaLimitDraft;
  billingDay: string;
  enforceCap: boolean;
}): { ok: true; value: TrafficQuotaUpdateRequest } | { ok: false; error: string } {
  const daily = quotaDraftToBytes(input.daily, "Daily limit");
  if (!daily.ok) return daily;
  const monthly = quotaDraftToBytes(input.monthly, "Monthly limit");
  if (!monthly.ok) return monthly;

  const dayRaw = input.billingDay.trim();
  if (!/^\d+$/.test(dayRaw)) {
    return { ok: false, error: "Billing day must be an integer between 1 and 28." };
  }
  const billingDay = Number(dayRaw);
  if (!Number.isInteger(billingDay) || billingDay < 1 || billingDay > 28) {
    return { ok: false, error: "Billing day must be between 1 and 28." };
  }

  return {
    ok: true,
    value: {
      daily_limit_bytes: daily.value,
      monthly_limit_bytes: monthly.value,
      billing_day: billingDay,
      enforce_cap: input.enforceCap,
    },
  };
}

export function quotaToFormState(quota: CellularQuota) {
  return {
    daily: bytesToQuotaDraft(quota.daily_limit_bytes),
    monthly: bytesToQuotaDraft(quota.monthly_limit_bytes),
    billingDay: String(Math.min(28, Math.max(1, quota.billing_day))),
    enforceCap: Boolean(quota.enforce_cap),
  };
}
