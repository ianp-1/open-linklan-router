import type { SoftApBand } from "@/api/types";
import {
  FIXED_TX_POWER_NOTE,
  formatChannelWidthLabel,
  formatHwModeLabel,
  isChannelWidthAllowedForBand,
  isHwModeAllowedForBand,
  SOFTAP_AUTO_SHUTDOWN_OPTIONS,
  SOFTAP_CHANNEL_WIDTH_OPTIONS,
  SOFTAP_HW_MODE_OPTIONS,
  SOFTAP_TX_POWER_OPTIONS,
  type SoftApAutoShutdownMinutes,
  type SoftApChannelWidth,
  type SoftApFormDraft,
  type SoftApHwMode,
  type SoftApTxPower,
} from "@/components/clients/softapConfig";
import { SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { TechnicalDisclosure } from "@/components/ui/info-hint";

export function WifiAdvancedOptions({
  draft,
  txPowerSupported,
  txPowerDbmLabel,
  countryOptions,
  onChange,
}: {
  draft: SoftApFormDraft;
  txPowerSupported: boolean;
  txPowerDbmLabel: string | null;
  countryOptions: ReadonlyArray<{ value: string; label: string }>;
  onChange: (updater: (prev: SoftApFormDraft) => SoftApFormDraft) => void;
}) {
  const band: SoftApBand = draft.band;

  return (
    <TechnicalDisclosure
      title="Advanced Wi-Fi Options"
      summary={`${formatHwModeLabel(draft.hwMode)} · ${formatChannelWidthLabel(draft.channelWidth)}`}
      className="border-t-0 pt-0"
    >
      <div className="space-y-4">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <SelectField
            id="softap-channel-width"
            label="Channel Width"
            value={draft.channelWidth}
            onChange={(e) =>
              onChange((prev) => ({ ...prev, channelWidth: e.target.value as SoftApChannelWidth }))
            }
          >
            {SOFTAP_CHANNEL_WIDTH_OPTIONS.map((opt) => {
              const blocked = !isChannelWidthAllowedForBand(opt.value, band);
              return (
                <option key={opt.value} value={opt.value} disabled={blocked}>
                  {opt.label}
                  {blocked ? " (5 GHz only)" : ""}
                </option>
              );
            })}
          </SelectField>
          <SelectField
            id="softap-hw-mode"
            label="802.11 Mode"
            value={draft.hwMode}
            onChange={(e) => onChange((prev) => ({ ...prev, hwMode: e.target.value as SoftApHwMode }))}
          >
            {SOFTAP_HW_MODE_OPTIONS.map((opt) => {
              const blocked = !isHwModeAllowedForBand(opt.value, band);
              return (
                <option key={opt.value} value={opt.value} disabled={blocked}>
                  {opt.label}
                  {blocked ? " (5 GHz only)" : ""}
                </option>
              );
            })}
          </SelectField>
          <SelectField
            id="softap-tx-power"
            label={txPowerDbmLabel ? `TX Power (${txPowerDbmLabel})` : "TX Power"}
            hint={!txPowerSupported ? FIXED_TX_POWER_NOTE : undefined}
            value={draft.txPower}
            disabled={!txPowerSupported}
            onChange={(e) => onChange((prev) => ({ ...prev, txPower: e.target.value as SoftApTxPower }))}
          >
            {SOFTAP_TX_POWER_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </SelectField>
          <SelectField
            id="softap-country"
            label="Country Code"
            value={draft.countryCode}
            disabled={draft.autoCountry}
            onChange={(e) => onChange((prev) => ({ ...prev, countryCode: e.target.value }))}
          >
            {countryOptions.map((opt) => (
              <option key={opt.value || "default"} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </SelectField>
          <TextField
            id="softap-max-clients"
            label="Max Clients"
            type="number"
            min={1}
            max={32}
            value={draft.maxClients}
            onChange={(e) => onChange((prev) => ({ ...prev, maxClients: e.target.value }))}
            className="tabular-nums"
          />
          <SelectField
            id="softap-auto-shutdown"
            label="Wi-Fi Auto-Sleep Timer"
            value={String(draft.autoShutdownMinutes)}
            onChange={(e) =>
              onChange((prev) => ({
                ...prev,
                autoShutdownMinutes: Number.parseInt(e.target.value, 10) as SoftApAutoShutdownMinutes,
              }))
            }
          >
            {SOFTAP_AUTO_SHUTDOWN_OPTIONS.map((opt) => (
              <option key={opt.value} value={String(opt.value)}>
                {opt.label}
              </option>
            ))}
          </SelectField>
        </div>

        <div className="divide-y divide-border border-t border-border">
          <SwitchRow
            id="softap-bandwidth-80mhz"
            label="80 MHz Wi-Fi 6 Bandwidth"
            hint={
              band === "2.4ghz"
                ? "Requires 5 GHz or Dual band for 80 MHz wide channels."
                : "Enables 80 MHz VHT/HE channels on 5 GHz for higher local throughput."
            }
            checked={band !== "2.4ghz" && draft.bandwidth80mhz}
            disabled={band === "2.4ghz"}
            onCheckedChange={(checked) =>
              onChange((prev) => ({
                ...prev,
                bandwidth80mhz: checked,
                channelWidth: checked ? "80mhz" : prev.channelWidth === "80mhz" ? "auto" : prev.channelWidth,
              }))
            }
          />
          <SwitchRow
            id="softap-auto-country"
            label="Auto Regulatory Country"
            hint="Syncs the Wi-Fi regulatory domain automatically from the active cellular country code."
            checked={draft.autoCountry}
            onCheckedChange={(autoCountry) => onChange((prev) => ({ ...prev, autoCountry }))}
          />
          <SwitchRow
            id="softap-hidden"
            label="Hidden SSID"
            hint="Omits the network name from nearby Wi-Fi scans."
            checked={draft.hidden}
            onCheckedChange={(hidden) => onChange((prev) => ({ ...prev, hidden }))}
          />
        </div>
      </div>
    </TechnicalDisclosure>
  );
}
