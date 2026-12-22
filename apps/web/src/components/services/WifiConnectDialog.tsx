import { Eye, EyeOff } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import type { WifiScanNetwork, WifiSecurity, WifiWanConnectRequest, WifiWanProfile } from "@/api/types";
import { Field, SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { formatBandLabel, formatSecurityLabel } from "@/lib/wan";

const HIDDEN_SECURITY_OPTIONS: ReadonlyArray<WifiSecurity> = ["open", "wpa2", "wpa3", "wpa2_wpa3"];

export type WifiConnectTarget =
  | { kind: "network"; network: WifiScanNetwork }
  | { kind: "profile"; profile: WifiWanProfile }
  | { kind: "hidden" };

export function WifiConnectDialog({
  target,
  isPending,
  onClose,
  onConnect,
}: {
  target: WifiConnectTarget | null;
  isPending: boolean;
  onClose: () => void;
  onConnect: (body: WifiWanConnectRequest) => void;
}) {
  const [hiddenSsid, setHiddenSsid] = useState("");
  const [hiddenSecurity, setHiddenSecurity] = useState<WifiSecurity>("wpa2");
  const [hiddenBssid, setHiddenBssid] = useState("");
  const [passphrase, setPassphrase] = useState("");
  const [showPassphrase, setShowPassphrase] = useState(false);
  const [saveProfile, setSaveProfile] = useState(true);
  const [preferOppositeBand, setPreferOppositeBand] = useState(true);
  const [autoRandomizeMac, setAutoRandomizeMac] = useState(false);

  useEffect(() => {
    setPassphrase("");
    setShowPassphrase(false);
    setHiddenSsid("");
    setHiddenSecurity("wpa2");
    setHiddenBssid("");
    if (!target) return;
    if (target.kind === "profile") {
      setPreferOppositeBand(target.profile.prefer_opposite_band);
      setAutoRandomizeMac(Boolean(target.profile.auto_randomize_mac));
      setSaveProfile(false);
    } else {
      setPreferOppositeBand(
        target.kind === "hidden" || target.network.dbdc_preferred || target.network.band === "2.4ghz",
      );
      setAutoRandomizeMac(false);
      setSaveProfile(true);
    }
  }, [target]);

  const isHidden = target?.kind === "hidden";
  const isSavedProfile = target?.kind === "profile";
  const security: WifiSecurity =
    target?.kind === "network"
      ? target.network.security
      : target?.kind === "profile"
        ? target.profile.security
        : hiddenSecurity;
  const ssid =
    target?.kind === "network"
      ? target.network.ssid
      : target?.kind === "profile"
        ? target.profile.ssid
        : hiddenSsid.trim();
  const isOpen = security === "open";
  const needsSsid = isHidden && ssid.length === 0;
  const needsPassphrase = !isOpen && !isSavedProfile && passphrase.length === 0;

  const handleClose = () => {
    setPassphrase("");
    onClose();
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!target || needsSsid || needsPassphrase) return;
    const base = {
      ssid,
      security,
      prefer_opposite_band: preferOppositeBand,
      auto_randomize_mac: autoRandomizeMac,
    };
    const body: WifiWanConnectRequest =
      target.kind === "profile"
        ? { ...base, profile_id: target.profile.id, passphrase: passphrase || undefined }
        : {
            ...base,
            passphrase: isOpen ? undefined : passphrase,
            save_profile: saveProfile,
            ...(target.kind === "hidden" ? { bssid: hiddenBssid.trim() || undefined, hidden: true } : {}),
          };
    setPassphrase("");
    onConnect(body);
  };

  return (
    <Dialog open={Boolean(target)} onOpenChange={(open) => !open && handleClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{isHidden ? "Join Other Network" : `Connect to ${ssid}`}</DialogTitle>
          <DialogDescription>
            {target?.kind === "network"
              ? `${formatBandLabel(target.network.band)} (${target.network.freq_mhz} MHz) · ${formatSecurityLabel(security)}`
              : isHidden
                ? "Join a hidden or non-broadcasting Wi-Fi network."
                : `${formatSecurityLabel(security)} · Saved profile`}
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="space-y-4">
          {isHidden && (
            <>
              <TextField
                id="wifi-wan-hidden-ssid"
                label="Network Name (SSID)"
                autoComplete="off"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                maxLength={32}
                value={hiddenSsid}
                onChange={(e) => setHiddenSsid(e.target.value)}
                placeholder="Enter exact SSID"
              />
              <SelectField
                id="wifi-wan-hidden-security"
                label="Security"
                value={hiddenSecurity}
                onChange={(e) => setHiddenSecurity(e.target.value as WifiSecurity)}
              >
                {HIDDEN_SECURITY_OPTIONS.map((sec) => (
                  <option key={sec} value={sec}>
                    {formatSecurityLabel(sec)}
                  </option>
                ))}
              </SelectField>
            </>
          )}

          {!isOpen && (
            <Field
              id="wifi-wan-passphrase"
              label={isSavedProfile ? "Passphrase (leave blank to reuse saved key)" : "Passphrase"}
              hint="Write-only: passphrases are never echoed back or cached in the browser."
            >
              <div className="flex gap-2">
                <Input
                  id="wifi-wan-passphrase"
                  type={showPassphrase ? "text" : "password"}
                  autoComplete="new-password"
                  autoCapitalize="none"
                  autoCorrect="off"
                  spellCheck={false}
                  maxLength={63}
                  value={passphrase}
                  onChange={(e) => setPassphrase(e.target.value)}
                  placeholder={isSavedProfile ? "Saved on router (write-only)" : "Enter Wi-Fi passphrase"}
                  className="flex-1 tabular-mono"
                />
                <Button
                  type="button"
                  variant="outline"
                  size="icon"
                  aria-label={showPassphrase ? "Hide passphrase" : "Reveal passphrase"}
                  onClick={() => setShowPassphrase((v) => !v)}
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

          {isHidden && (
            <TextField
              id="wifi-wan-hidden-bssid"
              label="BSSID (optional)"
              autoComplete="off"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              maxLength={17}
              value={hiddenBssid}
              onChange={(e) => setHiddenBssid(e.target.value)}
              placeholder="Optional access point address"
              className="tabular-mono"
            />
          )}

          <div className="divide-y divide-border border-y border-border">
            {!isSavedProfile && (
              <SwitchRow
                id="wifi-wan-save-profile"
                label="Save profile"
                hint="Keeps credentials on the router for automatic failover."
                checked={saveProfile}
                onCheckedChange={setSaveProfile}
              />
            )}
            <SwitchRow
              id="wifi-wan-opposite-band"
              label="Prefer opposite band"
              hint="Uses the opposite Wi-Fi band to reduce airtime sharing and keep your local hotspot channel steady."
              checked={preferOppositeBand}
              onCheckedChange={setPreferOppositeBand}
            />
            <SwitchRow
              id="wifi-wan-randomize-mac"
              label="Auto-randomize MAC for this network"
              hint="Uses a fresh randomized MAC address when joining this Wi-Fi network."
              checked={autoRandomizeMac}
              onCheckedChange={setAutoRandomizeMac}
            />
          </div>

          <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
            <Button type="button" variant="outline" onClick={handleClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={isPending || needsSsid || needsPassphrase}>
              {isPending ? "Connecting…" : "Connect"}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
