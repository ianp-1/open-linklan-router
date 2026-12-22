import type { FormEvent } from "react";
import { SelectField, TextField } from "@/components/form-primitives";
import { Button } from "@/components/ui/button";
import { APN_AUTH_OPTIONS } from "@/lib/cellular";

export type ApnProtocol = "IP" | "IPV6" | "IPV4V6";

export interface ApnDraft {
  id: number | null;
  name: string;
  apn: string;
  protocol: ApnProtocol;
  roaming_protocol: ApnProtocol;
  type: string;
  mtu: string;
  user: string;
  password: string;
  hasPassword: boolean;
  auth_type: string;
  proxy: string;
  port: string;
}

const PROTO_OPTIONS: ReadonlyArray<readonly [ApnProtocol, string]> = [
  ["IPV4V6", "IPv4/IPv6"],
  ["IP", "IPv4"],
  ["IPV6", "IPv6"],
];

export function ApnEditorForm({
  draft,
  isPending,
  onChange,
  onSubmit,
  onCancel,
}: {
  draft: ApnDraft;
  isPending: boolean;
  onChange: (next: ApnDraft) => void;
  onSubmit: (e: FormEvent) => void;
  onCancel: () => void;
}) {
  const isEditing = draft.id !== null;
  const p = isEditing ? `apn-edit-${draft.id}` : "apn-new";
  const set = <K extends keyof ApnDraft>(key: K, val: ApnDraft[K]) => onChange({ ...draft, [key]: val });

  return (
    <form onSubmit={onSubmit} className="space-y-3 border-t border-border pt-3">
      <div className="text-[0.8125rem] font-semibold text-foreground">
        {isEditing ? `Edit APN: ${draft.name || draft.apn}` : "New APN Profile"}
      </div>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <TextField
          id={`${p}-name`}
          label="Profile Name"
          value={draft.name}
          onChange={(e) => set("name", e.target.value)}
          placeholder="Profile name"
        />
        <TextField
          id={`${p}-apn`}
          label="APN"
          value={draft.apn}
          onChange={(e) => set("apn", e.target.value)}
          placeholder="internet"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          className="tabular-mono"
        />
        {(
          [
            ["protocol", "proto", "Protocol"],
            ["roaming_protocol", "roam-proto", "Roaming Protocol"],
          ] as const
        ).map(([key, slug, label]) => (
          <SelectField
            key={key}
            id={`${p}-${slug}`}
            label={label}
            value={draft[key]}
            onChange={(e) => set(key, e.target.value as ApnProtocol)}
          >
            {PROTO_OPTIONS.map(([val, lbl]) => (
              <option key={val} value={val}>
                {lbl}
              </option>
            ))}
          </SelectField>
        ))}
        <TextField
          id={`${p}-type`}
          label="APN Type"
          value={draft.type}
          onChange={(e) => set("type", e.target.value)}
          placeholder="default,supl"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          className="tabular-mono"
        />
        <TextField
          id={`${p}-mtu`}
          label="MTU (optional)"
          inputMode="numeric"
          value={draft.mtu}
          onChange={(e) => set("mtu", e.target.value)}
          placeholder="1420"
          className="tabular-nums"
        />
        <TextField
          id={`${p}-user`}
          label="Username (optional)"
          value={draft.user}
          onChange={(e) => set("user", e.target.value)}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          placeholder="Leave blank if unused"
        />
        <TextField
          id={`${p}-password`}
          label="Password (write-only)"
          type="password"
          value={draft.password}
          onChange={(e) => set("password", e.target.value)}
          autoComplete="new-password"
          placeholder={draft.hasPassword ? "Saved (leave blank to keep)" : "Optional"}
        />
        <SelectField
          id={`${p}-auth`}
          label="Auth Type"
          value={draft.auth_type}
          onChange={(e) => set("auth_type", e.target.value)}
        >
          {APN_AUTH_OPTIONS.map((opt) => (
            <option key={opt.value} value={String(opt.value)}>
              {opt.label}
            </option>
          ))}
        </SelectField>
        <TextField
          id={`${p}-proxy`}
          label="Proxy (optional)"
          value={draft.proxy}
          onChange={(e) => set("proxy", e.target.value)}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          placeholder="Optional proxy host"
          className="tabular-mono"
        />
        <TextField
          id={`${p}-port`}
          label="Port (optional)"
          inputMode="numeric"
          value={draft.port}
          onChange={(e) => set("port", e.target.value)}
          placeholder="8080"
          className="tabular-nums"
        />
      </div>
      <div className="flex flex-wrap justify-end gap-2 pt-1">
        <Button type="button" variant="outline" disabled={isPending} onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" disabled={isPending || !draft.name.trim() || !draft.apn.trim()}>
          {isPending ? (isEditing ? "Saving…" : "Adding…") : isEditing ? "Save APN" : "Add APN"}
        </Button>
      </div>
    </form>
  );
}
