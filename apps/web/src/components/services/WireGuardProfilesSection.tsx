import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, FileUp, Plus, Trash2 } from "lucide-react";
import { type ChangeEvent, type FormEvent, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type { WireGuardProfileSummary } from "@/api/types";
import { Field, FormError, SwitchRow, TextField } from "@/components/form-primitives";
import { QueryState, StatusBadge } from "@/components/shared";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { splitList } from "@/lib/format";

const EMPTY_FORM = {
  name: "",
  endpoint: "",
  address: "",
  peerPub: "",
  privKey: "",
  allowed: "0.0.0.0/0",
};

type ManualField = keyof typeof EMPTY_FORM;

const MANUAL_FIELDS: ReadonlyArray<{
  key: ManualField;
  id: string;
  label: string;
  placeholder: string;
  mono?: boolean;
  full?: boolean;
  secret?: boolean;
}> = [
  { key: "name", id: "wg-new-name", label: "Profile Name", placeholder: "Travel VPN" },
  {
    key: "endpoint",
    id: "wg-new-endpoint",
    label: "Endpoint",
    placeholder: "198.51.100.20:51820",
    mono: true,
  },
  {
    key: "address",
    id: "wg-new-address",
    label: "Interface Address",
    placeholder: "10.9.0.3/32",
    mono: true,
  },
  { key: "allowed", id: "wg-new-allowed", label: "Allowed IPs", placeholder: "0.0.0.0/0", mono: true },
  {
    key: "peerPub",
    id: "wg-new-peer-pub",
    label: "Peer Public Key",
    placeholder: "Base64 peer public key",
    mono: true,
    full: true,
  },
  {
    key: "privKey",
    id: "wg-new-priv",
    label: "Private Key (Write-Only)",
    placeholder: "Base64 private key",
    full: true,
    secret: true,
  },
];

export function WireGuardProfilesSection({ onToast }: { onToast: (msg: string) => void }) {
  const queryClient = useQueryClient();
  const profilesQuery = useQuery({
    queryKey: ["vpn-wireguard-profiles"],
    queryFn: routerApi.listWireGuardProfiles,
  });

  const [importName, setImportName] = useState("");
  const [importConf, setImportConf] = useState("");
  const [importActivate, setImportActivate] = useState(true);
  const [importError, setImportError] = useState<string | null>(null);
  const [form, setForm] = useState(EMPTY_FORM);
  const [newActivate, setNewActivate] = useState(true);
  const [addError, setAddError] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<WireGuardProfileSummary | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const syncAll = () => {
    for (const k of ["vpn-wireguard", "vpn", "status"]) void queryClient.invalidateQueries({ queryKey: [k] });
  };

  const upsertMut = useApiMutation({
    mutationFn: routerApi.upsertWireGuardProfile,
    cacheKey: ["vpn-wireguard-profiles"],
    onSuccess: (_res, vars) => {
      syncAll();
      setForm(EMPTY_FORM);
      setAddError(null);
      onToast(
        vars.activate ? `WireGuard profile "${vars.name}" activated.` : `Saved profile "${vars.name}".`,
      );
    },
    onToast,
    errorFallback: "Failed to save WireGuard profile.",
  });

  const deleteMut = useApiMutation({
    mutationFn: routerApi.deleteWireGuardProfile,
    cacheKey: ["vpn-wireguard-profiles"],
    onSuccess: () => {
      syncAll();
      onToast("WireGuard profile deleted.");
    },
    onToast,
    errorFallback: "Failed to delete WireGuard profile.",
  });

  const importMut = useApiMutation({
    mutationFn: routerApi.importWireGuardConf,
    cacheKey: ["vpn-wireguard-profiles"],
    onSuccess: () => {
      syncAll();
      setImportName("");
      setImportConf("");
      setImportError(null);
      onToast("WireGuard .conf imported.");
    },
    onToast,
    errorFallback: "Failed to import WireGuard .conf.",
  });

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    if (!importName.trim()) setImportName(file.name.replace(/\.conf$/i, ""));
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setImportConf(reader.result);
        setImportError(null);
      }
    };
    reader.readAsText(file);
  };

  const handleImportSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!importConf.trim()) return setImportError("Paste a WireGuard .conf file or upload one first.");
    setImportError(null);
    importMut.mutate({ name: importName.trim() || null, conf: importConf.trim(), activate: importActivate });
  };

  const handleAddProfile = (e: FormEvent) => {
    e.preventDefault();
    if (
      !form.name.trim() ||
      !form.endpoint.trim() ||
      !form.address.trim() ||
      !form.peerPub.trim() ||
      !form.privKey.trim()
    ) {
      return setAddError("Name, endpoint, interface address, peer public key, and private key are required.");
    }
    setAddError(null);
    const allowed = splitList(form.allowed);
    upsertMut.mutate({
      name: form.name.trim(),
      endpoint: form.endpoint.trim(),
      interface_address: form.address.trim(),
      peer_public_key: form.peerPub.trim(),
      private_key: form.privKey.trim(),
      allowed_ips: allowed.length > 0 ? allowed : ["0.0.0.0/0"],
      activate: newActivate,
    });
  };

  const profiles = profilesQuery.data?.profiles ?? [];

  return (
    <div className="space-y-3 border-t border-border pt-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-sm font-semibold text-foreground">Saved Profiles</span>
        <span className="text-[0.8125rem] text-muted-foreground tabular-nums">{profiles.length} saved</span>
      </div>

      <QueryState
        isPending={profilesQuery.isPending}
        isError={profilesQuery.isError}
        hasData={Boolean(profilesQuery.data)}
        loadingLabel="Loading WireGuard profiles…"
        errorLabel="Unable to load saved WireGuard profiles."
        onRetry={() => void profilesQuery.refetch()}
      >
        {profiles.length === 0 ? (
          <p className="text-[0.8125rem] text-muted-foreground">
            No saved WireGuard profiles yet. Import a .conf file or add a profile below.
          </p>
        ) : (
          <div className="divide-y divide-border border-y border-border">
            {profiles.map((p) => (
              <div
                key={p.id}
                className="flex flex-col gap-2.5 py-2.5 sm:flex-row sm:items-center sm:justify-between"
              >
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="truncate text-sm font-medium text-foreground">{p.name}</span>
                    {p.active && <StatusBadge tone="good" label="Active" />}
                  </div>
                  <div className="mt-0.5 flex flex-wrap gap-x-3 text-[0.8125rem] text-muted-foreground tabular-mono">
                    <span>{p.endpoint}</span>
                    <span>{p.interface_address}</span>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  {!p.active && (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={upsertMut.isPending}
                      onClick={() =>
                        upsertMut.mutate({
                          id: p.id,
                          name: p.name,
                          endpoint: p.endpoint,
                          interface_address: p.interface_address,
                          peer_public_key: p.peer_public_key,
                          allowed_ips: p.allowed_ips,
                          dns: p.dns,
                          mtu: p.mtu,
                          persistent_keepalive: p.persistent_keepalive ?? null,
                          activate: true,
                        })
                      }
                    >
                      <Check className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                      <span>Activate</span>
                    </Button>
                  )}
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={deleteMut.isPending}
                    aria-label={`Delete WireGuard profile ${p.name}`}
                    onClick={() => setDeleteTarget(p)}
                    className="text-status-bad hover:bg-status-bad-soft"
                  >
                    <Trash2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                    <span>Delete</span>
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </QueryState>

      <TechnicalDisclosure title="Import WireGuard .conf" className="border-t-0 pt-0">
        <form onSubmit={handleImportSubmit} className="space-y-3">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <TextField
              id="wg-import-name"
              label="Profile Name (Optional)"
              value={importName}
              onChange={(e) => setImportName(e.target.value)}
              placeholder="Home Exit"
            />
            <Field id="wg-import-file" label="Upload .conf File">
              <div className="flex items-center">
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => fileInputRef.current?.click()}
                  className="w-full justify-start gap-2 font-medium"
                >
                  <FileUp className="size-4 text-muted-foreground" strokeWidth={1.75} aria-hidden="true" />
                  <span>Choose .conf file…</span>
                </Button>
                <input
                  ref={fileInputRef}
                  id="wg-import-file"
                  type="file"
                  accept=".conf,.txt"
                  onChange={handleFileChange}
                  className="sr-only"
                />
              </div>
            </Field>
          </div>
          <Field id="wg-import-textarea" label="WireGuard .conf Contents">
            <textarea
              id="wg-import-textarea"
              rows={5}
              value={importConf}
              onChange={(e) => setImportConf(e.target.value)}
              placeholder={
                "[Interface]\nPrivateKey = ...\nAddress = 10.9.0.2/32\n\n[Peer]\nPublicKey = ...\nEndpoint = 198.51.100.10:51820\nAllowedIPs = 0.0.0.0/0"
              }
              spellCheck={false}
              className="w-full rounded-lg border border-input bg-background px-3 py-2 text-[0.8125rem] text-foreground placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring tabular-mono"
            />
          </Field>
          <SwitchRow
            id="wg-import-activate"
            label="Activate Imported Profile Immediately"
            checked={importActivate}
            onCheckedChange={setImportActivate}
            className="py-1"
          />
          <FormError message={importError} />
          <div className="flex justify-end">
            <Button type="submit" disabled={importMut.isPending}>
              {importMut.isPending ? "Importing…" : "Import .conf"}
            </Button>
          </div>
        </form>
      </TechnicalDisclosure>

      <TechnicalDisclosure title="Add Profile Manually" className="border-t-0 pt-0">
        <form onSubmit={handleAddProfile} className="space-y-3">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            {MANUAL_FIELDS.map((f) => (
              <TextField
                key={f.key}
                id={f.id}
                label={f.label}
                fieldClassName={f.full ? "sm:col-span-2" : undefined}
                type={f.secret ? "password" : undefined}
                autoComplete={f.secret ? "new-password" : undefined}
                value={form[f.key]}
                onChange={(e) => setForm((prev) => ({ ...prev, [f.key]: e.target.value }))}
                placeholder={f.placeholder}
                className={f.mono ? "tabular-mono" : undefined}
              />
            ))}
          </div>
          <SwitchRow
            id="wg-new-activate"
            label="Activate Profile After Saving"
            checked={newActivate}
            onCheckedChange={setNewActivate}
            className="py-1"
          />
          <FormError message={addError} />
          <div className="flex justify-end">
            <Button type="submit" variant="outline" disabled={upsertMut.isPending}>
              <Plus className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>{upsertMut.isPending ? "Saving…" : "Save Profile"}</span>
            </Button>
          </div>
        </form>
      </TechnicalDisclosure>

      <AlertDialog open={Boolean(deleteTarget)} onOpenChange={(open) => !open && setDeleteTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete WireGuard Profile?</AlertDialogTitle>
            <AlertDialogDescription>
              Permanently delete &ldquo;{deleteTarget?.name}&rdquo; ({deleteTarget?.endpoint})? This cannot be
              undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (deleteTarget) deleteMut.mutate(deleteTarget.id);
                setDeleteTarget(null);
              }}
            >
              Delete Profile
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
