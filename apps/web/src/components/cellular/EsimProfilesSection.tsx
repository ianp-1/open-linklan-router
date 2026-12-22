import { useQueryClient } from "@tanstack/react-query";
import { Check, Copy, Pencil, Trash2, X } from "lucide-react";
import { useState } from "react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, EsimProfile, EuiccInfo } from "@/api/types";
import { copyWithToast, QueryState, SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { safeEnumLabel } from "@/lib/sse";

const normIccid = (s: string) =>
  s
    .trim()
    .replace(/[Ff]+$/, "")
    .toLowerCase();
const sameIccid = (a: string, b: string) => {
  const na = normIccid(a);
  return na.length > 0 && na === normIccid(b);
};

type ProfileOp = "enable" | "disable" | "delete";

export function EsimProfilesSection({
  euicc,
  isLoading,
  isError,
  onRetry,
  onRequestConfirm,
  onToast,
}: {
  euicc?: EuiccInfo;
  isLoading: boolean;
  isError: boolean;
  onRetry: () => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const [editingIccid, setEditingIccid] = useState<string | null>(null);
  const [nicknameDraft, setNicknameDraft] = useState("");

  const profileOpMut = useApiMutation({
    mutationFn: ({ op, iccid }: { op: ProfileOp; iccid: string }) =>
      op === "enable"
        ? routerApi.enableEsimProfile(iccid)
        : op === "disable"
          ? routerApi.disableEsimProfile(iccid)
          : routerApi.deleteEsimProfile(iccid),
    invalidate: [["esim-euicc"], ["modem-apns"], ["status"], ["esim-notifications"]],
    onSuccess: (res, { op }) => {
      queryClient.setQueryData<EuiccInfo>(["esim-euicc"], (prev) => {
        if (!prev) return prev;
        if (op === "enable") {
          return {
            ...prev,
            active_iccid: res.iccid,
            profiles: prev.profiles.map((p) => ({
              ...p,
              state: sameIccid(p.iccid, res.iccid) ? "enabled" : "disabled",
            })),
          };
        }
        const active_iccid =
          prev.active_iccid && sameIccid(prev.active_iccid, res.iccid) ? null : prev.active_iccid;
        return {
          ...prev,
          active_iccid,
          profiles:
            op === "delete"
              ? prev.profiles.filter((p) => !sameIccid(p.iccid, res.iccid))
              : prev.profiles.map((p) => (sameIccid(p.iccid, res.iccid) ? { ...p, state: "disabled" } : p)),
        };
      });
      onToast(res.message);
    },
    onError: () => void queryClient.invalidateQueries({ queryKey: ["esim-euicc"] }),
    onToast,
    errorFallback: "Failed to update eSIM profile.",
  });

  const nicknameMut = useApiMutation({
    mutationFn: ({ iccid, nickname }: { iccid: string; nickname: string }) =>
      routerApi.setEsimNickname(iccid, nickname),
    onSuccess: (updated: EsimProfile) => {
      queryClient.setQueryData<EuiccInfo>(["esim-euicc"], (prev) =>
        prev
          ? { ...prev, profiles: prev.profiles.map((p) => (p.iccid === updated.iccid ? updated : p)) }
          : prev,
      );
      setEditingIccid(null);
      onToast("eSIM profile nickname updated.");
    },
    onToast,
    errorFallback: "Failed to rename profile.",
  });

  const profiles = euicc?.profiles ?? [];
  const busyOp = profileOpMut.isPending ? profileOpMut.variables : null;

  return (
    <SectionCard
      title="Slot 1 eSIM Profiles"
      headerRight={euicc?.single_flight_locked && <StatusBadge tone="warn" label="eUICC Busy" />}
      contentClassName="divide-y divide-border"
    >
      <QueryState
        isPending={isLoading}
        isError={isError}
        hasData={Boolean(euicc)}
        loadingLabel="Loading eUICC profiles on Slot 1…"
        errorLabel="Unable to load Slot 1 eSIM profiles."
        onRetry={onRetry}
      >
        {profiles.length === 0 ? (
          <p className="py-2 text-sm text-muted-foreground">
            No eSIM profiles installed on Slot 1. Download a profile using an LPA activation code above.
          </p>
        ) : (
          profiles.map((profile) => {
            const isEnabled = profile.state === "enabled";
            const isEditing = editingIccid === profile.iccid;
            const toggleOp: ProfileOp = isEnabled ? "disable" : "enable";
            const isTogglingThis = busyOp?.op === toggleOp && busyOp.iccid === profile.iccid;
            return (
              <div
                key={profile.iccid}
                className="flex flex-col gap-3 py-3.5 sm:flex-row sm:items-center sm:justify-between"
              >
                <div className="min-w-0 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="truncate text-sm font-semibold text-foreground">
                      {profile.nickname || profile.serviceProviderName}
                    </span>
                    <StatusBadge tone={isEnabled ? "good" : "neutral"} label={safeEnumLabel(profile.state)} />
                  </div>
                  <div className="break-all text-[0.8125rem] text-muted-foreground tabular-nums">
                    {profile.serviceProviderName} · ICCID{" "}
                    <span className="tabular-mono">{profile.iccidMasked}</span>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  {isEditing ? (
                    <>
                      <Input
                        value={nicknameDraft}
                        onChange={(e) => setNicknameDraft(e.target.value)}
                        aria-label="Profile nickname"
                        maxLength={64}
                        className="min-w-0 flex-1 sm:w-40 sm:flex-none"
                      />
                      <Button
                        type="button"
                        size="icon"
                        aria-label="Save nickname"
                        disabled={nicknameMut.isPending}
                        onClick={() =>
                          nicknameMut.mutate({ iccid: profile.iccid, nickname: nicknameDraft.trim() })
                        }
                      >
                        <Check className="size-4" aria-hidden="true" />
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="icon"
                        aria-label="Cancel rename"
                        disabled={nicknameMut.isPending}
                        onClick={() => {
                          setEditingIccid(null);
                          setNicknameDraft("");
                        }}
                      >
                        <X className="size-4" aria-hidden="true" />
                      </Button>
                    </>
                  ) : (
                    <>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => void copyWithToast(profile.iccid, "ICCID copied.", onToast)}
                        className="gap-1.5"
                      >
                        <Copy className="size-3.5" aria-hidden="true" />
                        <span>Copy ICCID</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        onClick={() => {
                          setEditingIccid(profile.iccid);
                          setNicknameDraft(profile.nickname ?? "");
                        }}
                        className="gap-1.5"
                      >
                        <Pencil className="size-3.5" aria-hidden="true" />
                        <span>Rename</span>
                      </Button>
                    </>
                  )}

                  <Button
                    type="button"
                    variant="outline"
                    disabled={profileOpMut.isPending}
                    onClick={() => profileOpMut.mutate({ op: toggleOp, iccid: profile.iccid })}
                  >
                    {isTogglingThis
                      ? isEnabled
                        ? "Disabling…"
                        : "Enabling…"
                      : isEnabled
                        ? "Disable"
                        : "Enable"}
                  </Button>

                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    disabled={profileOpMut.isPending || isEnabled}
                    aria-label={`Delete ${profile.serviceProviderName}`}
                    onClick={() =>
                      onRequestConfirm({
                        title: "Delete eSIM Profile?",
                        description: `Permanently remove ${profile.nickname || profile.serviceProviderName} (${profile.iccidMasked}) from Slot 1 eUICC? This cannot be undone.`,
                        confirmLabel: "Delete Profile",
                        destructive: true,
                        onConfirm: async () => {
                          await profileOpMut.mutateAsync({ op: "delete", iccid: profile.iccid });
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
          })
        )}
      </QueryState>
    </SectionCard>
  );
}
