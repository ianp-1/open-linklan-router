import { useQuery } from "@tanstack/react-query";
import { Monitor } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, LcdSettings, StockLcdMode } from "@/api/types";
import { SwitchRow, TextField } from "@/components/form-primitives";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { useApiMutation } from "@/hooks/useApiMutation";
import { clampInt } from "@/lib/format";
import { normalizeStockLcdMode } from "@/lib/sse";

export function FrontLcdCard({
  lcd: initialLcd,
  stockLcdMode,
  onRequestConfirm,
  onToast,
}: {
  lcd?: LcdSettings;
  stockLcdMode?: StockLcdMode;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const lcdQuery = useQuery({
    queryKey: ["lcd-settings"],
    queryFn: routerApi.getLcdSettings,
    staleTime: Number.POSITIVE_INFINITY,
  });

  const [d, setD] = useState({
    otpOverlay: initialLcd?.otp_overlay_enabled ?? false,
    lcdStealth: initialLcd?.stealth ?? false,
    brightness: initialLcd ? String(initialLcd.brightness) : "",
    timeoutS: initialLcd ? String(initialLcd.screen_timeout_s) : "",
  });
  const patch = (next: Partial<typeof d>) => setD((p) => ({ ...p, ...next }));

  useEffect(() => {
    const l = lcdQuery.data ?? initialLcd;
    if (!l) return;
    setD({
      otpOverlay: l.otp_overlay_enabled,
      lcdStealth: l.stealth,
      brightness: String(l.brightness),
      timeoutS: String(l.screen_timeout_s),
    });
  }, [initialLcd, lcdQuery.data]);

  const lcdMut = useApiMutation({
    mutationFn: routerApi.updateLcdSettings,
    cacheKey: ["lcd-settings"],
    onSuccess: () => onToast("Front LCD settings synced to router."),
    onToast,
    errorFallback: "Failed to save LCD settings.",
  });

  const applyLcdSave = () => {
    const cur = lcdQuery.data ?? initialLcd;
    if (!cur && (!d.brightness.trim() || !d.timeoutS.trim())) {
      return onToast("LCD settings have not finished loading.");
    }
    lcdMut.mutate({
      otp_overlay_enabled: d.otpOverlay,
      stealth: d.lcdStealth,
      brightness: clampInt(d.brightness, 0, 255, cur?.brightness ?? 128),
      screen_timeout_s: clampInt(d.timeoutS, 10, 600, cur?.screen_timeout_s ?? 60),
    });
  };

  const handleLcdSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (d.lcdStealth && !lcdQuery.data?.stealth) {
      return onRequestConfirm({
        title: "Enable Front LCD Stealth?",
        description:
          "Turns off the 240x320 front panel display until stealth mode is disabled or woken via hardware key.",
        confirmLabel: "Enable LCD Stealth",
        destructive: true,
        onConfirm: applyLcdSave,
      });
    }
    applyLcdSave();
  };

  const mode = normalizeStockLcdMode(stockLcdMode);

  return (
    <SectionCard
      icon={Monitor}
      title="Front 240x320 LCD"
      headerRight={
        <StatusBadge
          tone={mode === "off" ? "neutral" : "good"}
          label={
            mode === "apps_lcd" ? "Custom Display" : mode === "cn_kte_mifi" ? "Stock Display" : "Display Off"
          }
        />
      }
      contentClassName=""
    >
      <form onSubmit={handleLcdSubmit} className="space-y-4">
        <div className="divide-y divide-border border-y border-border">
          <SwitchRow
            id="lcd-otp-overlay"
            label="15s SMS OTP Overlay"
            hint="Displays incoming verification codes briefly on the front screen."
            checked={d.otpOverlay}
            onCheckedChange={(otpOverlay) => patch({ otpOverlay })}
          />
          <SwitchRow
            id="lcd-stealth-mode"
            label="LCD Stealth Mode"
            hint="Keeps the front display off until you press a hardware button."
            checked={d.lcdStealth}
            onCheckedChange={(lcdStealth) => patch({ lcdStealth })}
          />
        </div>
        <TechnicalDisclosure title="Display Brightness & Timeout" className="border-t-0 pt-0">
          <div className="grid grid-cols-1 items-end gap-4 sm:grid-cols-2">
            <TextField
              id="lcd-brightness"
              label="Backlight (0 to 255)"
              type="number"
              min={0}
              max={255}
              disabled={d.lcdStealth}
              value={d.brightness}
              onChange={(e) => patch({ brightness: e.target.value })}
              className="tabular-nums"
            />
            <TextField
              id="lcd-timeout"
              label="Timeout (10 to 600s)"
              type="number"
              min={10}
              max={600}
              disabled={d.lcdStealth}
              value={d.timeoutS}
              onChange={(e) => patch({ timeoutS: e.target.value })}
              className="tabular-nums"
            />
          </div>
        </TechnicalDisclosure>
        <div className="flex justify-end">
          <Button type="submit" disabled={lcdMut.isPending} className="px-5">
            {lcdMut.isPending ? "Saving…" : "Save LCD Settings"}
          </Button>
        </div>
      </form>
    </SectionCard>
  );
}
