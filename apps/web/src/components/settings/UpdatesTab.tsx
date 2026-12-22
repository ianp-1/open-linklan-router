import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, CheckCircle2, RefreshCw, RotateCcw } from "lucide-react";
import { useEffect, useState } from "react";
import { ApiRequestError, routerApi } from "@/api/client";
import type { ConfirmPrompt, OtaChannel, OtaProgressPhase, OtaStatus } from "@/api/types";
import ConfirmDialog from "@/components/ConfirmDialog";
import { SelectField } from "@/components/form-primitives";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";

export interface OtaProgressView {
  phase: OtaProgressPhase;
  heading: string;
  detail: string;
  percent: number;
  bytesText: string | null;
  tone: "primary" | "good";
}

const PHASE_DETAIL: Record<Exclude<OtaProgressPhase, "verifying_boot">, string> = {
  checking: "Verifying signed manifest…",
  downloading: "Downloading firmware…",
  verifying: "Verifying SHA-256 and staging slot…",
  restarting: "Restarting into new slot…",
  complete: "Restart complete. Your router is running the new version.",
  failed: "Update failed.",
};

const defaultPhaseDetail = (phase: OtaProgressPhase, remainingS: number) =>
  phase === "verifying_boot"
    ? `Verifying update (${remainingS}s remaining). Your router will automatically revert if anything goes wrong.`
    : PHASE_DETAIL[phase];

export function deriveOtaProgressView({
  ota,
  installingTarget,
  completedVersion,
}: {
  ota?: OtaStatus;
  installingTarget: { version: string; restarting: boolean } | null;
  completedVersion: string | null;
}): OtaProgressView | null {
  if (completedVersion) {
    return {
      phase: "complete",
      heading: `Updated to OpenLinklan v${completedVersion}`,
      detail: PHASE_DETAIL.complete,
      percent: 100,
      bytesText: null,
      tone: "good",
    };
  }
  const prog = ota?.progress;
  if (prog && prog.phase !== "failed" && prog.phase !== "complete") {
    const target =
      prog.target_version ?? installingTarget?.version ?? ota?.pending_version ?? ota?.current_version ?? "";
    const showBytes = prog.total_bytes > 0 && (prog.phase === "downloading" || prog.phase === "verifying");
    return {
      phase: prog.phase,
      heading: target ? `Installing OpenLinklan v${target}` : "Installing Update",
      detail: prog.detail ?? defaultPhaseDetail(prog.phase, ota?.trial_seconds_remaining ?? 0),
      percent: Math.max(0, Math.min(100, Math.round(prog.percent))),
      bytesText: showBytes
        ? `${formatBytes(prog.bytes_downloaded)} / ${formatBytes(prog.total_bytes)}`
        : null,
      tone: "primary",
    };
  }
  if (installingTarget) {
    const restarting = installingTarget.restarting;
    return {
      phase: restarting ? "restarting" : "checking",
      heading: `Installing OpenLinklan v${installingTarget.version}`,
      detail: restarting ? PHASE_DETAIL.restarting : PHASE_DETAIL.checking,
      percent: restarting ? 94 : 3,
      bytesText: null,
      tone: "primary",
    };
  }
  if (ota?.trial_active) {
    const rem = Math.max(0, Math.min(60, ota.trial_seconds_remaining));
    return {
      phase: "verifying_boot",
      heading: `Installing OpenLinklan v${ota.pending_version ?? ota.current_version}`,
      detail: defaultPhaseDetail("verifying_boot", ota.trial_seconds_remaining),
      percent: Math.max(94, Math.min(99, 94 + Math.round(((60 - rem) / 60) * 5))),
      bytesText: null,
      tone: "primary",
    };
  }
  return null;
}

export function UpdatesTab({
  ota: initialOta,
  onToast,
}: {
  ota?: OtaStatus;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const [installingTarget, setInstallingTarget] = useState<{ version: string; restarting: boolean } | null>(
    null,
  );
  const [completedVersion, setCompletedVersion] = useState<string | null>(null);
  const [confirmPrompt, setConfirmPrompt] = useState<ConfirmPrompt | null>(null);
  const [selectedChannel, setSelectedChannel] = useState<OtaChannel | null>(null);

  const otaQuery = useQuery({
    queryKey: ["ota-status"],
    queryFn: routerApi.getOtaStatus,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const data = otaQuery.data ?? initialOta;
  const effectiveChannel: OtaChannel = selectedChannel ?? data?.channel ?? "stable";
  const checkQuery = useQuery({
    queryKey: ["ota-check", effectiveChannel],
    queryFn: () => routerApi.checkOta({ channel: effectiveChannel }),
    enabled: !data?.trial_active && !installingTarget,
    staleTime: 60_000,
  });

  const checkResult = checkQuery.data;
  const manifest = checkResult?.latest_manifest;
  const currentVersion = data?.current_version ?? checkResult?.current_version ?? null;
  const bootStubBlocked =
    Boolean(data?.boot_stub_update_required) || checkResult?.boot_stub_compatible === false;

  const applyMut = useMutation({
    mutationFn: (targetVersion: string) => {
      setCompletedVersion(null);
      setInstallingTarget({ version: targetVersion, restarting: false });
      return routerApi.applyOta({
        channel: manifest?.channel ?? effectiveChannel,
        version: manifest?.version ?? null,
        build_seq: manifest?.build_seq ?? null,
      });
    },
    onSuccess: (next, targetVersion) => {
      queryClient.setQueryData(["ota-status"], next);
      setInstallingTarget({ version: next.pending_version ?? targetVersion, restarting: true });
      onToast("Update staged. Restarting router…");
    },
    onError: (err) => {
      if (err instanceof ApiRequestError && err.status >= 400) {
        setInstallingTarget(null);
        return onToast(err.message);
      }
      setInstallingTarget((prev) => (prev ? { ...prev, restarting: true } : null));
    },
  });

  const rollbackMut = useApiMutation({
    mutationFn: routerApi.rollbackOta,
    cacheKey: ["ota-status"],
    invalidate: [["ota-check"], ["bootstrap"], ["status"]],
    onSuccess: (next) => onToast(`Rollback initiated to slot ${next.active_slot.toUpperCase()}.`),
    onToast,
    errorFallback: "Failed to initiate rollback.",
  });

  const shouldPollRestart = Boolean(installingTarget?.restarting || data?.trial_active);
  const pollTargetVersion = installingTarget?.version ?? data?.pending_version ?? null;

  useEffect(() => {
    if (!shouldPollRestart || !pollTargetVersion) return;
    let cancelled = false;
    const poll = async () => {
      try {
        const fetched = await routerApi.getOtaStatus();
        if (cancelled) return;
        queryClient.setQueryData(["ota-status"], fetched);
        if (!fetched.trial_active && fetched.current_version === pollTargetVersion) {
          setInstallingTarget(null);
          setCompletedVersion(fetched.current_version);
          for (const k of ["ota-check", "bootstrap", "status"])
            void queryClient.invalidateQueries({ queryKey: [k] });
          onToast(`Updated to OpenLinklan v${fetched.current_version}.`);
        } else if (!fetched.trial_active && fetched.last_rollback_reason) {
          setInstallingTarget(null);
          onToast(`Update rolled back: ${fetched.last_rollback_reason}`);
        }
      } catch {
        // Ignore transient disconnects while the agent restarts into the new slot.
      }
    };
    const timer = window.setInterval(() => void poll(), 1500);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [onToast, pollTargetVersion, queryClient, shouldPollRestart]);

  const progressView = deriveOtaProgressView({ ota: data, installingTarget, completedVersion });
  const inactiveSlot = data?.active_slot === "a" ? "b" : "a";
  const inactiveVersion = data?.active_slot === "a" ? data?.slot_b_version : data?.slot_a_version;

  return (
    <div className="space-y-5">
      {bootStubBlocked && (
        <div
          role="alert"
          className="flex items-start gap-3 rounded-lg border border-status-bad/30 bg-status-bad-soft px-4 py-3 text-[0.8125rem] font-medium text-status-bad"
        >
          <AlertTriangle className="mt-0.5 size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
          <span className="tabular-nums">
            Router helper app v{data?.boot_stub_version ?? "?"} is below required v
            {manifest?.min_boot_stub_version ?? data?.min_boot_stub_version ?? "?"}. Update the helper app
            before installing.
          </span>
        </div>
      )}

      {data?.last_rollback_reason && (
        <div
          role="status"
          className="flex items-start gap-3 rounded-lg border border-status-warn/30 bg-status-warn-soft px-4 py-3 text-[0.8125rem] font-medium text-status-warn"
        >
          <RotateCcw className="mt-0.5 size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
          <span>Last rollback reason: {data.last_rollback_reason}</span>
        </div>
      )}

      <SectionCard
        icon={progressView?.tone === "good" ? CheckCircle2 : RefreshCw}
        title="Software Update"
        hint="Installs signed firmware to the inactive slot and automatically rolls back if health checks fail."
        headerRight={
          progressView && (
            <StatusBadge
              tone={progressView.phase === "complete" ? "good" : "warn"}
              label={progressView.phase === "complete" ? "Updated" : `${progressView.percent}%`}
              className="tabular-nums"
            />
          )
        }
      >
        <div className="border-b border-border pb-4">
          <SelectField
            id="ota-release-channel"
            label="Release Channel"
            fieldClassName="w-full sm:w-56"
            value={effectiveChannel}
            disabled={Boolean(installingTarget) || Boolean(data?.trial_active)}
            onChange={(e) => setSelectedChannel(e.target.value === "beta" ? "beta" : "stable")}
          >
            <option value="stable">Stable (Recommended)</option>
            <option value="beta">Beta (Pre-release)</option>
          </SelectField>
        </div>

        {progressView ? (
          <div className="space-y-3">
            <div className="space-y-1">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <div className="text-sm font-semibold text-foreground tabular-nums">
                  {progressView.heading}
                </div>
                <span className="text-[0.8125rem] font-medium text-muted-foreground tabular-nums">
                  {progressView.percent}%
                </span>
              </div>
              <p className="text-[0.8125rem] text-pretty text-muted-foreground tabular-nums">
                {progressView.detail}
              </p>
            </div>
            <div
              role="progressbar"
              aria-label={progressView.heading}
              aria-valuenow={progressView.percent}
              aria-valuemin={0}
              aria-valuemax={100}
              className="h-2.5 w-full overflow-hidden rounded-full bg-muted"
            >
              <div
                className={cn(
                  "h-full w-full origin-left rounded-full transition-transform duration-200 ease-out",
                  progressView.tone === "good" ? "bg-status-good" : "bg-primary",
                )}
                style={{ transform: `scaleX(${progressView.percent / 100})` }}
              />
            </div>
            {progressView.bytesText && (
              <div className="text-[0.8125rem] text-muted-foreground tabular-nums">
                {progressView.bytesText}
              </div>
            )}
            {progressView.phase === "complete" && (
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setCompletedVersion(null);
                  void checkQuery.refetch();
                }}
              >
                Check for Updates
              </Button>
            )}
          </div>
        ) : checkQuery.isPending && !checkResult ? (
          <div className="space-y-1.5">
            <div className="text-sm font-semibold text-foreground tabular-nums">
              {currentVersion ? `OpenLinklan v${currentVersion}` : "OpenLinklan"}
            </div>
            <div className="flex items-center gap-2 text-[0.8125rem] text-muted-foreground">
              <RefreshCw
                className="size-3.5 motion-safe:animate-spin"
                strokeWidth={1.75}
                aria-hidden="true"
              />
              <span>Checking for Update...</span>
            </div>
          </div>
        ) : checkResult?.update_available && manifest ? (
          <div className="space-y-4">
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="text-sm font-semibold text-foreground tabular-nums">
                  OpenLinklan v{manifest.version}
                </div>
                <Badge className="tabular-nums">{formatBytes(manifest.binary_size)}</Badge>
              </div>
              <p className="text-[0.8125rem] text-pretty text-muted-foreground tabular-nums">
                {currentVersion ? `Currently installed: v${currentVersion}. ` : ""}Your router will restart
                briefly during installation.
              </p>
            </div>
            <Button
              type="button"
              disabled={applyMut.isPending || bootStubBlocked}
              onClick={() => applyMut.mutate(manifest.version)}
              className="w-full sm:w-auto"
            >
              {applyMut.isPending ? "Installing..." : "Download and Install"}
            </Button>
          </div>
        ) : (
          <div className="space-y-3">
            {checkQuery.isError && !checkResult ? (
              <p className="text-[0.8125rem] text-status-bad">Unable to check for software updates.</p>
            ) : (
              <div className="space-y-1">
                <div className="text-sm font-semibold text-foreground tabular-nums">
                  {currentVersion ? `OpenLinklan v${currentVersion}` : "OpenLinklan"}
                </div>
                <p className="text-[0.8125rem] text-pretty text-muted-foreground">
                  Your router is up to date.
                </p>
              </div>
            )}
            <Button
              type="button"
              variant="outline"
              disabled={checkQuery.isFetching}
              onClick={() => void checkQuery.refetch()}
            >
              Check for Updates
            </Button>
          </div>
        )}
      </SectionCard>

      {data && (
        <SectionCard
          icon={RotateCcw}
          title="Slot Rollback"
          headerRight={<Badge className="tabular-mono">Active Slot {data.active_slot.toUpperCase()}</Badge>}
          contentClassName="flex flex-wrap items-center justify-between gap-3"
        >
          <div className="text-[0.8125rem] text-muted-foreground tabular-nums">
            Revert to inactive slot {inactiveSlot.toUpperCase()}
            {inactiveVersion ? ` (v${inactiveVersion})` : ""} and restart the agent.
          </div>
          <Button
            type="button"
            variant="outline"
            disabled={rollbackMut.isPending || Boolean(installingTarget)}
            onClick={() =>
              setConfirmPrompt({
                title: `Rollback to Slot ${inactiveSlot.toUpperCase()}?`,
                description: `Reverts the router from slot ${data.active_slot.toUpperCase()}${currentVersion ? ` (v${currentVersion})` : ""} back to slot ${inactiveSlot.toUpperCase()}${inactiveVersion ? ` (v${inactiveVersion})` : ""}. The agent will restart briefly.`,
                confirmLabel: "Rollback Now",
                destructive: true,
                onConfirm: async () => {
                  await rollbackMut.mutateAsync();
                },
              })
            }
            className="gap-1.5"
          >
            <RotateCcw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>{rollbackMut.isPending ? "Rolling Back..." : "Manual Rollback"}</span>
          </Button>
        </SectionCard>
      )}

      <ConfirmDialog prompt={confirmPrompt} onClose={() => setConfirmPrompt(null)} />
    </div>
  );
}
