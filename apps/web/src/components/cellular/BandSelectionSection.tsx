import { useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, ModemBandsState } from "@/api/types";
import { QueryState } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { InfoHint } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { cn } from "@/lib/utils";

export function BandSelectionSection({
  bands,
  isPending,
  isError,
  onRetry,
  onRequestConfirm,
  onToast,
}: {
  bands?: ModemBandsState;
  isPending: boolean;
  isError: boolean;
  onRetry: () => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const [selectedLte, setSelectedLte] = useState<number[]>([]);
  const [selectedNr, setSelectedNr] = useState<number[]>([]);

  useEffect(() => {
    if (!bands) return;
    setSelectedLte(bands.lte_bands.filter((x) => x.enabled).map((x) => x.band));
    setSelectedNr(bands.nr_bands.filter((x) => x.enabled).map((x) => x.band));
  }, [bands]);

  const bandsMut = useApiMutation({
    mutationFn: routerApi.setModemBands,
    cacheKey: ["modem-bands"],
    invalidate: [["rf-diagnostics"]],
    onSuccess: () => onToast("Modem band mask applied."),
    onToast,
    errorFallback: "Failed to apply band mask.",
  });

  const resetBandsMut = useApiMutation({
    mutationFn: routerApi.resetModemBands,
    cacheKey: ["modem-bands"],
    invalidate: [["rf-diagnostics"]],
    onSuccess: () => onToast("All supported modem bands restored."),
    onToast,
    errorFallback: "Failed to reset modem bands.",
  });

  const toggleBand = (list: number[], setList: (next: number[]) => void, band: number) =>
    setList(list.includes(band) ? list.filter((b) => b !== band) : [...list, band]);

  const bandGroups = [
    { title: "5G NR Bands", items: bands?.nr_bands ?? [], selected: selectedNr, setSelected: setSelectedNr },
    {
      title: "4G LTE Bands",
      items: bands?.lte_bands ?? [],
      selected: selectedLte,
      setSelected: setSelectedLte,
    },
  ];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-foreground">
          <span>Allowed frequencies</span>
          <InfoHint
            label="Band Selection"
            text="Limit which 4G LTE and 5G NR radio frequencies the router may connect to. Leave defaults enabled unless troubleshooting congested bands."
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={resetBandsMut.isPending || !bands}
            onClick={() =>
              onRequestConfirm({
                title: "Reset All Bands?",
                description: "Re-enable every supported LTE and 5G NR band on this modem.",
                confirmLabel: "Reset All Bands",
                onConfirm: async () => {
                  await resetBandsMut.mutateAsync();
                },
              })
            }
          >
            {resetBandsMut.isPending ? "Resetting…" : "Reset All Bands"}
          </Button>
          <Button
            type="button"
            disabled={bandsMut.isPending || !bands || (selectedLte.length === 0 && selectedNr.length === 0)}
            onClick={() => {
              if (selectedLte.length === 0 && selectedNr.length === 0)
                return onToast("Select at least one LTE or 5G NR band.");
              bandsMut.mutate({ lte_bands: selectedLte, nr_bands: selectedNr });
            }}
          >
            {bandsMut.isPending ? "Applying…" : "Apply Band Mask"}
          </Button>
        </div>
      </div>
      <QueryState
        isPending={isPending}
        isError={isError}
        hasData={Boolean(bands)}
        loadingLabel="Loading supported LTE and 5G NR bands…"
        errorLabel="Unable to load modem band capabilities."
        onRetry={onRetry}
      >
        {bandGroups.map((g) => (
          <div key={g.title}>
            <div className="mb-2 text-[0.8125rem] font-medium text-muted-foreground">{g.title}</div>
            <div className="flex flex-wrap gap-2">
              {g.items.map((b) => {
                const active = g.selected.includes(b.band);
                return (
                  <button
                    key={b.band}
                    type="button"
                    disabled={!b.supported}
                    aria-pressed={active}
                    onClick={() => toggleBand(g.selected, g.setSelected, b.band)}
                    className={cn(
                      "min-h-11 rounded-lg border px-3 py-1.5 text-[0.8125rem] font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring active:scale-[0.98] disabled:opacity-45 tabular-nums sm:min-h-9",
                      active
                        ? "border-primary bg-accent text-accent-foreground"
                        : "border-border bg-card text-foreground hover:bg-muted/50",
                    )}
                  >
                    {b.label}
                  </button>
                );
              })}
            </div>
          </div>
        ))}
      </QueryState>
    </div>
  );
}
