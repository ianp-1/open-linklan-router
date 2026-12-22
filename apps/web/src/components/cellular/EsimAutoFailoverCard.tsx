import { useQuery } from "@tanstack/react-query";
import { ShieldCheck } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { AutoSimPolicyConfig, ConfirmPrompt } from "@/api/types";
import { EsimProfileMetadataSection } from "@/components/cellular/EsimProfileMetadataSection";
import { SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { KeyValueGrid, QueryState, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatDurationShort } from "@/lib/format";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

export { isValidProfileKey } from "@/components/cellular/EsimProfileMetadataSection";

interface PolicyForm {
  enabled: boolean;
  failoverDeadWan: boolean;
  quotaFailoverEnabled: boolean;
  quotaPct: string;
  failoverPoorRf: boolean;
  poorRsrp: string;
  poorSinr: string;
  poorRfDwellS: string;
  countryMccAuto: boolean;
  countryMccDwellS: string;
  roamingGuard: boolean;
  dwellS: string;
  maxSwitchesHr: string;
}

const INIT_FORM: PolicyForm = {
  enabled: false,
  failoverDeadWan: true,
  quotaFailoverEnabled: true,
  quotaPct: "",
  failoverPoorRf: false,
  poorRsrp: "",
  poorSinr: "",
  poorRfDwellS: "",
  countryMccAuto: false,
  countryMccDwellS: "",
  roamingGuard: true,
  dwellS: "",
  maxSwitchesHr: "",
};

const POLICY_SWITCHES: ReadonlyArray<
  readonly [
    keyof Pick<
      PolicyForm,
      "failoverDeadWan" | "quotaFailoverEnabled" | "failoverPoorRf" | "countryMccAuto" | "roamingGuard"
    >,
    string,
    string,
    string,
  ]
> = [
  [
    "failoverDeadWan",
    "auto-sim-dead-wan",
    "Failover on Dead WAN (post self-heal)",
    "Switches SIM only after modem self-heal recovery steps fail to restore internet.",
  ],
  [
    "quotaFailoverEnabled",
    "auto-sim-quota-toggle",
    "Failover on Monthly Quota Threshold",
    "Switches to a backup profile with remaining allowance before hitting a carrier data cap.",
  ],
  [
    "failoverPoorRf",
    "auto-sim-poor-rf",
    "Failover on Sustained Poor RF",
    "Switches when serving RSRP and SINR stay below thresholds past the dwell window.",
  ],
  [
    "countryMccAuto",
    "auto-sim-country-mcc",
    "Opt-in Country / MCC Arrival Switch",
    "Automatically prefers a profile matching the serving 3-digit country code after arrival dwell.",
  ],
  [
    "roamingGuard",
    "auto-sim-roaming-guard",
    "Roaming Guard",
    "Prevents switching onto profiles marked non-roaming when outside their home country.",
  ],
];

const RF_DWELL_FIELDS: ReadonlyArray<
  readonly [
    keyof Pick<PolicyForm, "poorRsrp" | "poorSinr" | "poorRfDwellS" | "countryMccDwellS">,
    string,
    string,
    "decimal" | "numeric",
  ]
> = [
  ["poorRsrp", "auto-sim-rsrp", "Poor RSRP (dBm)", "decimal"],
  ["poorSinr", "auto-sim-sinr", "Poor SINR (dB)", "decimal"],
  ["poorRfDwellS", "auto-sim-rf-dwell", "Poor RF Dwell (s)", "numeric"],
  ["countryMccDwellS", "auto-sim-mcc-dwell", "Country Dwell (s)", "numeric"],
];

const parseOr = (raw: string, fallback: number): number => {
  const trimmed = raw.trim();
  if (!trimmed) return fallback;
  const n = Number(trimmed);
  return Number.isFinite(n) ? n : fallback;
};

export function EsimAutoFailoverCard({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const policyQuery = useQuery({ queryKey: ["esim-auto-policy"], queryFn: routerApi.getEsimAutoPolicy });
  const [form, setForm] = useState<PolicyForm>(INIT_FORM);
  const setField = <K extends keyof PolicyForm>(key: K, val: PolicyForm[K]) =>
    setForm((prev) => ({ ...prev, [key]: val }));

  useEffect(() => {
    const cfg = policyQuery.data?.config;
    if (!cfg) return;
    setForm({
      enabled: cfg.enabled,
      failoverDeadWan: cfg.failover_on_dead_wan,
      quotaFailoverEnabled: cfg.failover_on_quota_pct != null,
      quotaPct: cfg.failover_on_quota_pct != null ? String(cfg.failover_on_quota_pct) : "",
      failoverPoorRf: cfg.failover_on_poor_rf,
      poorRsrp: String(cfg.poor_rf_rsrp_dbm),
      poorSinr: String(cfg.poor_rf_sinr_db),
      poorRfDwellS: String(cfg.poor_rf_dwell_s),
      countryMccAuto: cfg.country_mcc_auto_switch,
      countryMccDwellS: String(cfg.country_mcc_dwell_s),
      roamingGuard: cfg.roaming_guard_enabled,
      dwellS: String(cfg.dwell_s),
      maxSwitchesHr: String(cfg.max_switches_per_hour),
    });
  }, [policyQuery.data]);

  const savePolicyMut = useApiMutation({
    mutationFn: (body: AutoSimPolicyConfig) => routerApi.updateEsimAutoPolicy(body),
    cacheKey: ["esim-auto-policy"],
    onSuccess: () => onToast("Autonomous SIM failover policy saved."),
    onToast,
    errorFallback: "Failed to save Auto-SIM policy.",
  });

  const handleSavePolicy = (e: FormEvent) => {
    e.preventDefault();
    const cfg = policyQuery.data?.config;
    if (!cfg) return;
    const quotaFallback = form.quotaPct.trim() ? Number(form.quotaPct.trim()) : cfg.failover_on_quota_pct;
    if (form.quotaFailoverEnabled && (quotaFallback == null || !Number.isFinite(quotaFallback))) {
      return onToast("Enter a quota threshold percentage (50-100%).");
    }
    savePolicyMut.mutate({
      enabled: form.enabled,
      failover_on_dead_wan: form.failoverDeadWan,
      failover_on_quota_pct: form.quotaFailoverEnabled
        ? Math.min(100, Math.max(50, Math.round(quotaFallback as number)))
        : null,
      failover_on_poor_rf: form.failoverPoorRf,
      poor_rf_rsrp_dbm: Math.min(-95, Math.max(-135, parseOr(form.poorRsrp, cfg.poor_rf_rsrp_dbm))),
      poor_rf_sinr_db: Math.min(5, Math.max(-15, parseOr(form.poorSinr, cfg.poor_rf_sinr_db))),
      poor_rf_dwell_s: Math.min(
        3600,
        Math.max(60, Math.round(parseOr(form.poorRfDwellS, cfg.poor_rf_dwell_s))),
      ),
      country_mcc_auto_switch: form.countryMccAuto,
      country_mcc_dwell_s: Math.min(
        1800,
        Math.max(600, Math.round(parseOr(form.countryMccDwellS, cfg.country_mcc_dwell_s))),
      ),
      roaming_guard_enabled: form.roamingGuard,
      dwell_s: Math.min(7200, Math.max(300, Math.round(parseOr(form.dwellS, cfg.dwell_s)))),
      max_switches_per_hour: Math.min(
        2,
        Math.max(1, Math.round(parseOr(form.maxSwitchesHr, cfg.max_switches_per_hour))),
      ),
    });
  };

  const config = policyQuery.data?.config;
  const status = policyQuery.data?.status;

  return (
    <SectionCard
      icon={ShieldCheck}
      title="Autonomous Multi-SIM Failover"
      hint="Switches between physical SIM (Slot 0) and eSIM profiles (Slot 1) when dead WAN persists past modem self-heal, monthly quota hits threshold, RF degrades, or country MCC changes."
      hintLabel="Autonomous SIM failover"
      headerRight={
        <>
          {status?.paused_by_esim_lock && <StatusBadge tone="warn" label="Paused (eSIM Lock)" />}
          <StatusBadge
            tone={form.enabled ? "good" : "neutral"}
            label={form.enabled ? "Auto-SIM Active" : "Manual Only"}
          />
        </>
      }
    >
      <QueryState
        isPending={policyQuery.isPending}
        isError={policyQuery.isError}
        hasData={Boolean(policyQuery.data)}
        loadingLabel="Loading autonomous SIM failover policy..."
        errorLabel="Unable to load autonomous SIM failover policy."
        onRetry={() => void policyQuery.refetch()}
      >
        {status && (
          <KeyValueGrid
            items={[
              {
                label: "Active Slot / Profile",
                value: `Slot ${status.active_slot} · ${status.active_profile_key ?? "--"}`,
                nums: true,
              },
              { label: "Serving MCC", value: status.serving_mcc ?? "--", nums: true },
              {
                label: "Switches (1h)",
                value: `${status.switches_last_hour} / ${config ? config.max_switches_per_hour : "--"}`,
                nums: true,
              },
              {
                label: "Dwell Remaining",
                value: status.dwell_remaining_s > 0 ? formatDurationShort(status.dwell_remaining_s) : "Ready",
                nums: true,
              },
            ]}
          />
        )}

        {status?.last_switch_reason && (
          <div className="text-[0.8125rem] text-muted-foreground tabular-nums">
            Last switch: {safeEnumLabel(status.last_switch_reason)}
            {status.last_switch_at ? ` at ${status.last_switch_at.slice(0, 19).replace("T", " ")} UTC` : ""}
            {status.self_heal_exhausted ? " · Self-heal exhausted" : ""}
          </div>
        )}

        <form onSubmit={handleSavePolicy} className="space-y-4">
          <div className="divide-y divide-border border-y border-border">
            <SwitchRow
              id="auto-sim-enabled"
              label="Enable Autonomous SIM Failover"
              hint="Coordinates safely with automatic signal optimization and pauses while an eSIM download is running."
              checked={form.enabled}
              onCheckedChange={(v) => setField("enabled", v)}
            />
            {form.enabled &&
              POLICY_SWITCHES.map(([key, id, label, hint]) => (
                <SwitchRow
                  key={key}
                  id={id}
                  label={label}
                  hint={hint}
                  checked={form[key]}
                  onCheckedChange={(v) => setField(key, v)}
                />
              ))}
          </div>

          {form.enabled && (
            <div
              className={cn(
                "grid grid-cols-1 gap-3",
                form.quotaFailoverEnabled ? "sm:grid-cols-3" : "sm:grid-cols-2",
              )}
            >
              {form.quotaFailoverEnabled && (
                <TextField
                  id="auto-sim-quota-pct"
                  label="Quota Trigger (50-100%)"
                  inputMode="numeric"
                  value={form.quotaPct}
                  onChange={(e) => setField("quotaPct", e.target.value)}
                  className="tabular-nums"
                />
              )}
              <TextField
                id="auto-sim-dwell"
                label="Min Dwell (300-7200 s)"
                inputMode="numeric"
                value={form.dwellS}
                onChange={(e) => setField("dwellS", e.target.value)}
                className="tabular-nums"
              />
              <SelectField
                id="auto-sim-max-switches"
                label="Max Switches / Hr (1-2)"
                value={form.maxSwitchesHr}
                onChange={(e) => setField("maxSwitchesHr", e.target.value)}
              >
                <option value="1">1 switch / hour</option>
                <option value="2">2 switches / hour</option>
              </SelectField>
            </div>
          )}

          {form.enabled && (form.failoverPoorRf || form.countryMccAuto) && (
            <TechnicalDisclosure title="Poor RF & Country Dwell Thresholds">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
                {RF_DWELL_FIELDS.map(([key, id, label, inputMode]) => (
                  <TextField
                    key={key}
                    id={id}
                    label={label}
                    inputMode={inputMode}
                    value={form[key]}
                    onChange={(e) => setField(key, e.target.value)}
                    className="tabular-nums"
                  />
                ))}
              </div>
            </TechnicalDisclosure>
          )}

          <div className="flex justify-end">
            <Button type="submit" disabled={savePolicyMut.isPending} className="px-5">
              {savePolicyMut.isPending ? "Saving..." : "Save Auto-SIM Policy"}
            </Button>
          </div>
        </form>
      </QueryState>

      <EsimProfileMetadataSection onRequestConfirm={onRequestConfirm} onToast={onToast} />
    </SectionCard>
  );
}
