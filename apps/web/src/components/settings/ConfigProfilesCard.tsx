import { skipToken, useQuery } from "@tanstack/react-query";
import { Archive, Download, Plus, RotateCcw, Trash2, Upload } from "lucide-react";
import { type ChangeEvent, type FormEvent, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type {
  ConfigBackupDocument,
  ConfigProfile,
  ConfigProfileSnapshot,
  ConfirmPrompt,
  RouterStatus,
} from "@/api/types";
import { Field, FormError } from "@/components/form-primitives";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { downloadJsonFile } from "@/lib/format";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";

export function summarizeConfigSnapshot(snapshot: ConfigProfileSnapshot): string {
  const parts: string[] = [];
  if (snapshot.wan_mode) parts.push(`WAN ${safeEnumLabel(snapshot.wan_mode)}`);
  if (snapshot.adblock_enabled != null) parts.push(snapshot.adblock_enabled ? "Adblock On" : "Adblock Off");
  if (snapshot.power_profile) parts.push(`Power ${safeEnumLabel(snapshot.power_profile)}`);
  if (snapshot.enable_sc && snapshot.sc_tuisoc != null) parts.push(`Cap ${snapshot.sc_tuisoc}%`);
  else if (snapshot.enable_sc === false) parts.push("Cap Off");
  if (snapshot.lcd_stealth === true) parts.push("LCD Stealth");
  return parts.length > 0 ? parts.join(" · ") : "Router settings snapshot";
}

function parseBackupFile(
  raw: string,
  fallbackDeviceName = "Router",
): { ok: true; value: ConfigBackupDocument } | { ok: false; error: string } {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return { ok: false, error: "Selected file is not valid JSON." };
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
    return { ok: false, error: "Backup file must be a JSON object." };
  const obj = parsed as Record<string, unknown>;
  if (obj.schema_version !== 1)
    return { ok: false, error: "Unsupported backup schema version (expected 1)." };
  if (!obj.snapshot || typeof obj.snapshot !== "object" || Array.isArray(obj.snapshot)) {
    return { ok: false, error: "Backup file is missing a settings snapshot." };
  }
  return {
    ok: true,
    value: {
      schema_version: 1,
      exported_at: typeof obj.exported_at === "string" ? obj.exported_at : new Date().toISOString(),
      device_name: typeof obj.device_name === "string" ? obj.device_name : fallbackDeviceName,
      snapshot: obj.snapshot as ConfigProfileSnapshot,
      profiles: Array.isArray(obj.profiles) ? (obj.profiles as ConfigProfile[]) : [],
    },
  };
}

const INVALIDATE_AFTER_RESTORE = [
  ["config-profiles"],
  ["status"],
  ["bootstrap"],
  ["wan"],
  ["power-charging"],
  ["power-thermal-governor"],
  ["lcd-settings"],
  ["services-doh"],
  ["services-adblock"],
  ["services-scheduler"],
  ["services-alerts"],
] as const;

export function ConfigProfilesCard({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [showSaveForm, setShowSaveForm] = useState(false);
  const [profileName, setProfileName] = useState("");
  const [formError, setFormError] = useState<string | null>(null);
  const [pendingBackup, setPendingBackup] = useState<ConfigBackupDocument | null>(null);
  const [exporting, setExporting] = useState(false);

  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const fallbackDeviceName = statusQuery.data?.device_name || "Router";
  const profilesQuery = useQuery({ queryKey: ["config-profiles"], queryFn: routerApi.getConfigProfiles });

  const createMut = useApiMutation({
    mutationFn: (name: string) => routerApi.createConfigProfile({ name }),
    invalidate: [["config-profiles"]],
    onSuccess: (created) => {
      setProfileName("");
      setFormError(null);
      setShowSaveForm(false);
      onToast(`Saved profile "${created.name}".`);
    },
    onToast,
    errorFallback: "Failed to save profile.",
  });

  const restoreProfileMut = useApiMutation({
    mutationFn: (id: string) => routerApi.restoreConfigProfile(id),
    invalidate: INVALIDATE_AFTER_RESTORE,
    onSuccess: (res) => {
      const count = res.applied_sections.length;
      onToast(
        count > 0
          ? `Restored profile (${count} section${count === 1 ? "" : "s"} applied).`
          : "Profile restored.",
      );
    },
    onToast,
    errorFallback: "Failed to restore profile.",
  });

  const deleteMut = useApiMutation({
    mutationFn: (id: string) => routerApi.deleteConfigProfile(id),
    cacheKey: ["config-profiles"],
    onSuccess: () => onToast("Profile deleted."),
    onToast,
    errorFallback: "Failed to delete profile.",
  });

  const restoreBackupMut = useApiMutation({
    mutationFn: routerApi.restoreConfigBackup,
    invalidate: INVALIDATE_AFTER_RESTORE,
    onSuccess: (res) => {
      setPendingBackup(null);
      const parts: string[] = [];
      if (res.applied_sections.length > 0) parts.push(`${res.applied_sections.length} settings sections`);
      if (res.imported_profiles > 0) parts.push(`${res.imported_profiles} profiles`);
      onToast(parts.length > 0 ? `Restored ${parts.join(" and ")}.` : "Backup processed.");
    },
    onToast,
    errorFallback: "Failed to restore backup.",
  });

  const handleSaveProfile = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = profileName.trim();
    if (!trimmed) return setFormError("Enter a name for this profile.");
    if (trimmed.length > 48) return setFormError("Profile name must be 48 characters or fewer.");
    setFormError(null);
    createMut.mutate(trimmed);
  };

  const handleExportAll = async () => {
    setExporting(true);
    try {
      const doc = await routerApi.exportConfigBackup();
      downloadJsonFile(doc, `open-linklan-backup-${doc.exported_at.slice(0, 10) || "backup"}.json`);
      onToast("Exported configuration backup JSON.");
    } catch (err) {
      onToast(err instanceof Error ? err.message : "Failed to export backup.");
    } finally {
      setExporting(false);
    }
  };

  const handleExportSingle = (profile: ConfigProfile) => {
    downloadJsonFile(
      {
        schema_version: 1,
        exported_at: new Date().toISOString(),
        device_name: profile.snapshot.device_name ?? fallbackDeviceName,
        snapshot: profile.snapshot,
        profiles: [profile],
      } satisfies ConfigBackupDocument,
      `open-linklan-profile-${profile.id}.json`,
    );
    onToast(`Exported profile "${profile.name}".`);
  };

  const handleFileChange = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const parsed = parseBackupFile(await file.text(), fallbackDeviceName);
      if (!parsed.ok) return onToast(parsed.error);
      setPendingBackup(parsed.value);
    } catch {
      onToast("Unable to read selected backup file.");
    }
  };

  const data = profilesQuery.data;
  const profiles = data?.profiles ?? [];

  return (
    <SectionCard
      icon={Archive}
      title="Profiles & Backup"
      hint="Save and restore router settings (WAN, DNS/Adblock, Power/Battery, Display, Quotas, Alerts, Scheduler). Passwords, VPN keys, and SIM/SMS data are never exported."
      headerRight={
        <>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => {
              setFormError(null);
              setShowSaveForm((p) => !p);
            }}
            className="gap-1.5"
          >
            <Plus className="size-3.5" aria-hidden="true" />
            <span>Save Current</span>
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={exporting}
            onClick={() => void handleExportAll()}
            className="gap-1.5"
          >
            <Download className="size-3.5" aria-hidden="true" />
            <span>{exporting ? "Exporting..." : "Export Backup"}</span>
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => fileInputRef.current?.click()}
            className="gap-1.5"
          >
            <Upload className="size-3.5" aria-hidden="true" />
            <span>Import Backup</span>
          </Button>
          <input
            ref={fileInputRef}
            type="file"
            accept="application/json,.json"
            className="hidden"
            aria-label="Import configuration backup file"
            onChange={(e) => void handleFileChange(e)}
          />
        </>
      }
      query={profilesQuery}
      loadingLabel="Loading saved profiles..."
      errorLabel="Unable to load saved profiles."
    >
      {showSaveForm && (
        <form onSubmit={handleSaveProfile} className="space-y-3 border-b border-border pb-4">
          <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
            <Field id="config-profile-name" label="Profile Name" className="flex-1">
              <Input
                id="config-profile-name"
                value={profileName}
                onChange={(e) => setProfileName(e.target.value)}
                placeholder="Hotel Travel"
                maxLength={48}
              />
            </Field>
            <div className="flex shrink-0 gap-2">
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setShowSaveForm(false);
                  setFormError(null);
                }}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={createMut.isPending}>
                {createMut.isPending ? "Saving..." : "Save Profile"}
              </Button>
            </div>
          </div>
          <FormError message={formError} className="font-medium" />
        </form>
      )}

      {pendingBackup && (
        <div className="space-y-3 border-b border-border pb-4 text-[0.8125rem]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="font-semibold text-foreground">Backup Ready: {pendingBackup.device_name}</div>
              <div className="text-muted-foreground">
                {summarizeConfigSnapshot(pendingBackup.snapshot)}
                {pendingBackup.profiles.length > 0
                  ? ` · ${pendingBackup.profiles.length} saved profile${pendingBackup.profiles.length === 1 ? "" : "s"}`
                  : ""}
              </div>
            </div>
            <Button type="button" variant="ghost" size="sm" onClick={() => setPendingBackup(null)}>
              Dismiss
            </Button>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              size="sm"
              disabled={restoreBackupMut.isPending}
              onClick={() =>
                onRequestConfirm({
                  title: "Restore Backup Settings?",
                  description: `Apply settings from "${pendingBackup.device_name}" and import ${pendingBackup.profiles.length} saved profile${pendingBackup.profiles.length === 1 ? "" : "s"}? Passwords and VPN keys stay unchanged.`,
                  confirmLabel: "Restore Settings",
                  onConfirm: async () => {
                    await restoreBackupMut.mutateAsync({
                      backup: pendingBackup,
                      restore_settings: true,
                      import_profiles: true,
                    });
                  },
                })
              }
            >
              Restore Settings &amp; Profiles
            </Button>
            {pendingBackup.profiles.length > 0 && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={restoreBackupMut.isPending}
                onClick={() =>
                  restoreBackupMut.mutate({
                    backup: pendingBackup,
                    restore_settings: false,
                    import_profiles: true,
                  })
                }
              >
                Import Profiles Only
              </Button>
            )}
          </div>
        </div>
      )}

      {data?.last_restored_at && (
        <p className="text-[0.8125rem] text-muted-foreground tabular-nums">
          Last restored {data.last_restored_at.slice(0, 10)} {formatTimeShort(data.last_restored_at)}
        </p>
      )}

      {profiles.length === 0 ? (
        <p className="py-2 text-sm text-muted-foreground">
          No saved profiles yet. Save your current setup or import a backup JSON file.
        </p>
      ) : (
        <div className="divide-y divide-border border-y border-border">
          {profiles.map((profile) => {
            const isLastRestored = data?.active_profile_id === profile.id;
            return (
              <div key={profile.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="truncate text-sm font-semibold text-foreground">{profile.name}</span>
                    {isLastRestored && <StatusBadge tone="good" label="Last Restored" />}
                  </div>
                  <div className="mt-0.5 text-[0.8125rem] text-muted-foreground">
                    {summarizeConfigSnapshot(profile.snapshot)}
                  </div>
                </div>
                <div className="flex shrink-0 flex-wrap items-center gap-2">
                  <Button
                    type="button"
                    variant={isLastRestored ? "secondary" : "default"}
                    size="sm"
                    disabled={restoreProfileMut.isPending}
                    onClick={() =>
                      onRequestConfirm({
                        title: `Restore "${profile.name}"?`,
                        description:
                          "Applies this profile's WAN, DNS, Adblock, power, battery, LCD, scheduler, and alert settings to the router.",
                        confirmLabel: "Restore",
                        onConfirm: async () => {
                          await restoreProfileMut.mutateAsync(profile.id);
                        },
                      })
                    }
                    className="gap-1.5"
                  >
                    <RotateCcw className="size-3.5" aria-hidden="true" />
                    <span>
                      {restoreProfileMut.isPending && restoreProfileMut.variables === profile.id
                        ? "Restoring..."
                        : "Restore"}
                    </span>
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    aria-label={`Export profile ${profile.name}`}
                    onClick={() => handleExportSingle(profile)}
                  >
                    <Download className="size-4" aria-hidden="true" />
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    disabled={deleteMut.isPending}
                    aria-label={`Delete profile ${profile.name}`}
                    onClick={() =>
                      onRequestConfirm({
                        title: "Delete Profile?",
                        description: `Remove saved profile "${profile.name}"? This cannot be undone.`,
                        confirmLabel: "Delete",
                        destructive: true,
                        onConfirm: async () => {
                          await deleteMut.mutateAsync(profile.id);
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
    </SectionCard>
  );
}
