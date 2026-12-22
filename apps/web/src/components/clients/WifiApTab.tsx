import { useQuery } from "@tanstack/react-query";
import { Eye, EyeOff, RefreshCw, Wifi } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, SoftApBand } from "@/api/types";
import { WifiChannelOptimizationSection } from "@/components/clients/WifiAcsSection";
import { WifiAdvancedOptions } from "@/components/clients/WifiAdvancedOptions";
import { WifiQrCard } from "@/components/clients/WifiQrCard";
import { Field, SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { SectionCard, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { buildWifiQrPayload } from "@/lib/qr";
import {
  formatChannelOptionLabel,
  formatTxPowerReadout,
  getChannelsForBand,
  getCountryCodeOptions,
  normalizeFieldsForBand,
  SOFTAP_BAND_OPTIONS,
  SOFTAP_SECURITY_OPTIONS,
  type SoftApFormDraft,
  type SoftApSecurityType,
  softApConfigToDraft,
  validateAndBuildSoftApRequest,
} from "./softapConfig";

const INITIAL_DRAFT: SoftApFormDraft = {
  enabled: true,
  ssid: "",
  passphrase: "",
  securityType: "wpa2",
  band: "5ghz",
  channel: "0",
  hidden: false,
  maxClients: "16",
  apIsolate: false,
  autoShutdownMinutes: 0,
  txPower: "normal",
  channelWidth: "auto",
  hwMode: "auto",
  countryCode: "",
  bandwidth80mhz: true,
  autoCountry: false,
};

export function WifiApTab({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const softApQuery = useQuery({ queryKey: ["wifi-softap"], queryFn: routerApi.getSoftAp });
  const [draft, setDraft] = useState<SoftApFormDraft>(INITIAL_DRAFT);
  const [showPassphrase, setShowPassphrase] = useState(false);
  const [reconnectSeconds, setReconnectSeconds] = useState(0);

  useEffect(() => {
    if (softApQuery.data) setDraft(softApConfigToDraft(softApQuery.data));
  }, [softApQuery.data]);

  useEffect(() => {
    if (reconnectSeconds <= 0) return;
    const timer = setInterval(() => {
      setReconnectSeconds((prev) => Math.max(0, prev - 1));
      void routerApi.getHealth().catch(() => {});
    }, 1000);
    return () => clearInterval(timer);
  }, [reconnectSeconds]);

  const updateMut = useApiMutation({
    mutationFn: routerApi.updateSoftAp,
    cacheKey: ["wifi-softap"],
    onSuccess: () => {
      setReconnectSeconds(8);
      onToast("Wi-Fi SoftAP configuration updated.");
    },
    onToast,
    errorFallback: "Failed to apply Wi-Fi SoftAP settings.",
  });

  const cfg = softApQuery.data;
  const txPowerDbmLabel = formatTxPowerReadout(cfg?.tx_power_dbm);
  const isOpen = draft.securityType === "open";
  const keepingExistingPassphrase = Boolean(cfg && cfg.security_type !== "open" && draft.passphrase === "");

  const updateBand = (nextBand: SoftApBand) =>
    setDraft((prev) => {
      const parsedCh = Number.parseInt(prev.channel, 10);
      const normalized = normalizeFieldsForBand(
        {
          channel: Number.isFinite(parsedCh) ? parsedCh : 0,
          channelWidth: prev.channelWidth,
          hwMode: prev.hwMode,
        },
        nextBand,
      );
      return {
        ...prev,
        band: nextBand,
        channel: String(normalized.channel),
        channelWidth: normalized.channelWidth,
        hwMode: normalized.hwMode,
        bandwidth80mhz: nextBand === "2.4ghz" ? false : prev.bandwidth80mhz,
      };
    });

  const effectiveSsid = draft.ssid || cfg?.ssid || "";
  const effectivePass = isOpen ? "" : draft.passphrase || cfg?.passphrase || "";
  const canRenderQr = effectiveSsid.length > 0 && (isOpen || effectivePass.length > 0);
  const wifiQrPayload = canRenderQr
    ? buildWifiQrPayload({
        ssid: effectiveSsid,
        passphrase: effectivePass,
        hidden: draft.hidden,
        securityType: draft.securityType,
      })
    : "";

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!cfg) return;
    const result = validateAndBuildSoftApRequest(draft, cfg);
    if (!result.ok) return onToast(result.error);
    onRequestConfirm({
      title: "Apply Wi-Fi SoftAP Changes?",
      description: result.value.enabled
        ? "The router will briefly restart its Wi-Fi hotspot to apply these settings. Connected Wi-Fi clients will reconnect."
        : "This turns off the router's Wi-Fi hotspot. Connected Wi-Fi clients will disconnect until Wi-Fi is turned back on.",
      confirmLabel: "Apply Wi-Fi Settings",
      destructive: true,
      onConfirm: async () => {
        await updateMut.mutateAsync(result.value);
      },
    });
  };

  return (
    <div className="space-y-5">
      {reconnectSeconds > 0 && (
        <div
          role="status"
          aria-live="polite"
          className="flex items-center gap-2.5 rounded-lg border border-status-warn/30 bg-status-warn-soft px-4 py-3 text-[0.8125rem] font-medium text-status-warn"
        >
          <RefreshCw className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
          <span className="tabular-nums">
            Restarting Wi-Fi access point. Reconnect if dropped; checking router link ({reconnectSeconds}s).
          </span>
        </div>
      )}

      <div className="grid grid-cols-1 items-stretch gap-5 lg:grid-cols-[minmax(0,1.4fr)_minmax(280px,1fr)]">
        <SectionCard
          icon={Wifi}
          title="Wi-Fi Access Point"
          className="h-full"
          contentClassName="flex-1"
          headerRight={
            cfg && (
              <StatusBadge
                tone={cfg.enabled ? "good" : "neutral"}
                label={cfg.enabled ? "Enabled" : "Disabled"}
              />
            )
          }
          query={softApQuery}
          loadingLabel="Loading Wi-Fi SoftAP configuration…"
          errorLabel="Unable to load Wi-Fi SoftAP settings."
          footerClassName="justify-end"
          footer={
            cfg && (
              <Button type="submit" form="wifi-softap-form" disabled={updateMut.isPending} className="px-5">
                {updateMut.isPending ? "Applying…" : "Apply Wi-Fi Settings"}
              </Button>
            )
          }
        >
          <form id="wifi-softap-form" onSubmit={handleSubmit} className="space-y-4">
            <SwitchRow
              id="softap-enabled"
              label="Enable SoftAP"
              hint="Broadcasts the router's local Wi-Fi network for nearby devices."
              checked={draft.enabled}
              onCheckedChange={(enabled) => setDraft((prev) => ({ ...prev, enabled }))}
              className="border-b border-border pt-0 pb-3"
            />

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <TextField
                id="softap-ssid"
                label="Network Name (SSID)"
                value={draft.ssid}
                onChange={(e) => setDraft((prev) => ({ ...prev, ssid: e.target.value }))}
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                minLength={1}
                maxLength={32}
                required
              />
              <SelectField
                id="softap-security"
                label="Security Type"
                value={draft.securityType}
                onChange={(e) =>
                  setDraft((prev) => ({
                    ...prev,
                    securityType: e.target.value as SoftApSecurityType,
                    passphrase: e.target.value === "open" ? "" : prev.passphrase,
                  }))
                }
              >
                {SOFTAP_SECURITY_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </SelectField>
            </div>

            {isOpen ? (
              <p className="rounded-lg border border-status-warn/30 bg-status-warn-soft px-3 py-2 text-[0.8125rem] text-status-warn">
                Open security disables Wi-Fi encryption. Any nearby device can join without a passphrase.
              </p>
            ) : (
              <Field
                id="softap-pass"
                label="Passphrase"
                hint="8 to 63 printable ASCII characters. Leave blank to keep the current passphrase."
              >
                <div className="flex gap-2">
                  <Input
                    id="softap-pass"
                    type={showPassphrase ? "text" : "password"}
                    autoComplete="new-password"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    value={draft.passphrase}
                    onChange={(e) => setDraft((prev) => ({ ...prev, passphrase: e.target.value }))}
                    placeholder={
                      keepingExistingPassphrase
                        ? "Leave blank to keep current passphrase"
                        : "8 to 63 ASCII characters"
                    }
                    maxLength={63}
                    className="flex-1 tabular-mono"
                  />
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    aria-label={showPassphrase ? "Hide passphrase" : "Reveal passphrase"}
                    onClick={() => setShowPassphrase((p) => !p)}
                    className="shrink-0"
                  >
                    {showPassphrase ? (
                      <EyeOff className="size-4" aria-hidden="true" />
                    ) : (
                      <Eye className="size-4" aria-hidden="true" />
                    )}
                  </Button>
                </div>
              </Field>
            )}

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <SelectField
                id="softap-band"
                label="Radio Band"
                value={draft.band}
                onChange={(e) => updateBand(e.target.value as SoftApBand)}
              >
                {SOFTAP_BAND_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </SelectField>
              <SelectField
                id="softap-channel"
                label="Channel"
                value={draft.channel}
                onChange={(e) => setDraft((prev) => ({ ...prev, channel: e.target.value }))}
                className="tabular-nums"
              >
                {getChannelsForBand(draft.band).map((ch) => (
                  <option key={ch} value={String(ch)}>
                    {formatChannelOptionLabel(ch)}
                  </option>
                ))}
              </SelectField>
            </div>

            <div className="divide-y divide-border border-y border-border">
              <SwitchRow
                id="softap-ap-isolate"
                label="Guest Client Isolation"
                hint="Prevents connected Wi-Fi clients from talking directly to each other."
                checked={draft.apIsolate}
                onCheckedChange={(apIsolate) => setDraft((prev) => ({ ...prev, apIsolate }))}
              />
            </div>

            <WifiAdvancedOptions
              draft={draft}
              txPowerSupported={cfg?.tx_power_supported ?? false}
              txPowerDbmLabel={txPowerDbmLabel}
              countryOptions={getCountryCodeOptions(cfg?.country_code)}
              onChange={setDraft}
            />

            <WifiChannelOptimizationSection
              band={draft.band}
              onSelectChannel={(ch) => setDraft((prev) => ({ ...prev, channel: String(ch) }))}
              onToast={onToast}
            />
          </form>
        </SectionCard>

        <WifiQrCard
          ssid={effectiveSsid}
          securityType={draft.securityType}
          txPowerDbmLabel={txPowerDbmLabel}
          passphraseMasked={cfg?.passphrase_masked}
          isOpen={isOpen}
          canRenderQr={canRenderQr}
          wifiQrPayload={wifiQrPayload}
          onToast={onToast}
        />
      </div>
    </div>
  );
}
