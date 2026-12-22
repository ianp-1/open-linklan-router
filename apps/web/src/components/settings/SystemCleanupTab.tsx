import { useQuery } from "@tanstack/react-query";
import { Cpu } from "lucide-react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, DebloatTarget } from "@/api/types";
import { SwitchRow } from "@/components/form-primitives";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";

const TARGET_NOTES: Record<string, string> = {
  zygote_secondary:
    "Stops unused 32-bit Android Zygote via RAM-only ctl.stop. 64-bit services unaffected; restored on reboot or uninstall.",
  "vendor.vibrator-default":
    "Stops unused MediaTek Vibrator HAL via RAM-only ctl.stop (LA7-5G has no physical vibration motor).",
};

export function SystemCleanupTab({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const debloatQuery = useQuery({ queryKey: ["system-debloat"], queryFn: routerApi.getDebloat });

  const debloatMut = useApiMutation({
    mutationFn: routerApi.updateDebloat,
    cacheKey: ["system-debloat"],
    invalidate: [["status"]],
    onSuccess: (updated) =>
      onToast(`Optimization updated (${updated.reclaimed_pss_mb.toFixed(1)} MB RAM freed).`),
    onToast,
    errorFallback: "Failed to update debloat target.",
  });

  const togglePreset = (tier: 1 | 2, nextEnabled: boolean) => {
    if (tier === 2 && nextEnabled) {
      return onRequestConfirm({
        title: "Replace Stock Display & Suspend Bluetooth?",
        description:
          "Turns off stock factory UI and idle Bluetooth services to free memory while keeping core cellular routing active. Reversible anytime.",
        confirmLabel: "Apply Cleanup",
        destructive: true,
        onConfirm: () => debloatMut.mutate({ tier2_enabled: true }),
      });
    }
    debloatMut.mutate(tier === 1 ? { tier1_enabled: nextEnabled } : { tier2_enabled: nextEnabled });
  };

  const toggleTarget = (target: DebloatTarget, nextDisabled: boolean) => {
    if (nextDisabled && (target.warning || target.tier >= 2)) {
      return onRequestConfirm({
        title: `Disable ${target.title}?`,
        description:
          target.warning ??
          `Suspends ${target.title} to free about ${target.pss_mb.toFixed(1)} MB RAM. Changes are reversible.`,
        confirmLabel: "Disable Target",
        destructive: true,
        onConfirm: () => debloatMut.mutate({ target_id: target.id, disabled: true }),
      });
    }
    debloatMut.mutate({ target_id: target.id, disabled: nextDisabled });
  };

  const debloat = debloatQuery.data;

  return (
    <SectionCard
      icon={Cpu}
      title="Reversible Stock Debloat"
      hint="Safely pauses unneeded built-in factory apps to free memory. You can re-enable anything at any time."
      headerRight={
        <StatusBadge
          tone={debloat && debloat.reclaimed_pss_mb > 0 ? "good" : "neutral"}
          label={debloat ? `${debloat.reclaimed_pss_mb.toFixed(1)} MB RAM freed` : "--"}
          className="tabular-nums"
        />
      }
      query={debloatQuery}
      loadingLabel="Loading cleanup presets…"
      errorLabel="Unable to load cleanup targets."
    >
      <div className="grid grid-cols-1 divide-y divide-border border-y border-border md:grid-cols-2 md:divide-x md:divide-y-0">
        {(debloat?.presets ?? []).map((p) => (
          <SwitchRow
            key={p.tier}
            id={`debloat-preset-${p.tier}`}
            label={p.name}
            description={<span className="tabular-nums">~{p.estimated_pss_mb.toFixed(0)} MB est.</span>}
            hint={p.description}
            checked={p.enabled}
            disabled={debloatMut.isPending}
            onCheckedChange={(checked) => togglePreset(p.tier, checked)}
            className="py-3.5 md:px-5 md:first:pl-0 md:last:pr-0"
          />
        ))}
      </div>

      <TechnicalDisclosure title="Advanced: Individual Services" className="border-t-0 pt-0">
        {(debloat?.targets ?? []).length === 0 ? (
          <p className="py-2 text-sm text-muted-foreground">No individual targets listed.</p>
        ) : (
          <div className="divide-y divide-border">
            {(debloat?.targets ?? []).map((target) => (
              <SwitchRow
                key={target.id}
                id={`debloat-target-${target.id}`}
                label={
                  <div className="flex flex-wrap items-center gap-2">
                    <span>{target.title}</span>
                    <Badge>{target.tier === 3 ? "Tier 3 Opt-In" : `Tier ${target.tier}`}</Badge>
                    <Badge>{target.kind === "init_service" ? "Init Service" : "APK"}</Badge>
                    <span className="text-[0.8125rem] font-normal text-muted-foreground tabular-nums">
                      ~{target.pss_mb.toFixed(1)} MB
                    </span>
                    <StatusBadge
                      tone={target.disabled ? "good" : "neutral"}
                      label={target.disabled ? "Paused" : "Running"}
                    />
                  </div>
                }
                description={
                  <>
                    <div className="break-all font-mono">{target.id}</div>
                    {(target.warning ?? TARGET_NOTES[target.id]) && (
                      <p>{target.warning ?? TARGET_NOTES[target.id]}</p>
                    )}
                  </>
                }
                checked={target.disabled}
                disabled={debloatMut.isPending || !target.reversible}
                onCheckedChange={(checked) => toggleTarget(target, checked)}
              />
            ))}
          </div>
        )}
      </TechnicalDisclosure>
    </SectionCard>
  );
}
