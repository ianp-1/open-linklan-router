import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Compass, Radio, RotateCcw } from "lucide-react";
import { useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type {
  CellLockRat,
  ConfirmPrompt,
  FreshnessState,
  ModemBandsState,
  NrMode,
  RouterStatus,
} from "@/api/types";
import { SignalOptimizationSection } from "@/components/cellular/AutoPilotRfCard";
import { BandSelectionSection } from "@/components/cellular/BandSelectionSection";
import { type CellLockPrefill, CellLockSection } from "@/components/cellular/CellLockSection";
import { NeighborCellsSection } from "@/components/cellular/NeighborCellsCard";
import { ApnProfilesSection, PlmnScanSection } from "@/components/cellular/PlmnApnSection";
import { RfDiagnosticsSummary } from "@/components/cellular/RfDiagnosticsSummary";
import { SignalFinderDialog } from "@/components/cellular/SignalFinderDialog";
import { SignalSpectrumGauge } from "@/components/dashboard/DashboardVisuals";
import { SelectField, SwitchRow } from "@/components/form-primitives";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatServingRatLabel } from "@/lib/cellular";
import {
  formatCountdownClock,
  isRfAutoActionable,
  isThermalThrottled,
  rfAutoStateMeta,
  rfPresetLabel,
  thermalThrottleReasons,
  thermalThrottleSeverity,
} from "@/lib/rf";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

export function BandsRfTab({
  status,
  freshness = "live",
  onRequestConfirm,
  onToast,
}: {
  status?: RouterStatus;
  freshness?: FreshnessState;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const bandsQuery = useQuery({ queryKey: ["modem-bands"], queryFn: routerApi.getModemBands });
  const diagQuery = useQuery({
    queryKey: ["rf-diagnostics"],
    queryFn: routerApi.getRfDiagnostics,
    refetchInterval: 5_000,
  });
  const rfAutoQuery = useQuery({
    queryKey: ["rf-auto"],
    queryFn: routerApi.getRfAuto,
    refetchInterval: 5_000,
  });

  const [nrMode, setNrMode] = useState<NrMode>(status?.nr_mode ?? "sa_nsa");
  const [rollbackRemaining, setRollbackRemaining] = useState<number | null>(null);
  const [signalFinderOpen, setSignalFinderOpen] = useState(
    () => typeof window !== "undefined" && new URLSearchParams(window.location.search).get("finder") === "1",
  );
  const [prefillLock, setPrefillLock] = useState<CellLockPrefill | null>(null);

  useEffect(() => {
    if (typeof window === "undefined") return;
    const params = new URLSearchParams(window.location.search);
    if (params.get("finder") === "1") {
      params.delete("finder");
      const qs = params.toString();
      window.history.replaceState(null, "", `${window.location.pathname}${qs ? `?${qs}` : ""}`);
    }
  }, []);

  useEffect(() => {
    if (status?.nr_mode) setNrMode(status.nr_mode);
  }, [status?.nr_mode]);

  const serverRollbackArmed = Boolean(rfAutoQuery.data?.status.rollback_armed);
  const serverRollbackDeadline = rfAutoQuery.data?.status.rollback_deadline_s ?? null;
  useEffect(() => {
    if (!serverRollbackArmed || serverRollbackDeadline === null) return setRollbackRemaining(null);
    setRollbackRemaining(serverRollbackDeadline);
    const timer = window.setInterval(
      () => setRollbackRemaining((prev) => (prev !== null && prev > 0 ? prev - 1 : 0)),
      1000,
    );
    return () => window.clearInterval(timer);
  }, [serverRollbackArmed, serverRollbackDeadline]);

  const nrMut = useApiMutation({
    mutationFn: routerApi.setNrMode,
    invalidate: [["status"], ["rf-diagnostics"]],
    onSuccess: (res) => onToast(`5G NR mode set to ${safeEnumLabel(res.nr_mode)}.`),
    onError: () => status?.nr_mode && setNrMode(status.nr_mode),
    onToast,
    errorFallback: "Failed to update network mode.",
  });

  const dataMut = useApiMutation({
    mutationFn: routerApi.setMobileData,
    invalidate: [["status"]],
    onSuccess: () => onToast("Cellular data policy updated."),
    onToast,
    errorFallback: "Failed to update mobile data.",
  });

  const airplaneMut = useApiMutation({
    mutationFn: routerApi.setAirplaneMode,
    invalidate: [["status"], ["rf-diagnostics"], ["rf-auto"]],
    onSuccess: (res) => onToast(res.enabled ? "Cellular radio suspended." : "Cellular radio resumed."),
    onToast,
    errorFallback: "Failed to update airplane mode.",
  });

  const quickCellLockMut = useApiMutation({
    mutationFn: routerApi.setCellLock,
    invalidate: [["rf-diagnostics"], ["rf-auto"]],
    onSuccess: (locked) => {
      queryClient.setQueryData<ModemBandsState>(["modem-bands"], (prev) =>
        prev ? { ...prev, cell_lock: locked } : prev,
      );
      onToast(`Cell lock active on ${locked.rat} ARFCN ${locked.arfcn} PCI ${locked.pci}.`);
    },
    onToast,
    errorFallback: "Failed to apply cell lock.",
  });

  const handleOneClickCellLock = (target: {
    rat: CellLockRat;
    arfcn: number;
    pci: number;
    band: string | null;
  }) => {
    setPrefillLock({ rat: target.rat, arfcn: target.arfcn, pci: target.pci, seq: Date.now() });
    const bandSuffix = target.band ? ` (${target.band})` : "";
    onRequestConfirm({
      title: "Apply Physical Cell Lock?",
      description: `Lock modem to ${target.rat}${bandSuffix} ARFCN ${target.arfcn} / PCI ${target.pci} (mode 0). Incorrect parameters can drop cellular connectivity until unlocked.`,
      confirmLabel: "Lock Cell",
      destructive: true,
      onConfirm: async () => {
        await quickCellLockMut.mutateAsync({
          rat: target.rat,
          arfcn: target.arfcn,
          pci: target.pci,
          lock_mode: 0,
        });
      },
    });
  };

  const resetDefaultsMut = useApiMutation({
    mutationFn: routerApi.resetModemDefaults,
    invalidate: [["status"], ["rf-diagnostics"], ["rf-auto"]],
    onSuccess: (res) => {
      queryClient.setQueryData(["modem-bands"], res.bands);
      setNrMode(res.nr_mode);
      onToast("Radio defaults restored.");
    },
    onToast,
    errorFallback: "Failed to reset radio defaults.",
  });

  const bands = bandsQuery.data;
  const diag = diagQuery.data;
  const rfAuto = rfAutoQuery.data;
  const rfAutoMeta = rfAuto ? rfAutoStateMeta(rfAuto.status.state) : null;
  const throttled = isThermalThrottled(diag?.thermal_throttle);
  const throttleSeverity = thermalThrottleSeverity(diag?.thermal_throttle);
  const throttleReasons = thermalThrottleReasons(diag?.thermal_throttle);
  const hasRestrictedBands = Boolean(
    bands &&
      (bands.lte_bands.some((b) => b.supported && !b.enabled) ||
        bands.nr_bands.some((b) => b.supported && !b.enabled)),
  );
  const rfScore = diag?.rf_score ?? status?.rf_score ?? null;
  const caBandwidthMhz = diag?.ca_bandwidth_mhz ?? status?.ca_bandwidth_mhz ?? null;
  const headerBandText =
    [status?.network_mode, diag?.ca_summary ?? status?.ca_summary].filter(Boolean).join(" · ") || "--";
  const signalDetailsSummary =
    rfScore !== null
      ? caBandwidthMhz != null && caBandwidthMhz > 0
        ? `Score ${rfScore}/100 · ${caBandwidthMhz.toFixed(0)} MHz`
        : `Score ${rfScore}/100`
      : (diag?.ca_summary ?? status?.ca_summary ?? undefined);

  const servingRatLabel = formatServingRatLabel(status?.serving_rat);
  const servingMetrics = [
    ...(servingRatLabel ? [{ label: "Serving RAT", value: servingRatLabel, mono: true }] : []),
    ...(status?.serving_pci != null ? [{ label: "PCI", value: String(status.serving_pci), mono: true }] : []),
    ...(status?.serving_arfcn != null
      ? [{ label: "ARFCN", value: String(status.serving_arfcn), mono: true }]
      : []),
    ...(status?.lte_rsrp != null ? [{ label: "LTE RSRP", value: `${status.lte_rsrp} dBm`, mono: true }] : []),
    ...(status?.lte_sinr != null ? [{ label: "LTE SINR", value: `${status.lte_sinr} dB`, mono: true }] : []),
    ...(status?.nr_rsrp != null ? [{ label: "NR RSRP", value: `${status.nr_rsrp} dBm`, mono: true }] : []),
    ...(status?.nr_sinr != null ? [{ label: "NR SINR", value: `${status.nr_sinr} dB`, mono: true }] : []),
  ];

  return (
    <div className="space-y-5">
      <SectionCard
        icon={Radio}
        title="Cellular Signal"
        headerRight={
          <>
            <span className="text-[0.8125rem] text-muted-foreground tabular-nums">{headerBandText}</span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={status?.airplane_mode}
              onClick={() => setSignalFinderOpen(true)}
            >
              <Compass className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
              <span>Signal Finder</span>
            </Button>
          </>
        }
      >
        {status ? (
          <SignalSpectrumGauge
            rsrp={status.rsrp}
            signalQuality={status.signal_quality}
            airplaneMode={status.airplane_mode}
            freshness={freshness}
            networkMode={status.network_mode}
          />
        ) : (
          <p className="text-[0.8125rem] text-muted-foreground">Waiting for cellular signal telemetry…</p>
        )}

        {throttled && throttleSeverity && (
          <div
            role="alert"
            className={cn(
              "flex flex-wrap items-start gap-2.5 rounded-lg px-3 py-2.5 text-[0.8125rem]",
              throttleSeverity === "bad"
                ? "bg-status-bad-soft text-status-bad"
                : "bg-status-warn-soft text-status-warn",
            )}
          >
            <AlertTriangle className="mt-0.5 size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
            <div className="min-w-0 flex-1 space-y-0.5">
              <div className="font-semibold">
                Router is warm. Cellular speed is temporarily reduced to cool down.
              </div>
              {throttleReasons.length > 0 && (
                <div className="tabular-nums">{throttleReasons.join(" · ")}</div>
              )}
            </div>
          </div>
        )}

        {serverRollbackArmed && (
          <div
            role="status"
            className="flex flex-wrap items-center gap-2 rounded-lg bg-status-warn-soft px-3 py-2.5 text-[0.8125rem] font-medium text-status-warn tabular-nums"
          >
            <RotateCcw className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
            <span>
              {rollbackRemaining !== null
                ? `Testing new signal settings · Reverting in ${formatCountdownClock(rollbackRemaining)} if connection drops`
                : "Testing new signal settings · Verifying connection…"}
            </span>
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-2 border-y border-border py-3">
          <div className="flex items-center gap-1.5 text-sm font-medium text-foreground">
            <span>Automatic Signal Optimization</span>
            <InfoHint
              label="Automatic Signal Optimization"
              text="Runs in the background to pick the best bands, recover dropped connections, and undo changes that hurt signal. Customize in Advanced Radio Tools below."
            />
          </div>
          <div className="flex flex-wrap items-center gap-2 text-[0.8125rem]">
            {rfAuto && rfAuto.status.active_preset !== "auto" && (
              <span className="text-muted-foreground">{rfPresetLabel(rfAuto.status.active_preset)}</span>
            )}
            {rfAutoMeta && <StatusBadge tone={rfAutoMeta.tone} label={rfAutoMeta.label} />}
          </div>
        </div>

        <SelectField
          id="nr-mode-select"
          label="Network Mode"
          hint="Automatic picks the fastest available 5G or 4G network. Switch to 4G LTE Only if 5G reception is unstable."
          value={status ? nrMode : ""}
          disabled={nrMut.isPending || !status}
          onChange={(e) => {
            if (!e.target.value) return;
            const next = e.target.value as NrMode;
            setNrMode(next);
            nrMut.mutate(next);
          }}
        >
          {!status && (
            <option value="" disabled>
              Loading…
            </option>
          )}
          <option value="sa_nsa">Automatic (5G + 4G)</option>
          <option value="sa_only">5G Only (Standalone)</option>
          <option value="nsa_only">5G + 4G (Non-Standalone)</option>
          <option value="lte_only">4G LTE Only</option>
          <option value="lte_umts">4G / 3G</option>
          <option value="umts_only">3G Only</option>
        </SelectField>

        <div className="divide-y divide-border border-y border-border">
          <SwitchRow
            id="radio-mobile-data"
            label="Mobile Data"
            checked={status?.mobile_data_enabled ?? false}
            disabled={dataMut.isPending || !status}
            onCheckedChange={(checked) =>
              status &&
              dataMut.mutate({
                mobile_data_enabled: checked,
                data_roaming_enabled: status.data_roaming_enabled,
              })
            }
          />
          <SwitchRow
            id="radio-data-roaming"
            label="Data Roaming"
            checked={status?.data_roaming_enabled ?? false}
            disabled={dataMut.isPending || !status}
            onCheckedChange={(checked) =>
              status &&
              dataMut.mutate({
                mobile_data_enabled: status.mobile_data_enabled,
                data_roaming_enabled: checked,
              })
            }
          />
        </div>

        <div className="flex flex-wrap gap-2 pt-1">
          <Button
            type="button"
            variant="outline"
            disabled={airplaneMut.isPending || !status}
            onClick={() => {
              if (!status) return;
              const next = !status.airplane_mode;
              onRequestConfirm({
                title: next ? "Suspend Cellular Radio?" : "Resume Cellular Radio?",
                description: next
                  ? "Suspends the 5G/LTE radio while keeping Wi-Fi and USB reachable."
                  : "Restores cellular baseband registration.",
                confirmLabel: next ? "Suspend Radio" : "Resume Radio",
                destructive: next,
                onConfirm: async () => {
                  await airplaneMut.mutateAsync(next);
                },
              });
            }}
            className="w-full sm:w-auto"
          >
            {status?.airplane_mode ? "Resume Cellular Radio" : "Airplane Mode"}
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={resetDefaultsMut.isPending}
            onClick={() =>
              onRequestConfirm({
                title: "Reset Radio Defaults?",
                description:
                  "Disables airplane mode, enables mobile data, restores automatic 5G + 4G mode, clears cell lock, and re-enables all supported cellular bands.",
                confirmLabel: "Reset Radio Defaults",
                destructive: true,
                onConfirm: async () => {
                  await resetDefaultsMut.mutateAsync();
                },
              })
            }
            className="w-full sm:w-auto"
          >
            {resetDefaultsMut.isPending ? "Resetting…" : "Reset Radio Defaults"}
          </Button>
        </div>
      </SectionCard>

      <SectionCard title="Advanced Radio Tools" contentClassName="">
        <TechnicalDisclosure
          title="Signal Optimization"
          defaultOpen={false}
          summary={
            rfAuto
              ? !rfAuto.config.enabled
                ? "Off"
                : isRfAutoActionable(rfAuto.status.state) || rfAuto.status.active_preset === "auto"
                  ? rfAutoStateMeta(rfAuto.status.state).label
                  : rfPresetLabel(rfAuto.status.active_preset)
              : undefined
          }
          className="border-t-0 pt-0"
        >
          <SignalOptimizationSection
            data={rfAuto}
            isPending={rfAutoQuery.isPending}
            isError={rfAutoQuery.isError}
            airplaneMode={Boolean(status?.airplane_mode)}
            onRetry={() => void rfAutoQuery.refetch()}
            onRequestConfirm={onRequestConfirm}
            onToast={onToast}
          />
        </TechnicalDisclosure>

        <TechnicalDisclosure title="Live Signal Details" defaultOpen={false} summary={signalDetailsSummary}>
          <div className="space-y-4">
            <RfDiagnosticsSummary status={status} diagnostics={diag} hideThermalBanner />
            {servingMetrics.length > 0 && <KeyValueGrid items={servingMetrics} />}
          </div>
        </TechnicalDisclosure>

        <TechnicalDisclosure
          title="Nearby Cell Towers"
          defaultOpen={false}
          summary={
            bands?.cell_lock.locked ? "Locked" : diag ? `${(diag.cells ?? []).length} visible` : undefined
          }
        >
          <NeighborCellsSection
            cells={diag?.cells}
            cellLock={bands?.cell_lock}
            isPending={diagQuery.isPending}
            isError={diagQuery.isError}
            isFetching={diagQuery.isFetching}
            onRetry={() => void diagQuery.refetch()}
            onLockCell={handleOneClickCellLock}
          />
        </TechnicalDisclosure>

        <TechnicalDisclosure
          title="Cellular Band Selection"
          defaultOpen={false}
          summary={bands ? (hasRestrictedBands ? "Custom Mask" : "All Bands") : undefined}
        >
          <BandSelectionSection
            bands={bands}
            isPending={bandsQuery.isPending}
            isError={bandsQuery.isError}
            onRetry={() => void bandsQuery.refetch()}
            onRequestConfirm={onRequestConfirm}
            onToast={onToast}
          />
        </TechnicalDisclosure>

        <TechnicalDisclosure title="APN Profiles" defaultOpen={false}>
          <ApnProfilesSection onRequestConfirm={onRequestConfirm} onToast={onToast} />
        </TechnicalDisclosure>

        <TechnicalDisclosure
          title="Physical Cell Lock & Carrier Code (USSD)"
          defaultOpen={false}
          summary={
            bands
              ? bands.cell_lock.locked
                ? `Locked (${bands.cell_lock.rat} PCI ${bands.cell_lock.pci})`
                : "Unlocked"
              : undefined
          }
        >
          <CellLockSection
            bands={bands}
            prefillLock={prefillLock}
            isLoading={bandsQuery.isPending}
            isError={bandsQuery.isError}
            onRetry={() => void bandsQuery.refetch()}
            onRequestConfirm={onRequestConfirm}
            onToast={onToast}
          />
        </TechnicalDisclosure>

        <TechnicalDisclosure title="Carrier PLMN Scan" defaultOpen={false}>
          <PlmnScanSection onToast={onToast} />
        </TechnicalDisclosure>
      </SectionCard>

      <SignalFinderDialog
        open={signalFinderOpen}
        onOpenChange={setSignalFinderOpen}
        status={status}
        onToast={onToast}
      />
    </div>
  );
}
