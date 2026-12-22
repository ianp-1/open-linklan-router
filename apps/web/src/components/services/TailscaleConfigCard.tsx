import { KeyRound, ServerCog } from "lucide-react";
import type { FormEvent } from "react";
import { FormError, SwitchRow, TextField } from "@/components/form-primitives";
import { SectionCard, SegmentedControl } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";

interface TailscaleConfigCardProps {
  enabled: boolean;
  subnetRoute: boolean;
  lanSubnet: string | null;
  usbSubnet?: string | null;
  ipv6Protection: boolean;
  serverMode: "cloud" | "custom";
  loginServerUrl: string;
  serverError: string | null;
  extraRoutes: string;
  tetherOffloadDisabled: boolean | undefined;
  loginPending: boolean;
  savePending: boolean;
  onEnabledChange: (checked: boolean) => void;
  onSubnetRouteChange: (checked: boolean) => void;
  onIpv6ProtectionChange: (checked: boolean) => void;
  onServerModeChange: (mode: "cloud" | "custom") => void;
  onLoginServerUrlChange: (value: string) => void;
  onExtraRoutesChange: (value: string) => void;
  onRequestLogin: () => void;
  onSave: (e: FormEvent) => void;
}

const SERVER_MODES = [
  { id: "cloud", label: "Tailscale Cloud" },
  { id: "custom", label: "Custom Server" },
] as const;

export function TailscaleConfigCard(p: TailscaleConfigCardProps) {
  return (
    <SectionCard
      icon={ServerCog}
      title="Account & Routing"
      className="h-full"
      contentClassName="flex-1"
      footerClassName="justify-end"
      footer={
        <Button
          type="submit"
          form="tailscale-config-form"
          disabled={p.savePending}
          className="w-full px-5 sm:w-auto"
        >
          {p.savePending ? "Saving…" : "Save Settings"}
        </Button>
      }
    >
      <form id="tailscale-config-form" onSubmit={p.onSave} className="space-y-4">
        <Button
          type="button"
          variant="outline"
          disabled={p.loginPending || p.savePending}
          onClick={p.onRequestLogin}
          className="w-full gap-2"
        >
          <KeyRound className="size-4" strokeWidth={1.75} aria-hidden="true" />
          <span>
            {p.loginPending
              ? "Requesting Login…"
              : p.serverMode === "custom"
                ? "Sign In to Custom Server"
                : "Sign In / Re-authenticate"}
          </span>
        </Button>

        <div className="divide-y divide-border border-y border-border">
          <SwitchRow
            id="ts-enable-sidecar"
            label="Auto-Start on Boot"
            hint="Reconnects VPN automatically after router restarts."
            checked={p.enabled}
            onCheckedChange={p.onEnabledChange}
          />
          {p.lanSubnet && (
            <SwitchRow
              id="ts-subnet-route"
              label="Advertise LAN Subnet"
              hint={`Allows tailnet devices to reach your local ${p.lanSubnet} subnet.`}
              checked={p.subnetRoute}
              onCheckedChange={p.onSubnetRouteChange}
            />
          )}
          <SwitchRow
            id="ts-ipv6-protect"
            label="IPv6 Leak Protection"
            hint="Prevents direct IPv6 traffic bypasses while VPN is active."
            checked={p.ipv6Protection}
            onCheckedChange={p.onIpv6ProtectionChange}
          />
        </div>

        <TechnicalDisclosure
          title="Advanced Routing & Server"
          defaultOpen={p.serverMode === "custom"}
          className="border-t-0 pt-0"
        >
          <div className="space-y-3">
            <div className="space-y-2">
              <div className="text-[0.8125rem] font-medium text-foreground">Control Server</div>
              <SegmentedControl
                mode="tablist"
                ariaLabel="Tailscale control server"
                options={SERVER_MODES}
                value={p.serverMode}
                onChange={p.onServerModeChange}
                className="grid w-full grid-cols-2"
              />
              {p.serverMode === "custom" ? (
                <div className="space-y-1.5">
                  <TextField
                    id="ts-login-server"
                    label="Custom Login Server URL (Headscale or self-hosted)"
                    type="url"
                    inputMode="url"
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    value={p.loginServerUrl}
                    onChange={(e) => p.onLoginServerUrlChange(e.target.value)}
                    placeholder="https://headscale.example.com"
                    aria-invalid={Boolean(p.serverError)}
                    className="tabular-mono"
                  />
                  <FormError message={p.serverError} />
                </div>
              ) : (
                <p className="text-[0.8125rem] text-muted-foreground">
                  Uses Tailscale coordination (<span className="tabular-mono">login.tailscale.com</span>).
                </p>
              )}
            </div>
            <TextField
              id="ts-extra-routes"
              label="Extra Advertised CIDRs"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              value={p.extraRoutes}
              onChange={(e) => p.onExtraRoutesChange(e.target.value)}
              placeholder={p.usbSubnet ?? "198.51.100.0/24"}
              className="tabular-mono"
            />
            <div className="flex items-center justify-between text-[0.8125rem]">
              <span className="text-muted-foreground">Hardware Offload Guard</span>
              <span className="font-medium text-foreground">
                {p.tetherOffloadDisabled ? "Protected (Safe)" : "Stock"}
              </span>
            </div>
          </div>
        </TechnicalDisclosure>
      </form>
    </SectionCard>
  );
}
