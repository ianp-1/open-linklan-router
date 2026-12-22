import { Cable } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import type {
  EthernetIpConfig,
  EthernetRole,
  EthernetRoleUpdateRequest,
  EthernetWanStatus,
  WanMacUpdateRequest,
  WanMode,
} from "@/api/types";
import { FormError, RadioPills, SwitchRow, TextField } from "@/components/form-primitives";
import { MacCloneDisclosure } from "@/components/services/MacCloneDisclosure";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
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
import { InfoHint, TechnicalDisclosure } from "@/components/ui/info-hint";
import {
  canSwitchEthernetRole,
  DEFAULT_ETHERNET_IP,
  type EthernetIpDraft,
  ethernetIpToDraft,
  formatUsbRole,
  isEthernetIpEqual,
  validateEthernetIpDraft,
} from "@/lib/wan";

const ROLE_OPTIONS: ReadonlyArray<{ value: EthernetRole; label: string; hint: string }> = [
  { value: "wan", label: "WAN In", hint: "Uses USB-C Ethernet as a wired internet uplink." },
  {
    value: "lan_tether",
    label: "LAN Out",
    hint: "Shares router internet with wired USB-C Ethernet devices.",
  },
];

const IP_MODE_OPTIONS = [
  { value: "dhcp", label: "DHCP" },
  { value: "static", label: "Static" },
] as const;

export function EthernetTetherCard({
  ethernet,
  wanMode,
  isPending,
  isIpPending,
  isMacPending,
  conflictError,
  ipError,
  macError,
  onClearConflict,
  onUpdate,
  onUpdateIp,
  onUpdateMac,
}: {
  ethernet: EthernetWanStatus;
  wanMode: WanMode;
  isPending: boolean;
  isIpPending: boolean;
  isMacPending: boolean;
  conflictError: string | null;
  ipError: string | null;
  macError: string | null;
  onClearConflict: () => void;
  onUpdate: (body: EthernetRoleUpdateRequest) => void;
  onUpdateIp: (body: EthernetIpConfig) => void;
  onUpdateMac: (body: WanMacUpdateRequest) => void;
}) {
  const [confirmQuietAp, setConfirmQuietAp] = useState(false);
  const currentIp = ethernet.ip_config ?? DEFAULT_ETHERNET_IP;
  const [ipDraft, setIpDraft] = useState<EthernetIpDraft>(() => ethernetIpToDraft(currentIp));
  const [ipTouched, setIpTouched] = useState(false);

  const ipMode = currentIp.mode;
  const ipCidr = currentIp.ipv4_cidr ?? "";
  const ipGateway = currentIp.gateway ?? "";
  const ipDnsCsv = (currentIp.dns_servers ?? []).join(", ");
  const ipDomains = currentIp.domains ?? "";
  useEffect(() => {
    setIpDraft({
      mode: ipMode === "static" ? "static" : "dhcp",
      ipv4Cidr: ipCidr,
      gateway: ipGateway,
      dnsServersText: ipDnsCsv,
      domains: ipDomains,
    });
    setIpTouched(false);
  }, [ipMode, ipCidr, ipGateway, ipDnsCsv, ipDomains]);

  const lanOutCheck = canSwitchEthernetRole(wanMode, "lan_tether");
  const activeRoleOption = ROLE_OPTIONS.find((o) => o.value === ethernet.role) ?? ROLE_OPTIONS[0];
  const ipLocked = ethernet.role === "lan_tether";
  const ipCheck = validateEthernetIpDraft(ipDraft);
  const ipDirty = !ipCheck.ok || !isEthernetIpEqual(currentIp, ipCheck.value);
  const ipFieldDisabled = isIpPending || ipLocked;

  const setIpField = <K extends keyof EthernetIpDraft>(key: K, val: EthernetIpDraft[K]) => {
    setIpDraft((prev) => ({ ...prev, [key]: val }));
    setIpTouched(true);
  };

  const handleIpSubmit = (e: FormEvent) => {
    e.preventDefault();
    setIpTouched(true);
    if (!ipLocked && ipCheck.ok) onUpdateIp(ipCheck.value);
  };

  const handleRoleChange = (role: EthernetRole) => {
    if (role === ethernet.role || (role === "lan_tether" && !lanOutCheck.allowed)) return;
    if (conflictError) onClearConflict();
    onUpdate({ role, quiet_ap: ethernet.quiet_ap });
  };

  const telemetryItems = [
    { label: "Ethernet Link", value: ethernet.carrier ? "Connected" : "Unplugged" },
    ...(ethernet.carrier
      ? [
          {
            label: "Link Speed",
            value: ethernet.speed_mbps !== null ? `${ethernet.speed_mbps} Mbps` : "--",
            nums: true,
          },
          {
            label: "Duplex",
            value: ethernet.duplex
              ? ethernet.duplex.charAt(0).toUpperCase() + ethernet.duplex.slice(1)
              : "--",
          },
        ]
      : []),
    {
      label: "USB Tethering",
      value: (
        <span className={ethernet.rndis_up ? "text-status-good" : undefined}>
          {ethernet.rndis_up ? "Active" : "Inactive"}
        </span>
      ),
    },
  ];

  return (
    <>
      <SectionCard
        icon={Cable}
        title="Ethernet & USB Tethering"
        className="h-full"
        contentClassName="flex-1 space-y-4"
        headerRight={
          <StatusBadge
            tone={ethernet.usb_role === "none" ? "neutral" : "accent"}
            label={formatUsbRole(ethernet.usb_role)}
          />
        }
        footer="Role and Quiet AP changes apply immediately."
        footerClassName="text-[0.8125rem] text-muted-foreground"
      >
        <KeyValueGrid
          items={telemetryItems}
          className="grid grid-cols-2 gap-4 border-t border-border pt-4 text-[0.8125rem]"
        />

        <div className="space-y-2 border-t border-border pt-4">
          <div className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-foreground">
            <span>Ethernet Role</span>
            <InfoHint label="Ethernet Role" text={activeRoleOption.hint} />
          </div>
          <RadioPills
            name="wan-ethernet-role"
            legend="USB-C Ethernet role"
            value={ethernet.role}
            disabled={isPending}
            options={ROLE_OPTIONS.map((o) => ({
              value: o.value,
              label: o.label,
              disabled: o.value === "lan_tether" && !lanOutCheck.allowed,
            }))}
            onChange={handleRoleChange}
          />
          {!lanOutCheck.allowed && <p className="text-[0.8125rem] text-status-warn">{lanOutCheck.reason}</p>}
          <FormError message={conflictError} banner />
        </div>

        <SwitchRow
          id="wan-quiet-ap"
          label="Quiet AP"
          hint="Turns off the local Wi-Fi hotspot when tethering over USB to a travel router."
          checked={ethernet.quiet_ap}
          disabled={isPending}
          onCheckedChange={(next) =>
            next ? setConfirmQuietAp(true) : onUpdate({ role: ethernet.role, quiet_ap: false })
          }
          className="border-t border-border pb-0"
        />

        <TechnicalDisclosure title="IPv4 Addressing (DHCP / Static)">
          <form onSubmit={handleIpSubmit} className="space-y-3">
            <RadioPills
              name="wan-ethernet-ip-mode"
              legend="Ethernet IPv4 mode"
              value={ipDraft.mode}
              disabled={ipFieldDisabled}
              options={IP_MODE_OPTIONS}
              onChange={(mode) => setIpField("mode", mode)}
            />

            {ipDraft.mode === "static" && (
              <div className="space-y-3">
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <TextField
                    id="wan-eth-ipv4-cidr"
                    label="IPv4 CIDR"
                    value={ipDraft.ipv4Cidr}
                    disabled={ipFieldDisabled}
                    placeholder="192.168.10.2/24"
                    onChange={(e) => setIpField("ipv4Cidr", e.target.value)}
                    className="tabular-mono"
                  />
                  <TextField
                    id="wan-eth-gateway"
                    label="Gateway"
                    value={ipDraft.gateway}
                    disabled={ipFieldDisabled}
                    placeholder="192.168.10.1"
                    onChange={(e) => setIpField("gateway", e.target.value)}
                    className="tabular-mono"
                  />
                </div>
                <TextField
                  id="wan-eth-dns"
                  label="DNS Servers"
                  hint="1 to 4 IPv4 addresses separated by commas."
                  value={ipDraft.dnsServersText}
                  disabled={ipFieldDisabled}
                  placeholder="1.1.1.1, 9.9.9.9"
                  onChange={(e) => setIpField("dnsServersText", e.target.value)}
                  className="tabular-mono"
                />
                <TextField
                  id="wan-eth-domains"
                  label="Search Domains (optional)"
                  value={ipDraft.domains}
                  disabled={ipFieldDisabled}
                  placeholder="home.arpa"
                  onChange={(e) => setIpField("domains", e.target.value)}
                />
              </div>
            )}

            {ipLocked && (
              <p className="text-[0.8125rem] text-status-warn">
                Static IP and DHCP settings apply only when Ethernet is in WAN In role.
              </p>
            )}
            <FormError message={ipTouched && !ipCheck.ok ? ipCheck.error : null} />
            <FormError message={ipError} />

            <div className="flex justify-end">
              <Button type="submit" size="sm" disabled={ipFieldDisabled || !ipCheck.ok || !ipDirty}>
                {isIpPending ? "Saving…" : "Save IP Config"}
              </Button>
            </div>
          </form>
        </TechnicalDisclosure>

        <MacCloneDisclosure
          source="ethernet"
          currentMac={ethernet.mac_clone}
          defaultLabel="Factory default"
          note="Re-applied automatically when the USB-Ethernet adapter is re-plugged."
          isPending={isMacPending}
          error={macError}
          onUpdate={onUpdateMac}
        />
      </SectionCard>

      <AlertDialog open={confirmQuietAp} onOpenChange={setConfirmQuietAp}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Turn off local Wi-Fi?</AlertDialogTitle>
            <AlertDialogDescription>
              Quiet AP disables the router&apos;s local Wi-Fi hotspot until you turn it back on. All wireless
              clients will disconnect; keep USB tethering or Ethernet LAN Out connected to reach this console.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                setConfirmQuietAp(false);
                onUpdate({ role: ethernet.role, quiet_ap: true });
              }}
            >
              Turn Off Local Wi-Fi
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
