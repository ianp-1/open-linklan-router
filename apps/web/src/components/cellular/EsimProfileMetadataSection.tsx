import { useQuery } from "@tanstack/react-query";
import { Pencil, Plus, Trash2 } from "lucide-react";
import { type FormEvent, useState } from "react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, EsimProfileMetadata, EsimProfileMetadataUpdateRequest } from "@/api/types";
import { FormError, SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { QueryState } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";

const RAW_ICCID_OR_EID_RE = /^\d{15,}$/;

export function isValidProfileKey(raw: string): boolean {
  const trimmed = raw.trim();
  return (
    trimmed.length > 0 &&
    trimmed.length <= 64 &&
    !RAW_ICCID_OR_EID_RE.test(trimmed) &&
    /^[a-zA-Z0-9._-]+$/.test(trimmed)
  );
}

interface MetadataDraft {
  profileKey: string;
  label: string;
  carrier: string;
  countryMcc: string;
  roamingAllowed: boolean;
  monthlyQuotaMb: string;
  billingDay: string;
  priority: string;
  boundApn: string;
  slot: "0" | "1";
}

const EMPTY_META_DRAFT: MetadataDraft = {
  profileKey: "",
  label: "",
  carrier: "",
  countryMcc: "",
  roamingAllowed: false,
  monthlyQuotaMb: "",
  billingDay: "1",
  priority: "100",
  boundApn: "",
  slot: "1",
};

type TextMetaKey = Exclude<keyof MetadataDraft, "roamingAllowed" | "slot">;

const META_FIELDS: ReadonlyArray<{
  key: TextMetaKey;
  id: string;
  label: string;
  placeholder: string;
  hint?: string;
  numeric?: boolean;
  mono?: boolean;
  maxLength?: number;
}> = [
  {
    key: "profileKey",
    id: "esim-meta-key",
    label: "Profile Key (opaque slug)",
    hint: "Short opaque identifier like p_home_5g. Never enter a raw 19-digit ICCID.",
    placeholder: "p_travel_eu",
    mono: true,
  },
  { key: "label", id: "esim-meta-label", label: "Label", placeholder: "Europe Travel eSIM" },
  { key: "carrier", id: "esim-meta-carrier", label: "Carrier", placeholder: "RoamTest" },
  {
    key: "countryMcc",
    id: "esim-meta-mcc",
    label: "Country MCC (3 digits)",
    placeholder: "310",
    numeric: true,
    maxLength: 3,
  },
  {
    key: "monthlyQuotaMb",
    id: "esim-meta-quota",
    label: "Monthly Quota (MB)",
    placeholder: "51200",
    numeric: true,
  },
  {
    key: "priority",
    id: "esim-meta-priority",
    label: "Priority (lower = preferred)",
    placeholder: "10",
    numeric: true,
  },
  {
    key: "boundApn",
    id: "esim-meta-apn",
    label: "Bound APN (optional)",
    placeholder: "internet",
    mono: true,
  },
  {
    key: "billingDay",
    id: "esim-meta-billing-day",
    label: "Billing Day (1-28)",
    placeholder: "1",
    numeric: true,
  },
];

function metadataToDraft(p: EsimProfileMetadata): MetadataDraft {
  return {
    profileKey: p.profile_key,
    label: p.label,
    carrier: p.carrier ?? "",
    countryMcc: p.country_mcc ?? "",
    roamingAllowed: p.roaming_allowed,
    monthlyQuotaMb: p.monthly_quota_mb != null ? String(p.monthly_quota_mb) : "",
    billingDay: p.billing_day != null ? String(p.billing_day) : "",
    priority: String(p.priority),
    boundApn: p.bound_apn ?? "",
    slot: p.slot === 0 ? "0" : "1",
  };
}

export function EsimProfileMetadataSection({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const metaQuery = useQuery({ queryKey: ["esim-metadata"], queryFn: routerApi.getEsimMetadata });
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [showMetaForm, setShowMetaForm] = useState(false);
  const [metaDraft, setMetaDraft] = useState<MetadataDraft>(EMPTY_META_DRAFT);
  const [metaError, setMetaError] = useState<string | null>(null);

  const saveMetaMut = useApiMutation({
    mutationFn: ({ key, body }: { key: string; body: EsimProfileMetadataUpdateRequest }) =>
      routerApi.upsertEsimMetadata(key, body),
    invalidate: [["esim-metadata"], ["esim-auto-policy"]],
    onSuccess: (saved) => {
      setShowMetaForm(false);
      setEditingKey(null);
      setMetaDraft(EMPTY_META_DRAFT);
      setMetaError(null);
      onToast(`Saved metadata for "${saved.label}".`);
    },
    onToast,
    errorFallback: "Failed to save profile metadata.",
  });

  const deleteMetaMut = useApiMutation({
    mutationFn: (profileKey: string) => routerApi.deleteEsimMetadata(profileKey),
    cacheKey: ["esim-metadata"],
    invalidate: [["esim-auto-policy"]],
    onSuccess: () => onToast("Profile metadata removed."),
    onToast,
    errorFallback: "Failed to remove profile metadata.",
  });

  const handleSaveMeta = (e: FormEvent) => {
    e.preventDefault();
    setMetaError(null);
    const key = metaDraft.profileKey.trim();
    if (!isValidProfileKey(key)) {
      return setMetaError(
        "Profile key must be 1-64 safe characters (letters, digits, ., _, -) and never a raw ICCID.",
      );
    }
    const label = metaDraft.label.trim();
    if (!label) return setMetaError("Profile label is required.");
    const mcc = metaDraft.countryMcc.trim();
    if (mcc && !/^\d{3}$/.test(mcc))
      return setMetaError("Country MCC must be a 3-digit code (e.g. 310 or 208).");
    const quotaMb = metaDraft.monthlyQuotaMb.trim() ? Number(metaDraft.monthlyQuotaMb.trim()) : null;
    if (quotaMb !== null && (!Number.isFinite(quotaMb) || quotaMb <= 0)) {
      return setMetaError("Monthly quota (MB) must be a positive number.");
    }
    const billingDay = metaDraft.billingDay.trim() ? Number(metaDraft.billingDay.trim()) : null;
    if (billingDay !== null && (!Number.isInteger(billingDay) || billingDay < 1 || billingDay > 28)) {
      return setMetaError("Billing day must be a whole number between 1 and 28.");
    }
    saveMetaMut.mutate({
      key,
      body: {
        label,
        carrier: metaDraft.carrier.trim() || null,
        country_mcc: mcc || null,
        roaming_allowed: metaDraft.roamingAllowed,
        monthly_quota_mb: quotaMb !== null ? Math.round(quotaMb) : null,
        billing_day: billingDay,
        priority: Math.min(1000, Math.max(1, Math.round(Number(metaDraft.priority) || 100))),
        bound_apn: metaDraft.boundApn.trim() || null,
        slot: metaDraft.slot === "0" ? 0 : 1,
      },
    });
  };

  const profiles = metaQuery.data?.profiles ?? [];
  const summary =
    profiles.length === 0 ? "None" : `${profiles.length} ${profiles.length === 1 ? "profile" : "profiles"}`;

  return (
    <TechnicalDisclosure title="SIM & eSIM Profile Metadata" summary={summary}>
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5">
            <span className="text-[0.8125rem] font-medium text-muted-foreground">Configured Profiles</span>
            <InfoHint
              label="SIM and eSIM profile metadata"
              text="Opaque profile keys, quotas, priority, MCC, and bound APN used to guide failover. Raw ICCIDs are never stored here."
            />
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => {
              setEditingKey(null);
              setMetaDraft(EMPTY_META_DRAFT);
              setMetaError(null);
              setShowMetaForm((prev) => !prev);
            }}
            className="gap-1.5"
          >
            <Plus className="size-3.5" aria-hidden="true" />
            <span>{showMetaForm && !editingKey ? "Close Editor" : "Add Profile Metadata"}</span>
          </Button>
        </div>

        <QueryState
          isPending={metaQuery.isPending}
          isError={metaQuery.isError}
          hasData={Boolean(metaQuery.data)}
          loadingLabel="Loading SIM profile metadata..."
          errorLabel="Unable to load SIM profile metadata."
          onRetry={() => void metaQuery.refetch()}
        >
          {profiles.length === 0 ? (
            <p className="py-2 text-sm text-muted-foreground">No profile metadata configured.</p>
          ) : (
            <div className="divide-y divide-border border-y border-border">
              {profiles.map((prof) => {
                const quotaSummary = prof.monthly_quota_mb
                  ? `${prof.used_mb} / ${prof.monthly_quota_mb} MB`
                  : `${prof.used_mb} MB used`;
                const metaLine = [
                  prof.carrier || "Carrier unset",
                  `Slot ${prof.slot}`,
                  `Priority ${prof.priority}`,
                  prof.country_mcc ? `MCC ${prof.country_mcc}` : null,
                  prof.roaming_allowed ? "Roaming OK" : "No Roaming",
                  quotaSummary,
                  prof.bound_apn ? `APN ${prof.bound_apn}` : null,
                ]
                  .filter(Boolean)
                  .join(" · ");
                return (
                  <div
                    key={prof.profile_key}
                    className="flex flex-wrap items-center justify-between gap-3 py-3"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="truncate text-sm font-semibold text-foreground">{prof.label}</span>
                        <span className="text-[0.8125rem] text-muted-foreground tabular-mono">
                          {prof.profile_key}
                        </span>
                      </div>
                      <div className="mt-0.5 text-[0.8125rem] text-muted-foreground tabular-nums">
                        {metaLine}
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => {
                          setEditingKey(prof.profile_key);
                          setMetaDraft(metadataToDraft(prof));
                          setMetaError(null);
                          setShowMetaForm(true);
                        }}
                        className="gap-1.5"
                      >
                        <Pencil className="size-3.5" aria-hidden="true" />
                        <span>Edit</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="icon"
                        disabled={deleteMetaMut.isPending}
                        aria-label={`Delete metadata for ${prof.label}`}
                        onClick={() =>
                          onRequestConfirm({
                            title: `Remove "${prof.label}" metadata?`,
                            description: `Deletes Auto-SIM metadata for key "${prof.profile_key}". Installed eSIM profiles on Slot 1 are not deleted.`,
                            confirmLabel: "Remove Metadata",
                            destructive: true,
                            onConfirm: async () => {
                              await deleteMetaMut.mutateAsync(prof.profile_key);
                            },
                          })
                        }
                        className="border-status-bad/25 bg-status-bad-soft/55 text-status-bad hover:bg-status-bad-soft"
                      >
                        <Trash2 className="size-4" aria-hidden="true" />
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </QueryState>

        {showMetaForm && (
          <form onSubmit={handleSaveMeta} className="space-y-3 border-t border-border pt-4">
            <div className="text-sm font-semibold text-foreground">
              {editingKey ? `Edit Metadata (${editingKey})` : "New Profile Metadata"}
            </div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {META_FIELDS.map((f) => (
                <TextField
                  key={f.key}
                  id={f.id}
                  label={f.label}
                  hint={f.hint}
                  inputMode={f.numeric ? "numeric" : undefined}
                  maxLength={f.maxLength}
                  disabled={f.key === "profileKey" && Boolean(editingKey)}
                  value={metaDraft[f.key]}
                  onChange={(e) => setMetaDraft((p) => ({ ...p, [f.key]: e.target.value }))}
                  placeholder={f.placeholder}
                  autoCapitalize={f.mono ? "none" : undefined}
                  autoCorrect={f.mono ? "off" : undefined}
                  spellCheck={f.mono ? false : undefined}
                  className={f.mono ? "tabular-mono" : f.numeric ? "tabular-nums" : undefined}
                />
              ))}
              <SelectField
                id="esim-meta-slot"
                label="SIM Slot"
                value={metaDraft.slot}
                onChange={(e) => setMetaDraft((p) => ({ ...p, slot: e.target.value === "0" ? "0" : "1" }))}
              >
                <option value="1">Slot 1 (eSIM)</option>
                <option value="0">Slot 0 (Physical SIM)</option>
              </SelectField>
            </div>
            <SwitchRow
              id="esim-meta-roaming"
              label="Allow Roaming on this Profile"
              checked={metaDraft.roamingAllowed}
              onCheckedChange={(v) => setMetaDraft((p) => ({ ...p, roamingAllowed: v }))}
              className="border-y border-border"
            />
            <FormError message={metaError} className="font-medium" />
            <div className="flex flex-wrap justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setShowMetaForm(false);
                  setEditingKey(null);
                  setMetaError(null);
                }}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={saveMetaMut.isPending}>
                {saveMetaMut.isPending ? "Saving..." : "Save Metadata"}
              </Button>
            </div>
          </form>
        )}
      </div>
    </TechnicalDisclosure>
  );
}
