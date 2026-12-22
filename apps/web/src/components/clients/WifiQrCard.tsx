import { Copy, QrCode } from "lucide-react";
import { formatSoftApSecurityLabel, type SoftApSecurityType } from "@/components/clients/softapConfig";
import { QrCodeSvg } from "@/components/QrCodeSvg";
import { copyWithToast } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";

export function WifiQrCard({
  ssid,
  securityType,
  txPowerDbmLabel,
  passphraseMasked,
  isOpen,
  canRenderQr,
  wifiQrPayload,
  onToast,
}: {
  ssid: string;
  securityType: SoftApSecurityType;
  txPowerDbmLabel: string | null;
  passphraseMasked?: string | null;
  isOpen: boolean;
  canRenderQr: boolean;
  wifiQrPayload: string;
  onToast: (msg: string) => void;
}) {
  return (
    <Card className="h-full">
      <CardHeader className="justify-start">
        <QrCode className="size-4 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
        <CardTitle>Join via QR Code</CardTitle>
      </CardHeader>

      <CardContent className="flex flex-1 flex-col items-center justify-center gap-5">
        {canRenderQr ? (
          <QrCodeSvg value={wifiQrPayload} label={`Wi-Fi QR code for ${ssid}`} />
        ) : (
          <div className="flex size-[180px] items-center justify-center rounded-lg border border-dashed border-border bg-muted/40 px-4 text-center text-[0.8125rem] text-muted-foreground">
            Enter a passphrase to preview the Wi-Fi join QR code.
          </div>
        )}

        <dl className="w-full divide-y divide-border border-y border-border text-[0.8125rem]">
          <div className="flex items-center justify-between gap-3 py-2.5">
            <dt className="text-muted-foreground">Network</dt>
            <dd className="truncate font-semibold text-foreground">{ssid || "--"}</dd>
          </div>
          <div className="flex items-center justify-between gap-3 py-2.5">
            <dt className="text-muted-foreground">Security</dt>
            <dd className="font-medium text-foreground">{formatSoftApSecurityLabel(securityType)}</dd>
          </div>
          {txPowerDbmLabel && (
            <div className="flex items-center justify-between gap-3 py-2.5">
              <dt className="text-muted-foreground">TX Power</dt>
              <dd className="font-medium text-foreground tabular-nums">{txPowerDbmLabel}</dd>
            </div>
          )}
          <div className="flex items-center justify-between gap-3 py-2.5">
            <dt className="text-muted-foreground">Passphrase</dt>
            <dd className="truncate font-medium text-foreground tabular-mono">
              {isOpen ? "None (Open)" : (passphraseMasked ?? "••••••••")}
            </dd>
          </div>
        </dl>
      </CardContent>

      <CardFooter>
        <Button
          type="button"
          variant="outline"
          disabled={!canRenderQr}
          onClick={() => void copyWithToast(wifiQrPayload, "Wi-Fi QR payload copied.", onToast)}
          className="w-full gap-2"
        >
          <Copy className="size-4" strokeWidth={1.75} aria-hidden="true" />
          <span>Copy Wi-Fi QR String</span>
        </Button>
      </CardFooter>
    </Card>
  );
}
