import { useQueryClient } from "@tanstack/react-query";
import { Lock, Unlock } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { CellLockRat, ConfirmPrompt, ModemBandsState } from "@/api/types";
import { SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { QueryState } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatCellLockModeLabel, validateCellLockInput } from "@/lib/cellular";

export interface CellLockPrefill {
  rat: CellLockRat;
  arfcn: number;
  pci: number;
  seq: number;
}

export function CellLockSection({
  bands,
  prefillLock,
  isLoading,
  isError,
  onRetry,
  onRequestConfirm,
  onToast,
}: {
  bands?: ModemBandsState;
  prefillLock?: CellLockPrefill | null;
  isLoading: boolean;
  isError: boolean;
  onRetry: () => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const [lockRat, setLockRat] = useState<CellLockRat>("NR");
  const [lockArfcn, setLockArfcn] = useState("");
  const [lockPci, setLockPci] = useState("");
  const [lockMode, setLockMode] = useState<"0" | "3">("0");
  const [gsm1900, setGsm1900] = useState(false);
  const [ussdCode, setUssdCode] = useState("*#06#");
  const [ussdReply, setUssdReply] = useState<string | null>(null);

  useEffect(() => {
    if (!bands) return;
    if (bands.cell_lock.rat) setLockRat(bands.cell_lock.rat);
    if (bands.cell_lock.arfcn !== null) setLockArfcn(String(bands.cell_lock.arfcn));
    setLockPci(bands.cell_lock.pci !== null ? String(bands.cell_lock.pci) : "");
    if (bands.cell_lock.lock_mode === 0 || bands.cell_lock.lock_mode === 3) {
      setLockMode(String(bands.cell_lock.lock_mode) as "0" | "3");
    }
    setGsm1900(Boolean(bands.cell_lock.gsm1900));
  }, [bands]);

  useEffect(() => {
    if (!prefillLock) return;
    setLockRat(prefillLock.rat);
    setLockArfcn(String(prefillLock.arfcn));
    setLockPci(String(prefillLock.pci));
  }, [prefillLock]);

  const setLockCache = (cell_lock: ModemBandsState["cell_lock"]) =>
    queryClient.setQueryData<ModemBandsState>(["modem-bands"], (prev) =>
      prev ? { ...prev, cell_lock } : prev,
    );

  const lockMut = useApiMutation({
    mutationFn: routerApi.setCellLock,
    onSuccess: (locked) => {
      setLockCache(locked);
      onToast(
        `Cell lock active on ${locked.rat} ARFCN ${locked.arfcn}${locked.pci !== null ? ` PCI ${locked.pci}` : ""}.`,
      );
    },
    onToast,
    errorFallback: "Failed to apply cell lock.",
  });

  const unlockMut = useApiMutation({
    mutationFn: routerApi.clearCellLock,
    onSuccess: (unlocked) => {
      setLockCache(unlocked);
      onToast("Cell lock cleared.");
    },
    onToast,
    errorFallback: "Failed to clear cell lock.",
  });

  const ussdMut = useApiMutation({
    mutationFn: routerApi.sendUssd,
    onSuccess: (res) => setUssdReply(res.response),
    onToast,
    errorFallback: "USSD request failed.",
  });

  const handleLockSubmit = (e: FormEvent) => {
    e.preventDefault();
    const validation = validateCellLockInput({
      rat: lockRat,
      lockMode: Number(lockMode) as 0 | 3,
      arfcnRaw: lockArfcn,
      pciRaw: lockPci,
      gsm1900,
    });
    if (!validation.ok) return onToast(validation.error);
    const req = validation.value;
    const targetDesc =
      req.pci != null ? `${req.rat} ARFCN ${req.arfcn} / PCI ${req.pci}` : `${req.rat} ARFCN ${req.arfcn}`;
    onRequestConfirm({
      title: "Apply Physical Cell Lock?",
      description: `Lock modem to ${targetDesc} (${formatCellLockModeLabel(req.lock_mode)}). Incorrect parameters can drop cellular connectivity until unlocked.`,
      confirmLabel: "Lock Cell",
      destructive: true,
      onConfirm: async () => {
        await lockMut.mutateAsync(req);
      },
    });
  };

  return (
    <div className="space-y-4">
      <QueryState
        isError={isError}
        hasData={Boolean(bands)}
        errorLabel="Unable to load cell lock state."
        onRetry={onRetry}
      >
        <form onSubmit={handleLockSubmit} className="space-y-3">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <SelectField
              id="cell-lock-rat"
              label="RAT"
              value={lockRat}
              onChange={(e) => setLockRat(e.target.value as CellLockRat)}
            >
              <option value="NR">5G NR</option>
              <option value="LTE">4G LTE</option>
              <option value="UMTS">3G UMTS</option>
              <option value="GSM">2G GSM</option>
            </SelectField>
            <SelectField
              id="cell-lock-mode"
              label="Lock Mode"
              value={lockMode}
              onChange={(e) => setLockMode(e.target.value as "0" | "3")}
            >
              <option value="0">{formatCellLockModeLabel(0)}</option>
              <option value="3">{formatCellLockModeLabel(3)}</option>
            </SelectField>
            <TextField
              id="cell-lock-arfcn"
              label="ARFCN"
              inputMode="numeric"
              value={lockArfcn}
              onChange={(e) => setLockArfcn(e.target.value)}
              placeholder="636666"
              disabled={isLoading && !bands}
              className="tabular-nums"
            />
            <TextField
              id="cell-lock-pci"
              label={lockMode === "3" ? "PCI (required, 0 to 1007)" : "PCI (optional, 0 to 1007)"}
              inputMode="numeric"
              value={lockPci}
              onChange={(e) => setLockPci(e.target.value)}
              placeholder={lockMode === "3" ? "142" : "Optional for frequency lock"}
              disabled={isLoading && !bands}
              className="tabular-nums"
            />
          </div>
          {lockRat === "GSM" && (
            <div className="border-y border-border">
              <SwitchRow
                id="cell-lock-gsm1900"
                label="GSM 1900 Band (PCS)"
                hint="Interprets the GSM channel number as PCS 1900 instead of DCS 1800."
                checked={gsm1900}
                onCheckedChange={setGsm1900}
              />
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            <Button type="submit" disabled={lockMut.isPending} className="flex-1 gap-1.5">
              <Lock className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>{lockMut.isPending ? "Locking…" : "Apply Cell Lock"}</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={unlockMut.isPending || !bands?.cell_lock.locked}
              onClick={() => unlockMut.mutate()}
              className="gap-1.5"
            >
              <Unlock className="size-4" strokeWidth={1.75} aria-hidden="true" />
              <span>Unlock</span>
            </Button>
          </div>
        </form>
      </QueryState>

      <Separator />

      <div className="space-y-2.5">
        <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <label htmlFor="ussd-code-input" className="text-sm font-semibold text-foreground">
            Carrier Code (USSD)
          </label>
          <div className="flex gap-2">
            <Input
              id="ussd-code-input"
              type="tel"
              inputMode="tel"
              enterKeyHint="send"
              value={ussdCode}
              onChange={(e) => setUssdCode(e.target.value)}
              placeholder="*#06#"
              className="min-w-0 flex-1 tabular-mono sm:w-36 sm:flex-none"
            />
            <Button
              type="button"
              variant="outline"
              disabled={ussdMut.isPending || !ussdCode.trim()}
              onClick={() => ussdMut.mutate(ussdCode.trim())}
              className="shrink-0"
            >
              {ussdMut.isPending ? "Sending…" : "Send"}
            </Button>
          </div>
        </div>
        {ussdReply && (
          <pre className="overflow-x-auto border-t border-border pt-2.5 text-[0.8125rem] text-muted-foreground tabular-mono">
            {ussdReply}
          </pre>
        )}
      </div>
    </div>
  );
}
