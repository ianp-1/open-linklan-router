import { type ReactNode, useEffect, useState } from "react";
import type { WanMacSource, WanMacUpdateRequest } from "@/api/types";
import { Field } from "@/components/form-primitives";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { validateUnicastMac } from "@/lib/wan";

export function MacCloneDisclosure({
  source,
  currentMac,
  defaultLabel,
  note,
  isPending,
  error,
  onUpdate,
  children,
}: {
  source: WanMacSource;
  currentMac: string | null | undefined;
  defaultLabel: string;
  note?: string;
  isPending: boolean;
  error: string | null;
  onUpdate: (body: WanMacUpdateRequest) => void;
  children?: ReactNode;
}) {
  const [draftMac, setDraftMac] = useState(currentMac ?? "");
  const [touched, setTouched] = useState(false);

  useEffect(() => {
    setDraftMac(currentMac ?? "");
    setTouched(false);
  }, [currentMac]);

  const trimmed = draftMac.trim();
  const check = trimmed.length > 0 ? validateUnicastMac(trimmed) : null;
  const dirty = trimmed.length > 0 && check?.ok === true && check.value !== (currentMac ?? "");
  const showInlineError = touched && trimmed.length > 0 && check?.ok === false;
  const inputId = `wan-mac-clone-${source}`;

  return (
    <TechnicalDisclosure title="MAC Address Clone">
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
          <span className="text-muted-foreground">Active address</span>
          <span className="font-medium text-foreground tabular-mono">
            {currentMac ? `Cloned: ${currentMac}` : defaultLabel}
          </span>
        </div>

        {note && <p className="text-[0.8125rem] text-muted-foreground">{note}</p>}

        {children}

        <Field
          id={inputId}
          label="Custom unicast MAC"
          hint="6 hex octets separated by ':' or '-' (RFC 7042 locally administered recommended, e.g. 02:00:00:00:00:ab)."
        >
          <Input
            id={inputId}
            type="text"
            value={draftMac}
            disabled={isPending}
            placeholder="02:00:00:00:00:ab"
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => {
              setDraftMac(e.target.value);
              setTouched(true);
            }}
            className="tabular-mono"
          />
        </Field>

        {showInlineError && (
          <p role="alert" className="text-[0.8125rem] text-status-bad">
            {check.error}
          </p>
        )}
        {error && (
          <p role="alert" className="text-[0.8125rem] text-status-bad">
            {error}
          </p>
        )}

        <div className="flex flex-wrap items-center justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={isPending || !currentMac}
            onClick={() => onUpdate({ source, mac: null })}
          >
            Restore Factory
          </Button>
          <Button
            type="button"
            size="sm"
            disabled={isPending || !dirty}
            onClick={() => {
              if (check?.ok) {
                onUpdate({ source, mac: check.value });
              }
            }}
          >
            {isPending ? "Applying…" : "Apply MAC"}
          </Button>
        </div>
      </div>
    </TechnicalDisclosure>
  );
}
