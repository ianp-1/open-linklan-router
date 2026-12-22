import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Copy, CreditCard } from "lucide-react";
import { useState } from "react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, EuiccInfo } from "@/api/types";
import { EsimAutoFailoverCard } from "@/components/cellular/EsimAutoFailoverCard";
import { EsimDownloadSection } from "@/components/cellular/EsimDownloadSection";
import { EsimProfilesSection } from "@/components/cellular/EsimProfilesSection";
import { copyWithToast, KeyValueGrid, QueryState, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes } from "@/lib/format";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

function EuiccHardwareDetails({
  info,
  onToast,
}: {
  info: NonNullable<EuiccInfo["euicc_info2"]>;
  onToast: (msg: string) => void;
}) {
  const fields = [
    ...(info.svn ? [{ label: "SVN", value: info.svn, mono: true }] : []),
    ...(info.profile_version ? [{ label: "Profile Version", value: info.profile_version, mono: true }] : []),
    ...(info.firmware_version
      ? [{ label: "Firmware Version", value: info.firmware_version, mono: true }]
      : []),
    ...(info.pp_version ? [{ label: "PP Version", value: info.pp_version, mono: true }] : []),
    ...(info.sas_accreditation
      ? [{ label: "SAS Accreditation", value: info.sas_accreditation, mono: true }]
      : []),
    ...(info.free_nvm_bytes != null
      ? [{ label: "Free NVM", value: formatBytes(info.free_nvm_bytes), mono: true }]
      : []),
    ...(info.free_ram_bytes != null
      ? [{ label: "Free RAM", value: formatBytes(info.free_ram_bytes), mono: true }]
      : []),
    ...(info.ci_key_count != null
      ? [{ label: "CI Keys", value: String(info.ci_key_count), mono: true }]
      : []),
  ];
  const rawPayloads = [
    { label: "EUICCInfo1 (BF20)", toast: "EUICCInfo1 hex copied.", hex: info.raw_info1_hex },
    { label: "EUICCInfo2 (BF22)", toast: "EUICCInfo2 hex copied.", hex: info.raw_info2_hex },
  ].filter((item): item is { label: string; toast: string; hex: string } => Boolean(item.hex));
  if (fields.length === 0 && rawPayloads.length === 0) return null;

  return (
    <div className="space-y-4">
      {fields.length > 0 && (
        <KeyValueGrid
          items={fields}
          className="grid grid-cols-2 gap-4 text-[0.8125rem] tabular-nums sm:grid-cols-4"
        />
      )}
      {rawPayloads.length > 0 && (
        <TechnicalDisclosure
          title="Raw Hex Payloads"
          className={fields.length === 0 ? "border-t-0 pt-0" : ""}
        >
          <div className="space-y-3 text-[0.8125rem]">
            {rawPayloads.map((p) => (
              <div key={p.label} className="space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium text-foreground">{p.label}</span>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => void copyWithToast(p.hex, p.toast, onToast)}
                    className="gap-1.5"
                  >
                    <Copy className="size-3.5" aria-hidden="true" />
                    <span>Copy</span>
                  </Button>
                </div>
                <pre className="max-h-24 overflow-auto break-all rounded-md bg-muted/40 p-2 text-muted-foreground tabular-mono whitespace-pre-wrap">
                  {p.hex}
                </pre>
              </div>
            ))}
          </div>
        </TechnicalDisclosure>
      )}
    </div>
  );
}

function CarrierSyncReceipts({ onToast }: { onToast: (msg: string) => void }) {
  const notifQuery = useQuery({ queryKey: ["esim-notifications"], queryFn: routerApi.getEsimNotifications });
  const flushMut = useApiMutation({
    mutationFn: routerApi.flushEsimNotifications,
    invalidate: [["esim-notifications"], ["esim-euicc"]],
    onSuccess: (res) => onToast(`Flushed ${res.flushed} notifications (${res.remaining} remaining).`),
    onToast,
    errorFallback: "Failed to flush notifications.",
  });
  const notifications = notifQuery.data?.notifications ?? [];

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-[0.8125rem] text-muted-foreground">
          Carrier install, enable, and delete receipts sync automatically in the background.
        </p>
        <Button
          type="button"
          variant="outline"
          disabled={flushMut.isPending || notifications.length === 0}
          onClick={() => flushMut.mutate()}
        >
          {flushMut.isPending ? "Syncing…" : "Sync Now"}
        </Button>
      </div>
      <div className="divide-y divide-border">
        <QueryState
          isPending={notifQuery.isPending}
          isError={notifQuery.isError}
          hasData={Boolean(notifQuery.data)}
          loadingLabel="Loading carrier notifications…"
          errorLabel="Unable to load carrier notifications."
          onRetry={() => void notifQuery.refetch()}
        >
          {notifications.length === 0 ? (
            <p className="py-2 text-sm text-muted-foreground">All carrier receipts are synced.</p>
          ) : (
            notifications.map((n) => (
              <div
                key={n.seq_number}
                className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-[0.8125rem]"
              >
                <div className="min-w-0">
                  <span className="font-medium text-foreground tabular-nums">
                    #{n.seq_number} · {safeEnumLabel(n.profile_management_operation)}
                  </span>
                  <span className="ml-2 break-all text-muted-foreground tabular-mono">
                    {n.notification_address} · {n.iccid_masked ?? "--"}
                  </span>
                </div>
                <span className="shrink-0 text-muted-foreground tabular-nums">
                  {n.pending ? `Pending (${n.attempts} attempts)` : "Sent"}
                </span>
              </div>
            ))
          )}
        </QueryState>
      </div>
    </div>
  );
}

export function EsimSimTab({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const simSlotQuery = useQuery({ queryKey: ["modem-sim-slot"], queryFn: routerApi.getSimSlot });
  const euiccQuery = useQuery({ queryKey: ["esim-euicc"], queryFn: routerApi.getEuicc });
  const [activationCode, setActivationCode] = useState("");

  const slotMut = useApiMutation({
    mutationFn: (slot: 0 | 1) => routerApi.setSimSlot(slot),
    cacheKey: ["modem-sim-slot"],
    invalidate: [["status"], ["esim-euicc"], ["esim-notifications"]],
    onSuccess: (updated) => onToast(`Active SIM path switched to Slot ${updated.slot}.`),
    onToast,
    errorFallback: "Failed to switch SIM slot.",
  });

  const simSlot = simSlotQuery.data;
  const euicc = euiccQuery.data;
  const activeSlot = simSlot?.slot;
  const slotOptions = simSlot
    ? [
        {
          slot: 1 as const,
          title: "Built-in eSIM (Slot 1)",
          sub: simSlot.euicc_present ? "Ready" : "Unavailable",
        },
        {
          slot: 0 as const,
          title: "Slot 0 · Physical SIM",
          sub: simSlot.physical_sim_present ? "SIM Inserted" : "Empty Tray",
        },
      ]
    : [];

  return (
    <div className="space-y-5">
      <div className="grid grid-cols-1 items-stretch gap-5 lg:grid-cols-2">
        <SectionCard
          icon={CreditCard}
          title="SIM Slot & eSIM"
          hint="Choose whether the router uses its built-in digital eSIM (Slot 1) or a physical nano-SIM card (Slot 0)."
          hintLabel="SIM slot and eSIM"
          className="h-full"
          contentClassName="flex-1 space-y-4"
          headerRight={
            activeSlot !== undefined && (
              <StatusBadge tone="good" label={`Slot ${activeSlot} Active`} className="tabular-nums" />
            )
          }
          footerClassName="gap-3 text-[0.8125rem]"
          footer={
            euicc && (
              <>
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5 text-muted-foreground">
                    <span>eSIM Chip ID (EID)</span>
                    <InfoHint
                      label="EID"
                      text="Your router's unique 32-digit eSIM hardware identifier. Carriers may ask for this when issuing an eSIM."
                    />
                  </div>
                  <div className="truncate font-medium text-foreground tabular-mono">{euicc.eid_masked}</div>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => void copyWithToast(euicc.eid, "32-digit EID copied.", onToast)}
                  className="shrink-0 gap-1.5"
                >
                  <Copy className="size-3.5" aria-hidden="true" />
                  <span>Copy Full EID</span>
                </Button>
              </>
            )
          }
        >
          <QueryState
            isError={simSlotQuery.isError}
            hasData={Boolean(simSlot)}
            errorLabel="Unable to read active SIM slot."
            onRetry={() => void simSlotQuery.refetch()}
          >
            <fieldset className="divide-y divide-border border-t border-border">
              <legend className="sr-only">Active SIM slot</legend>
              {slotOptions.map((opt) => {
                const selected = activeSlot === opt.slot;
                return (
                  <label
                    key={opt.slot}
                    className="flex min-h-11 cursor-pointer items-center justify-between gap-3 py-3 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring"
                  >
                    <input
                      type="radio"
                      name="active-sim-slot"
                      value={opt.slot}
                      checked={selected}
                      disabled={slotMut.isPending}
                      onChange={() => slotMut.mutate(opt.slot)}
                      className="sr-only"
                    />
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-foreground">{opt.title}</div>
                      <div className="text-[0.8125rem] text-muted-foreground">{opt.sub}</div>
                    </div>
                    <span
                      className={cn(
                        "inline-flex shrink-0 items-center gap-1.5 text-[0.8125rem] font-medium",
                        selected ? "text-primary-text" : "text-muted-foreground",
                      )}
                    >
                      {selected && <Check className="size-4" strokeWidth={2} aria-hidden="true" />}
                      <span>{selected ? "Active" : "Select"}</span>
                    </span>
                  </label>
                );
              })}
            </fieldset>
          </QueryState>
        </SectionCard>

        <EsimDownloadSection
          activationCode={activationCode}
          onActivationCodeChange={setActivationCode}
          onToast={onToast}
        />
      </div>

      <EsimProfilesSection
        euicc={euicc}
        isLoading={euiccQuery.isPending}
        isError={euiccQuery.isError}
        onRetry={() => void queryClient.invalidateQueries({ queryKey: ["esim-euicc"] })}
        onRequestConfirm={onRequestConfirm}
        onToast={onToast}
      />

      <EsimAutoFailoverCard onRequestConfirm={onRequestConfirm} onToast={onToast} />

      <Card>
        <CardContent className="space-y-1">
          {euicc?.euicc_info2 && (
            <TechnicalDisclosure
              title="eUICC Hardware Info"
              summary={euicc.euicc_info2.firmware_version ?? euicc.euicc_info2.svn ?? "EUICCInfo2"}
              className="border-t-0 pt-0"
            >
              <EuiccHardwareDetails info={euicc.euicc_info2} onToast={onToast} />
            </TechnicalDisclosure>
          )}
          <TechnicalDisclosure
            title="Carrier Sync Receipts (Auto)"
            className={euicc?.euicc_info2 ? "" : "border-t-0 pt-0"}
          >
            <CarrierSyncReceipts onToast={onToast} />
          </TechnicalDisclosure>
        </CardContent>
      </Card>
    </div>
  );
}
