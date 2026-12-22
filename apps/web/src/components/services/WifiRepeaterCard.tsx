import { RefreshCw, Trash2, Wifi } from "lucide-react";
import { useState } from "react";
import type {
  ConnectedClient,
  WanMacUpdateRequest,
  WifiWanProfile,
  WifiWanProfilesResponse,
  WifiWanScanResponse,
  WifiWanStatus,
} from "@/api/types";
import { Field } from "@/components/form-primitives";
import { MacCloneDisclosure } from "@/components/services/MacCloneDisclosure";
import type { WifiConnectTarget } from "@/components/services/WifiConnectDialog";
import { StatusBadge } from "@/components/shared";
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
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Select } from "@/components/ui/select";
import { formatTimeShort } from "@/lib/sse";
import { cn } from "@/lib/utils";
import { formatBandLabel, formatSecurityLabel, sortScanNetworks } from "@/lib/wan";

export function WifiRepeaterCard({
  wifi,
  scan,
  profiles,
  clients,
  isScanning,
  isDisconnecting,
  isDeletingProfile,
  isMacPending,
  isCloningClientMac,
  scanError,
  macError,
  onScan,
  onDisconnect,
  onSelectConnect,
  onConnectSaved,
  onDeleteProfile,
  onUpdateMac,
  onCloneClientMac,
}: {
  wifi: WifiWanStatus;
  scan?: WifiWanScanResponse;
  profiles?: WifiWanProfilesResponse;
  clients?: ConnectedClient[];
  isScanning: boolean;
  isDisconnecting: boolean;
  isDeletingProfile: boolean;
  isMacPending: boolean;
  isCloningClientMac: boolean;
  scanError: string | null;
  macError: string | null;
  onScan: () => void;
  onDisconnect: () => void;
  onSelectConnect: (target: WifiConnectTarget) => void;
  onConnectSaved: (profile: WifiWanProfile) => void;
  onDeleteProfile: (id: string) => void;
  onUpdateMac: (body: WanMacUpdateRequest) => void;
  onCloneClientMac: (clientId: string) => void;
}) {
  const [forgetTarget, setForgetTarget] = useState<WifiWanProfile | null>(null);
  const [selectedClientId, setSelectedClientId] = useState("");
  const sortedNetworks = sortScanNetworks(scan?.networks ?? []);
  const savedProfiles = profiles?.profiles ?? [];
  const connectedClients = clients ?? [];
  const activeClientId =
    selectedClientId && connectedClients.some((c) => c.id === selectedClientId)
      ? selectedClientId
      : (connectedClients[0]?.id ?? "");

  return (
    <>
      <Card>
        <CardHeader className="gap-3">
          <div className="flex min-w-0 items-center gap-2.5">
            <Wifi className="size-4 shrink-0 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
            <div className="min-w-0">
              <CardTitle>Wi-Fi Repeater</CardTitle>
              <p className="mt-1 text-[0.8125rem] text-muted-foreground tabular-nums">
                {wifi.radio_enabled
                  ? wifi.connected_ssid
                    ? `Connected to ${wifi.connected_ssid}`
                    : "Radio awake"
                  : "Radio sleeping while idle"}
              </p>
            </div>
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-2">
            {wifi.connected_ssid && (
              <Button type="button" variant="outline" disabled={isDisconnecting} onClick={onDisconnect}>
                {isDisconnecting ? "Disconnecting…" : "Disconnect"}
              </Button>
            )}
            <Button
              type="button"
              variant="outline"
              disabled={isScanning}
              onClick={onScan}
              className="gap-1.5"
            >
              <RefreshCw
                className={isScanning ? "size-4 motion-safe:animate-spin" : "size-4"}
                strokeWidth={1.75}
                aria-hidden="true"
              />
              <span>{isScanning ? "Scanning…" : "Scan Networks"}</span>
            </Button>
          </div>
        </CardHeader>

        <CardContent className="space-y-5">
          {scanError && (
            <p
              role="alert"
              className="rounded-lg border border-status-bad/30 bg-status-bad-soft px-3 py-2.5 text-[0.8125rem] text-status-bad"
            >
              {scanError}
            </p>
          )}

          <div className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
              <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
                <span className="font-medium text-foreground">Nearby Networks</span>
                <span className="text-muted-foreground tabular-nums">
                  {scan?.scanned_at
                    ? `Scanned ${formatTimeShort(scan.scanned_at)}${scan.stale ? " · Stale" : ""}`
                    : "Not scanned yet"}
                </span>
              </div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => onSelectConnect({ kind: "hidden" })}
              >
                Join Other Network
              </Button>
            </div>

            {sortedNetworks.length === 0 ? (
              <p className="border-y border-border py-5 text-sm text-muted-foreground">
                No scan results yet. Run a scan to discover nearby Wi-Fi networks.
              </p>
            ) : (
              <div
                className={cn(
                  "divide-y divide-border border-y border-border",
                  sortedNetworks.length > 5 && "max-h-[300px] overflow-y-auto pr-1",
                )}
              >
                {sortedNetworks.map((net) => {
                  const isConnected = wifi.connected_ssid === net.ssid;
                  const matchedProfile = net.saved
                    ? savedProfiles.find((p) => p.ssid === net.ssid)
                    : undefined;
                  const canDirectConnect = Boolean(
                    matchedProfile &&
                      !isConnected &&
                      (matchedProfile.psk_saved || matchedProfile.security === "open"),
                  );
                  const meta = [
                    formatBandLabel(net.band),
                    `${net.freq_mhz} MHz`,
                    `${net.rssi_dbm} dBm`,
                    formatSecurityLabel(net.security),
                    net.saved ? "Saved" : null,
                    net.dbdc_preferred ? "Opposite band" : null,
                  ]
                    .filter(Boolean)
                    .join(" · ");

                  return (
                    <div
                      key={`${net.ssid}-${net.bssid_masked}-${net.freq_mhz}`}
                      className="flex flex-wrap items-center justify-between gap-3 py-3"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="truncate text-sm font-medium text-foreground">{net.ssid}</span>
                          {isConnected && <StatusBadge tone="good" label="Connected" />}
                        </div>
                        <div className="mt-0.5 text-[0.8125rem] text-muted-foreground tabular-nums">
                          {meta}
                        </div>
                      </div>

                      <Button
                        type="button"
                        variant={isConnected ? "ghost" : "outline"}
                        size="sm"
                        onClick={() => {
                          if (canDirectConnect && matchedProfile) {
                            onConnectSaved(matchedProfile);
                          } else {
                            onSelectConnect({ kind: "network", network: net });
                          }
                        }}
                      >
                        {isConnected ? "Configure" : "Connect"}
                      </Button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2 text-[0.8125rem]">
              <span className="font-medium text-foreground">Saved Profiles</span>
              <span className="text-muted-foreground tabular-nums">{savedProfiles.length}</span>
            </div>

            {savedProfiles.length === 0 ? (
              <p className="border-t border-border pt-3 text-sm text-muted-foreground">
                Saved Wi-Fi networks appear here for automatic failover.
              </p>
            ) : (
              <div
                className={cn(
                  "divide-y divide-border border-y border-border",
                  savedProfiles.length > 5 && "max-h-[300px] overflow-y-auto pr-1",
                )}
              >
                {savedProfiles.map((profile) => {
                  const isConnected = wifi.connected_ssid === profile.ssid;
                  const meta = [
                    formatSecurityLabel(profile.security),
                    profile.psk_saved ? "Key saved" : "No key",
                    profile.hidden ? "Hidden" : null,
                    profile.auto_join ? "Auto-join" : "Manual",
                    profile.prefer_opposite_band ? "Opposite band" : null,
                    profile.auto_randomize_mac ? "Randomized MAC" : null,
                  ]
                    .filter(Boolean)
                    .join(" · ");

                  return (
                    <div key={profile.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="truncate text-sm font-medium text-foreground">{profile.ssid}</span>
                          {isConnected && <StatusBadge tone="good" label="Active" />}
                        </div>
                        <div className="mt-0.5 text-[0.8125rem] text-muted-foreground">{meta}</div>
                      </div>

                      <div className="flex shrink-0 items-center gap-1.5">
                        {!isConnected && (
                          <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            onClick={() => onSelectConnect({ kind: "profile", profile })}
                          >
                            Connect
                          </Button>
                        )}
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          disabled={isDeletingProfile}
                          aria-label={`Forget ${profile.ssid}`}
                          onClick={() => setForgetTarget(profile)}
                          className="text-muted-foreground hover:text-status-bad"
                        >
                          <Trash2 className="size-4" strokeWidth={1.75} aria-hidden="true" />
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          <MacCloneDisclosure
            source="wifi"
            currentMac={wifi.mac_clone}
            defaultLabel="Factory / randomized"
            note="Disables Android MAC randomization while active. Applying a new MAC disconnects an active Wi-Fi uplink."
            isPending={isMacPending}
            error={macError}
            onUpdate={onUpdateMac}
          >
            {connectedClients.length > 0 && (
              <div className="flex flex-col gap-2 border-b border-border pb-3 sm:flex-row sm:items-end">
                <Field
                  id="wifi-clone-client-select"
                  label="Clone Connected Client MAC"
                  hint="Copies a connected laptop or phone MAC onto the Wi-Fi repeater for hotel captive-portal handoff."
                  className="flex-1"
                >
                  <Select
                    id="wifi-clone-client-select"
                    value={activeClientId}
                    disabled={isCloningClientMac}
                    onChange={(e) => setSelectedClientId(e.target.value)}
                  >
                    {connectedClients.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name} ({c.ip} · {c.mac_masked})
                      </option>
                    ))}
                  </Select>
                </Field>
                <Button
                  type="button"
                  variant="outline"
                  disabled={isCloningClientMac || !activeClientId}
                  onClick={() => activeClientId && onCloneClientMac(activeClientId)}
                  className="shrink-0"
                >
                  {isCloningClientMac ? "Cloning..." : "Clone Client MAC"}
                </Button>
              </div>
            )}
          </MacCloneDisclosure>
        </CardContent>
      </Card>

      <AlertDialog open={Boolean(forgetTarget)} onOpenChange={(open) => !open && setForgetTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Forget {forgetTarget?.ssid}?</AlertDialogTitle>
            <AlertDialogDescription>
              This removes the saved profile and stored key from the router. Automatic failover will no longer
              join this network until you connect again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (forgetTarget) onDeleteProfile(forgetTarget.id);
                setForgetTarget(null);
              }}
            >
              Forget Profile
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
