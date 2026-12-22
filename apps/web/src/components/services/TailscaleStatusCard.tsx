import { Check, Copy, ExternalLink, Shield, X } from "lucide-react";
import { useState } from "react";
import type { TailscaleLoginResponse, TailscaleStatus } from "@/api/types";
import { QrCodeSvg } from "@/components/QrCodeSvg";
import { copyWithToast, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

export function isSafeExternalHttpUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw.trim());
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

interface TailscaleStatusCardProps {
  data: TailscaleStatus | undefined;
  loginSession: TailscaleLoginResponse | null;
  authUrl: string | null;
  powerPending: boolean;
  onTogglePower: (checked: boolean) => void;
  onDismissAuth: () => void;
  onToast: (msg: string) => void;
}

export function TailscaleStatusCard({
  data,
  loginSession,
  authUrl,
  powerPending,
  onTogglePower,
  onDismissAuth,
  onToast,
}: TailscaleStatusCardProps) {
  const [copiedSelfIp, setCopiedSelfIp] = useState(false);

  return (
    <Card>
      <CardHeader className="gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <span
            className={cn(
              "flex size-10 shrink-0 items-center justify-center rounded-xl",
              data?.running ? "bg-primary/12 text-primary-text" : "bg-muted text-muted-foreground",
            )}
            aria-hidden="true"
          >
            <Shield className="size-5" strokeWidth={1.75} />
          </span>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle>{data?.tailnet_name ?? "Tailscale Mesh"}</CardTitle>
              <StatusBadge
                tone={
                  data?.state === "running"
                    ? "good"
                    : data?.state === "needs_login" || data?.state === "starting"
                      ? "warn"
                      : "neutral"
                }
                label={safeEnumLabel(data?.state ?? "stopped")}
              />
            </div>
            <p className="truncate text-[0.8125rem] text-muted-foreground">
              {data?.login_server ? `Control: ${data.login_server}` : "Tailscale coordination server"}
            </p>
          </div>
        </div>
        <div className="flex items-center gap-3">
          <span className="text-[0.8125rem] font-medium text-muted-foreground">
            {powerPending ? "Updating…" : data?.running ? "Connected" : "Disconnected"}
          </span>
          <Switch
            aria-label="Connect Tailscale"
            checked={data?.running ?? false}
            disabled={powerPending}
            onCheckedChange={onTogglePower}
          />
        </div>
      </CardHeader>

      <CardContent className="space-y-4">
        <dl className="grid grid-cols-1 gap-4 border-t border-border pt-4 text-[0.8125rem] sm:grid-cols-3">
          <div>
            <dt className="text-muted-foreground">This Device IP</dt>
            <dd className="mt-0.5 flex items-center gap-1.5">
              {data?.tailnet_ip ? (
                <Button
                  type="button"
                  variant="ghost"
                  onClick={async () => {
                    if (await copyWithToast(data.tailnet_ip ?? "", "Tailnet IP copied.", onToast)) {
                      setCopiedSelfIp(true);
                      setTimeout(() => setCopiedSelfIp(false), 1500);
                    }
                  }}
                  aria-label={`Copy router Tailnet IP ${data.tailnet_ip}`}
                  className="-ml-2 gap-1.5 px-2 tabular-mono"
                >
                  <span>{data.tailnet_ip}</span>
                  {copiedSelfIp ? (
                    <Check className="size-3.5 text-status-good" aria-hidden="true" />
                  ) : (
                    <Copy className="size-3.5 text-muted-foreground" aria-hidden="true" />
                  )}
                </Button>
              ) : (
                <span className="font-medium text-muted-foreground tabular-mono">--</span>
              )}
            </dd>
          </div>
          <div className="min-w-0">
            <dt className="text-muted-foreground">MagicDNS</dt>
            <dd className="mt-1 break-all font-medium text-foreground tabular-mono">
              {data?.magic_dns_name ?? "--"}
            </dd>
          </div>
          <div>
            <dt className="text-muted-foreground">Devices Online</dt>
            <dd className="mt-1 font-medium text-foreground tabular-nums">{data?.peers_online ?? 0}</dd>
          </div>
        </dl>

        {authUrl && (
          <div className="flex flex-col gap-4 border-t border-border pt-4 sm:flex-row sm:items-center">
            {(loginSession?.qr_supported ?? true) && (
              <QrCodeSvg value={authUrl} label="Tailscale sign-in QR code" />
            )}
            <div className="min-w-0 flex-1 space-y-3">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <div className="text-sm font-semibold text-foreground">Authenticate This Router</div>
                  <p className="text-[0.8125rem] text-muted-foreground">
                    Scan the QR code or open the sign-in link to authorize this node on your tailnet.
                  </p>
                </div>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  aria-label="Dismiss login link"
                  onClick={onDismissAuth}
                >
                  <X className="size-4" aria-hidden="true" />
                </Button>
              </div>
              <div className="break-all text-[0.8125rem] text-muted-foreground tabular-mono">{authUrl}</div>
              <div className="flex flex-wrap gap-2">
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => void copyWithToast(authUrl, "Auth URL copied.", onToast)}
                  className="gap-2"
                >
                  <Copy className="size-4" strokeWidth={1.75} aria-hidden="true" />
                  <span>Copy URL</span>
                </Button>
                <Button
                  type="button"
                  disabled={!isSafeExternalHttpUrl(authUrl)}
                  onClick={() => {
                    if (!isSafeExternalHttpUrl(authUrl))
                      return onToast("Login URL must start with https:// or http://.");
                    window.open(authUrl, "_blank", "noopener,noreferrer");
                  }}
                  className="gap-2"
                >
                  <ExternalLink className="size-4" strokeWidth={1.75} aria-hidden="true" />
                  <span>Open Login</span>
                </Button>
              </div>
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
