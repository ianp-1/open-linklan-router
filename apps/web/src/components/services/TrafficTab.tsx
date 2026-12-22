import { useQuery } from "@tanstack/react-query";
import { RotateCcw, Save } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { components } from "@/api/schema";
import type { ConfirmPrompt } from "@/api/types";
import ConfirmDialog from "@/components/ConfirmDialog";
import { Field, FormError, SwitchRow, TextField } from "@/components/form-primitives";
import { DataplaneCard } from "@/components/services/DataplaneCard";
import { type QuotaUnit, quotaToFormState, validateQuotaForm } from "@/components/services/quotaHelpers";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes } from "@/lib/format";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";

type TrafficResetScope = components["schemas"]["TrafficResetScope"];

const RESET_ACTIONS: ReadonlyArray<{
  scope: TrafficResetScope;
  title: string;
  label: string;
  danger?: boolean;
}> = [
  { scope: "daily", title: "Daily Counter", label: "Reset Daily" },
  { scope: "monthly", title: "Monthly Counter", label: "Reset Monthly" },
  { scope: "all", title: "All Counters", label: "Reset All", danger: true },
];

function QuotaMeter({ label, used, limit }: { label: string; used: number; limit: number | null }) {
  const pct = limit && limit > 0 ? Math.min(100, (used / limit) * 100) : null;
  const barTone =
    pct !== null && pct >= 90 ? "bg-status-bad" : pct !== null && pct >= 75 ? "bg-status-warn" : "bg-primary";
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
        <span className="font-medium text-foreground">{label}</span>
        <span className="text-muted-foreground tabular-nums">
          {formatBytes(used)}
          {limit !== null
            ? ` / ${formatBytes(limit)}${pct !== null ? ` (${pct.toFixed(0)}%)` : ""}`
            : " · Unlimited"}
        </span>
      </div>
      {pct !== null && (
        <div
          role="progressbar"
          aria-label={label}
          aria-valuenow={Math.round(pct)}
          aria-valuemin={0}
          aria-valuemax={100}
          className="h-2.5 w-full overflow-hidden rounded-full bg-muted"
        >
          <div
            className={`h-full w-full origin-left rounded-full transition-transform duration-200 ease-out ${barTone}`}
            style={{ transform: `scaleX(${pct / 100})` }}
          />
        </div>
      )}
    </div>
  );
}

function QuotaLimitInput({
  id,
  label,
  hint,
  unitAria,
  value,
  unit,
  onValueChange,
  onUnitChange,
}: {
  id: string;
  label: string;
  hint: string;
  unitAria: string;
  value: string;
  unit: QuotaUnit;
  onValueChange: (v: string) => void;
  onUnitChange: (u: QuotaUnit) => void;
}) {
  return (
    <Field id={id} label={label} hint={hint}>
      <div className="flex gap-2">
        <Input
          id={id}
          inputMode="decimal"
          value={value}
          onChange={(e) => onValueChange(e.target.value)}
          placeholder="Unlimited"
          className="min-w-0 flex-1 tabular-nums"
        />
        <div className="w-20 shrink-0">
          <Select
            aria-label={unitAria}
            value={unit}
            onChange={(e) => onUnitChange(e.target.value as QuotaUnit)}
          >
            <option value="GB">GB</option>
            <option value="MB">MB</option>
          </Select>
        </div>
      </div>
    </Field>
  );
}

export function TrafficTab({ onToast = () => {} }: { onToast?: (msg: string) => void }) {
  const trafficQuery = useQuery({
    queryKey: ["traffic"],
    queryFn: routerApi.getTraffic,
    refetchInterval: 5000,
  });
  const data = trafficQuery.data;
  const quota = data?.cellular_quota;
  const interfaces = data?.interfaces ?? [];

  const [form, setForm] = useState({
    dailyValue: "",
    dailyUnit: "GB" as QuotaUnit,
    monthlyValue: "",
    monthlyUnit: "GB" as QuotaUnit,
    billingDay: "1",
    enforceCap: false,
  });
  const [formDirty, setFormDirty] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [confirmPrompt, setConfirmPrompt] = useState<ConfirmPrompt | null>(null);

  useEffect(() => {
    if (!quota || formDirty) return;
    const next = quotaToFormState(quota);
    setForm({
      dailyValue: next.daily.value,
      dailyUnit: next.daily.unit,
      monthlyValue: next.monthly.value,
      monthlyUnit: next.monthly.unit,
      billingDay: next.billingDay,
      enforceCap: next.enforceCap,
    });
  }, [quota, formDirty]);

  const patchForm = <K extends keyof typeof form>(key: K, val: (typeof form)[K]) => {
    setForm((prev) => ({ ...prev, [key]: val }));
    setFormDirty(true);
  };

  const saveQuotaMut = useApiMutation({
    mutationFn: routerApi.updateTrafficQuota,
    cacheKey: ["traffic"],
    onSuccess: (updated) => {
      const next = quotaToFormState(updated.cellular_quota);
      setForm({
        dailyValue: next.daily.value,
        dailyUnit: next.daily.unit,
        monthlyValue: next.monthly.value,
        monthlyUnit: next.monthly.unit,
        billingDay: next.billingDay,
        enforceCap: next.enforceCap,
      });
      setFormDirty(false);
      setFormError(null);
      onToast("Cellular data quota updated.");
    },
    onToast,
    errorFallback: "Failed to save data quota settings.",
  });

  const resetMut = useApiMutation({
    mutationFn: (scope: TrafficResetScope) => routerApi.resetTrafficCounters({ scope }),
    cacheKey: ["traffic"],
    onSuccess: (_res, scope) =>
      onToast(
        scope === "all"
          ? "All cellular traffic counters reset."
          : `${scope === "daily" ? "Daily" : "Monthly"} traffic counter reset.`,
      ),
    onToast,
    errorFallback: "Failed to reset traffic counters.",
  });

  const handleSave = (e: FormEvent) => {
    e.preventDefault();
    setFormError(null);
    const checked = validateQuotaForm({
      daily: { value: form.dailyValue, unit: form.dailyUnit },
      monthly: { value: form.monthlyValue, unit: form.monthlyUnit },
      billingDay: form.billingDay,
      enforceCap: form.enforceCap,
    });
    if (!checked.ok) return setFormError(checked.error);
    saveQuotaMut.mutate(checked.value);
  };

  const confirmReset = (scope: TrafficResetScope, label: string) =>
    setConfirmPrompt({
      title: `Reset ${label}?`,
      description: `Sets ${scope === "all" ? "both daily and monthly" : scope} cellular usage counters back to 0 B immediately.`,
      confirmLabel: `Reset ${label}`,
      destructive: true,
      onConfirm: async () => {
        await resetMut.mutateAsync(scope);
      },
    });

  return (
    <div className="space-y-5">
      <SectionCard
        title={
          <span className="inline-flex flex-wrap items-center gap-2">
            <span>Cellular Data Quotas</span>
            {quota?.cap_enforced_active && <StatusBadge tone="bad" label="Cap Enforced" />}
            {!quota?.cap_enforced_active && quota?.enforce_cap && (
              <StatusBadge tone="good" label="Cap Armed" />
            )}
          </span>
        }
        headerRight={
          quota && (
            <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
              Billing Day {quota.billing_day} · Resets {quota.reset_at.slice(0, 10)}
            </span>
          )
        }
        contentClassName="space-y-5"
        query={trafficQuery}
        hasData={Boolean(quota)}
        loadingLabel="Loading cellular quota telemetry…"
        errorLabel="Unable to load cellular quota telemetry."
      >
        {quota && (
          <>
            <div className="grid grid-cols-1 gap-5 md:grid-cols-2">
              <QuotaMeter
                label="Daily Cellular Usage"
                used={quota.daily_used_bytes}
                limit={quota.daily_limit_bytes}
              />
              <QuotaMeter
                label="Monthly Cellular Usage"
                used={quota.monthly_used_bytes}
                limit={quota.monthly_limit_bytes}
              />
            </div>
            <Separator />
            <form onSubmit={handleSave} className="space-y-4">
              <div className="text-sm font-semibold text-foreground">Data Quota &amp; Cap</div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <QuotaLimitInput
                  id="quota-daily"
                  label="Daily Limit"
                  hint="Leave blank for unlimited daily data."
                  unitAria="Daily limit unit"
                  value={form.dailyValue}
                  unit={form.dailyUnit}
                  onValueChange={(v) => patchForm("dailyValue", v)}
                  onUnitChange={(u) => patchForm("dailyUnit", u)}
                />
                <QuotaLimitInput
                  id="quota-monthly"
                  label="Monthly Limit"
                  hint="Leave blank for unlimited monthly data."
                  unitAria="Monthly limit unit"
                  value={form.monthlyValue}
                  unit={form.monthlyUnit}
                  onValueChange={(v) => patchForm("monthlyValue", v)}
                  onUnitChange={(u) => patchForm("monthlyUnit", u)}
                />
                <TextField
                  id="quota-billing-day"
                  label="Billing Day"
                  hint="Day of the month (1 to 28) when the monthly counter resets."
                  inputMode="numeric"
                  value={form.billingDay}
                  onChange={(e) => patchForm("billingDay", e.target.value)}
                  placeholder="1"
                  className="tabular-nums"
                />
              </div>

              <SwitchRow
                id="quota-enforce-cap"
                label="Enforce Data Cap"
                hint="Pauses cellular forwarding when daily or monthly usage reaches your configured limit."
                checked={form.enforceCap}
                onCheckedChange={(checked) => patchForm("enforceCap", checked)}
                className="border-y border-border"
              />
              <FormError message={formError} className="font-medium" />
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2">
                  {RESET_ACTIONS.map((a) => (
                    <Button
                      key={a.scope}
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={resetMut.isPending}
                      onClick={() => confirmReset(a.scope, a.title)}
                      className={
                        a.danger
                          ? "gap-1.5 border-status-bad/25 text-status-bad hover:bg-status-bad-soft"
                          : "gap-1.5"
                      }
                    >
                      <RotateCcw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                      <span>{a.label}</span>
                    </Button>
                  ))}
                </div>
                <Button type="submit" disabled={saveQuotaMut.isPending} className="gap-1.5">
                  <Save className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                  <span>{saveQuotaMut.isPending ? "Saving..." : "Save Quota"}</span>
                </Button>
              </div>
            </form>
          </>
        )}
      </SectionCard>

      <SectionCard
        title="Network Interface Counters"
        headerRight={
          data && (
            <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
              Updated {formatTimeShort(data.updated_at)}
            </span>
          )
        }
        contentClassName=""
        query={trafficQuery}
        loadingLabel="Loading interface counters…"
        errorLabel="Unable to load interface counters."
      >
        <div className="divide-y divide-border sm:hidden">
          {interfaces.length === 0 ? (
            <p className="py-3 text-sm text-muted-foreground">No active interfaces.</p>
          ) : (
            interfaces.map((i) => (
              <div key={i.interface} className="space-y-2 py-3 text-[0.8125rem]">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="font-semibold text-foreground tabular-mono">{i.interface}</span>
                    <Badge>{safeEnumLabel(i.role)}</Badge>
                  </div>
                  <span className="text-muted-foreground tabular-nums">
                    {i.rx_packets.toLocaleString()} / {i.tx_packets.toLocaleString()} pkts
                  </span>
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 tabular-nums">
                  <div className="flex items-center gap-3 font-medium">
                    <span className="text-chart-dl-text">↓ {i.rx_mbps.toFixed(1)} Mbps</span>
                    <span className="text-chart-ul-text">↑ {i.tx_mbps.toFixed(1)} Mbps</span>
                  </div>
                  <div className="text-muted-foreground">
                    RX {formatBytes(i.rx_bytes)} · TX {formatBytes(i.tx_bytes)}
                  </div>
                </div>
              </div>
            ))
          )}
        </div>

        <div className="hidden sm:block">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Interface</TableHead>
                <TableHead>Role</TableHead>
                <TableHead className="text-right">Download</TableHead>
                <TableHead className="text-right">Upload</TableHead>
                <TableHead className="text-right">RX Total</TableHead>
                <TableHead className="text-right">TX Total</TableHead>
                <TableHead className="text-right">Packets (RX / TX)</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {interfaces.length === 0 ? (
                <TableRow>
                  <TableCell colSpan={7} className="py-6 text-center text-sm text-muted-foreground">
                    No active interfaces.
                  </TableCell>
                </TableRow>
              ) : (
                interfaces.map((i) => (
                  <TableRow key={i.interface}>
                    <TableCell className="font-medium tabular-mono">{i.interface}</TableCell>
                    <TableCell>
                      <Badge>{safeEnumLabel(i.role)}</Badge>
                    </TableCell>
                    <TableCell className="text-right font-medium text-chart-dl-text tabular-nums">
                      ↓ {i.rx_mbps.toFixed(1)} Mbps
                    </TableCell>
                    <TableCell className="text-right font-medium text-chart-ul-text tabular-nums">
                      ↑ {i.tx_mbps.toFixed(1)} Mbps
                    </TableCell>
                    <TableCell className="text-right tabular-nums">{formatBytes(i.rx_bytes)}</TableCell>
                    <TableCell className="text-right tabular-nums">{formatBytes(i.tx_bytes)}</TableCell>
                    <TableCell className="text-right text-muted-foreground tabular-nums">
                      {i.rx_packets.toLocaleString()} / {i.tx_packets.toLocaleString()}
                    </TableCell>
                  </TableRow>
                ))
              )}
            </TableBody>
          </Table>
        </div>
      </SectionCard>

      <DataplaneCard onToast={onToast} />
      <ConfirmDialog prompt={confirmPrompt} onClose={() => setConfirmPrompt(null)} />
    </div>
  );
}
