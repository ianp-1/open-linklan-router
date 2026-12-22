import { useQuery } from "@tanstack/react-query";
import { Pencil, Search, Trash2 } from "lucide-react";
import { type FormEvent, useState } from "react";
import { routerApi } from "@/api/client";
import type { components } from "@/api/schema";
import type { ConfirmPrompt, PlmnNetwork, UpdateApnRequest } from "@/api/types";
import { type ApnDraft, ApnEditorForm } from "@/components/cellular/ApnEditorForm";
import { QueryState, StatusBadge } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatApnAuthLabel, formatPlmnRatLabel } from "@/lib/cellular";
import { safeEnumLabel } from "@/lib/sse";

type ApnProfile = components["schemas"]["ApnProfile"];

const EMPTY_APN_DRAFT: ApnDraft = {
  id: null,
  name: "",
  apn: "",
  protocol: "IPV4V6",
  roaming_protocol: "IPV4V6",
  type: "default,supl",
  mtu: "",
  user: "",
  password: "",
  hasPassword: false,
  auth_type: "0",
  proxy: "",
  port: "",
};

function apnToDraft(apn: ApnProfile): ApnDraft {
  return {
    id: apn.id,
    name: apn.name,
    apn: apn.apn,
    protocol: apn.protocol,
    roaming_protocol: apn.roaming_protocol,
    type: apn.type,
    mtu: apn.mtu !== null ? String(apn.mtu) : "",
    user: apn.user ?? "",
    password: "",
    hasPassword: Boolean(apn.has_password),
    auth_type: apn.auth_type !== null && apn.auth_type !== undefined ? String(apn.auth_type) : "0",
    proxy: apn.proxy ?? "",
    port: apn.port !== null && apn.port !== undefined ? String(apn.port) : "",
  };
}

export function PlmnScanSection({ onToast }: { onToast: (msg: string) => void }) {
  const [plmnResults, setPlmnResults] = useState<PlmnNetwork[] | null>(null);

  const plmnMut = useApiMutation({
    mutationFn: routerApi.plmnScan,
    onSuccess: (res) => {
      setPlmnResults(res.networks);
      onToast(`Found ${res.networks.length} nearby networks.`);
    },
    onToast,
    errorFallback: "PLMN scan failed.",
  });

  const selectMut = useApiMutation({
    mutationFn: routerApi.selectPlmn,
    invalidate: [["status"]],
    onSuccess: (res) => {
      if (res.mode === "auto") {
        onToast("Carrier selection set to automatic.");
      } else {
        setPlmnResults((prev) =>
          prev
            ? prev.map((net) => ({
                ...net,
                status:
                  net.mcc_mnc === res.mcc_mnc
                    ? "current"
                    : net.status === "current"
                      ? "available"
                      : net.status,
              }))
            : prev,
        );
        onToast(`Selected carrier ${res.operator || res.mcc_mnc || "network"}.`);
      }
    },
    onToast,
    errorFallback: "Carrier selection failed.",
  });

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button
          type="button"
          variant="outline"
          disabled={selectMut.isPending || plmnMut.isPending}
          onClick={() => selectMut.mutate({ mode: "auto" })}
        >
          {selectMut.isPending && selectMut.variables?.mode === "auto"
            ? "Setting Auto…"
            : "Auto Carrier Selection"}
        </Button>
        <Button
          type="button"
          variant="outline"
          disabled={plmnMut.isPending || selectMut.isPending}
          onClick={() => plmnMut.mutate()}
          className="gap-1.5"
        >
          <Search className="size-4" aria-hidden="true" />
          <span>{plmnMut.isPending ? "Scanning…" : "Scan Networks"}</span>
        </Button>
      </div>
      <div className="divide-y divide-border">
        {plmnMut.isError ? (
          <div className="flex flex-wrap items-center justify-between gap-2 py-2 text-sm">
            <span className="text-status-bad">PLMN scan failed. Try scanning again.</span>
            <Button type="button" variant="outline" onClick={() => plmnMut.mutate()}>
              Retry
            </Button>
          </div>
        ) : plmnResults ? (
          plmnResults.length === 0 ? (
            <p className="py-2 text-sm text-muted-foreground">No nearby PLMN networks detected.</p>
          ) : (
            plmnResults.map((net) => {
              const isSelectingThis =
                selectMut.isPending &&
                selectMut.variables?.mode === "manual" &&
                selectMut.variables?.mcc_mnc === net.mcc_mnc &&
                selectMut.variables?.rat === net.rat;
              return (
                <div
                  key={`${net.mcc_mnc}-${net.rat}`}
                  className="flex flex-wrap items-center justify-between gap-3 py-2.5 text-[0.8125rem]"
                >
                  <div className="min-w-0">
                    <div className="truncate font-medium text-foreground">{net.operator_long}</div>
                    <div className="text-muted-foreground tabular-nums">
                      <span className="tabular-mono">{net.mcc_mnc}</span> · {formatPlmnRatLabel(net.rat)}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    {net.status !== "forbidden" && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={selectMut.isPending}
                        onClick={() =>
                          selectMut.mutate({
                            mode: "manual",
                            mcc_mnc: net.mcc_mnc,
                            rat: net.rat,
                          })
                        }
                      >
                        {isSelectingThis ? "Selecting…" : "Select"}
                      </Button>
                    )}
                    <Badge className="shrink-0">{safeEnumLabel(net.status)}</Badge>
                  </div>
                </div>
              );
            })
          )
        ) : (
          <p className="text-sm text-muted-foreground">
            Run a PLMN scan to inspect available 5G NR / LTE operators around this device.
          </p>
        )}
      </div>
    </div>
  );
}

export function ApnProfilesSection({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const apnsQuery = useQuery({ queryKey: ["modem-apns"], queryFn: routerApi.getApns });
  const [draft, setDraft] = useState<ApnDraft | null>(null);

  const apnMut = useApiMutation({
    mutationFn: routerApi.saveApn,
    cacheKey: ["modem-apns"],
    onSuccess: () => {
      setDraft(null);
      onToast("APN profile saved.");
    },
    onToast,
    errorFallback: "Failed to save APN.",
  });

  const deleteMut = useApiMutation({
    mutationFn: routerApi.deleteApn,
    cacheKey: ["modem-apns"],
    onSuccess: (_res, deletedId) => {
      setDraft((prev) => (prev?.id === deletedId ? null : prev));
      onToast("APN profile deleted.");
    },
    onToast,
    errorFallback: "Failed to delete APN.",
  });

  const apns = apnsQuery.data?.apns ?? [];

  const handleFormSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!draft) return;
    const name = draft.name.trim();
    const apn = draft.apn.trim();
    if (!name || !apn) return onToast("Profile name and APN value are required.");

    let mtu: number | null = null;
    if (draft.mtu.trim()) {
      const parsedMtu = Number.parseInt(draft.mtu.trim(), 10);
      if (!/^\d+$/.test(draft.mtu.trim()) || !Number.isFinite(parsedMtu) || parsedMtu <= 0) {
        return onToast("Enter a valid positive MTU or leave it blank.");
      }
      mtu = parsedMtu;
    }

    let port: number | null = null;
    if (draft.port.trim()) {
      const parsedPort = Number.parseInt(draft.port.trim(), 10);
      if (!/^\d+$/.test(draft.port.trim()) || parsedPort < 1 || parsedPort > 65535) {
        return onToast("Enter a valid port between 1 and 65535, or leave it blank.");
      }
      port = parsedPort;
    }

    const authType = Number.parseInt(draft.auth_type, 10);
    const payload: UpdateApnRequest = {
      ...(draft.id !== null ? { id: draft.id } : {}),
      name,
      apn,
      protocol: draft.protocol,
      roaming_protocol: draft.roaming_protocol,
      type: draft.type.trim() || "default,supl",
      mtu,
      user: draft.user.trim() || null,
      auth_type: Number.isFinite(authType) ? authType : 0,
      proxy: draft.proxy.trim() || null,
      port,
      ...(draft.password.length > 0 ? { password: draft.password } : {}),
    };
    apnMut.mutate(payload);
  };

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button
          type="button"
          variant="outline"
          onClick={() => setDraft((prev) => (prev && prev.id === null ? null : { ...EMPTY_APN_DRAFT }))}
        >
          {draft && draft.id === null ? "Cancel" : "New APN"}
        </Button>
      </div>

      <div className="divide-y divide-border">
        <QueryState
          isPending={apnsQuery.isPending}
          isError={apnsQuery.isError}
          hasData={Boolean(apnsQuery.data)}
          loadingLabel="Loading APN profiles…"
          errorLabel="Unable to load APN profiles."
          onRetry={() => void apnsQuery.refetch()}
        >
          {apns.length === 0 ? (
            <p className="py-2 text-sm text-muted-foreground">No APN profiles configured.</p>
          ) : (
            apns.map((apn) => (
              <div
                key={apn.id}
                className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-[0.8125rem]"
              >
                <div className="min-w-0">
                  <div className="truncate font-medium text-foreground">
                    {apn.name} (<span className="tabular-mono">{apn.apn}</span>)
                  </div>
                  <div className="text-muted-foreground tabular-nums">
                    {apn.protocol} · <span className="tabular-mono">{apn.type}</span> · MTU {apn.mtu ?? "--"}
                    {apn.auth_type ? ` · Auth ${formatApnAuthLabel(apn.auth_type)}` : ""}
                    {apn.proxy ? ` · Proxy ${apn.proxy}${apn.port ? `:${apn.port}` : ""}` : ""}
                  </div>
                </div>
                <div className="flex shrink-0 flex-wrap items-center gap-2">
                  {!apn.active && (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={apnMut.isPending || deleteMut.isPending}
                      onClick={() =>
                        apnMut.mutate({
                          id: apn.id,
                          name: apn.name,
                          apn: apn.apn,
                          protocol: apn.protocol,
                          roaming_protocol: apn.roaming_protocol,
                          type: apn.type,
                          mtu: apn.mtu,
                          user: apn.user ?? null,
                          auth_type: apn.auth_type ?? 0,
                          proxy: apn.proxy ?? null,
                          port: apn.port ?? null,
                        })
                      }
                    >
                      Set Active
                    </Button>
                  )}
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={apnMut.isPending || deleteMut.isPending}
                    onClick={() => setDraft(apnToDraft(apn))}
                    className="gap-1.5"
                  >
                    <Pencil className="size-3.5" aria-hidden="true" />
                    <span>Edit</span>
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    aria-label={`Delete ${apn.name}`}
                    disabled={apnMut.isPending || deleteMut.isPending}
                    onClick={() =>
                      onRequestConfirm({
                        title: "Delete APN Profile?",
                        description: `Remove APN "${apn.name}" (${apn.apn}) from the modem database?`,
                        confirmLabel: "Delete APN",
                        destructive: true,
                        onConfirm: async () => {
                          await deleteMut.mutateAsync(apn.id);
                        },
                      })
                    }
                    className="border-status-bad/25 bg-status-bad-soft/55 text-status-bad hover:bg-status-bad-soft"
                  >
                    <Trash2 className="size-4" aria-hidden="true" />
                  </Button>
                  <StatusBadge
                    tone={apn.active ? "good" : "neutral"}
                    label={apn.active ? "Active" : "Standby"}
                  />
                </div>
              </div>
            ))
          )}
        </QueryState>
      </div>

      {draft && (
        <ApnEditorForm
          draft={draft}
          isPending={apnMut.isPending}
          onChange={setDraft}
          onSubmit={handleFormSubmit}
          onCancel={() => setDraft(null)}
        />
      )}
    </div>
  );
}
