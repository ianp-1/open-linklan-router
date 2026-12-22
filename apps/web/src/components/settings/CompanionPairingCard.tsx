import { useQuery } from "@tanstack/react-query";
import { Copy, QrCode, Trash2 } from "lucide-react";
import { type FormEvent, useState } from "react";
import { routerApi } from "@/api/client";
import type { AuthTokenCreatedResponse, ConfirmPrompt } from "@/api/types";
import { QrCodeSvg } from "@/components/QrCodeSvg";
import { copyWithToast, QueryState } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { useApiMutation } from "@/hooks/useApiMutation";

export function CompanionPairingCard({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const [tokenLabel, setTokenLabel] = useState("");
  const [createdToken, setCreatedToken] = useState<AuthTokenCreatedResponse | null>(null);

  const tokensQuery = useQuery({ queryKey: ["auth-tokens"], queryFn: routerApi.listAuthTokens });

  const mintMut = useApiMutation({
    mutationFn: (label: string) => routerApi.createAuthToken({ label, expires_in_days: 365 }),
    invalidate: [["auth-tokens"]],
    onSuccess: (res) => {
      setCreatedToken(res);
      onToast("iOS 27 pairing token generated.");
    },
    onToast,
    errorFallback: "Failed to create pairing token.",
  });

  const revokeMut = useApiMutation({
    mutationFn: (id: string) => routerApi.deleteAuthToken(id),
    invalidate: [["auth-tokens"]],
    onSuccess: () => onToast("Pairing token revoked."),
    onToast,
    errorFallback: "Failed to revoke pairing token.",
  });

  const tokens = tokensQuery.data?.tokens ?? [];

  const handleMint = (e: FormEvent) => {
    e.preventDefault();
    if (!tokenLabel.trim()) return onToast("Enter a device label for the pairing token.");
    mintMut.mutate(tokenLabel.trim());
  };

  return (
    <Card className="h-full">
      <CardHeader className="justify-start">
        <QrCode className="size-4 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
        <CardTitle>iOS 27 Companion Pairing</CardTitle>
      </CardHeader>
      <CardContent className="flex-1 space-y-4">
        <form onSubmit={handleMint} className="flex gap-2">
          <Input
            value={tokenLabel}
            onChange={(e) => setTokenLabel(e.target.value)}
            aria-label="iOS pairing device label"
            placeholder="Companion device"
            enterKeyHint="done"
            maxLength={64}
            className="min-w-0 flex-1"
          />
          <Button type="submit" disabled={mintMut.isPending} className="shrink-0">
            {mintMut.isPending ? "Minting…" : "Pair QR"}
          </Button>
        </form>

        {createdToken && (
          <>
            <Separator />
            <div className="flex flex-col items-center gap-3 text-center">
              <QrCodeSvg value={createdToken.qr_payload} label="iOS 27 Bearer pairing QR code" />
              <div className="w-full break-all text-[0.8125rem] text-muted-foreground tabular-mono">
                {createdToken.qr_payload}
              </div>
              <Button
                type="button"
                variant="outline"
                onClick={() => void copyWithToast(createdToken.token, "Bearer token copied.", onToast)}
                className="w-full gap-1.5"
              >
                <Copy className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                <span>Copy Bearer Token</span>
              </Button>
            </div>
          </>
        )}

        <div className="divide-y divide-border text-[0.8125rem]">
          <QueryState
            isError={tokensQuery.isError}
            hasData={Boolean(tokensQuery.data)}
            errorLabel="Unable to load pairing tokens."
            onRetry={() => void tokensQuery.refetch()}
          >
            {tokens.length === 0 ? (
              <p className="py-2 text-muted-foreground">No companion pairing tokens minted yet.</p>
            ) : (
              tokens.map((tok) => (
                <div key={tok.id} className="flex items-center justify-between gap-2 py-2.5">
                  <div className="min-w-0">
                    <div className="truncate font-medium text-foreground">{tok.label}</div>
                    <div className="truncate text-muted-foreground tabular-nums">
                      <span className="tabular-mono">{tok.token_prefix}…</span> ·{" "}
                      {tok.created_at.slice(0, 10)}
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={revokeMut.isPending}
                    aria-label={`Revoke token for ${tok.label}`}
                    onClick={() =>
                      onRequestConfirm({
                        title: `Revoke "${tok.label}"?`,
                        description:
                          "This immediately invalidates the companion Bearer token. Re-pair the device to reconnect.",
                        confirmLabel: "Revoke Token",
                        destructive: true,
                        onConfirm: async () => {
                          await revokeMut.mutateAsync(tok.id);
                        },
                      })
                    }
                    className="min-h-11 shrink-0 gap-1 px-2.5 text-status-bad hover:bg-status-bad-soft sm:h-7 sm:min-h-7 sm:px-2"
                  >
                    <Trash2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                    <span>Revoke</span>
                  </Button>
                </div>
              ))
            )}
          </QueryState>
        </div>
      </CardContent>
      <CardFooter className="text-[0.8125rem] text-muted-foreground tabular-nums">
        <span>
          {tokens.length} active {tokens.length === 1 ? "token" : "tokens"}
        </span>
        <span>365-day bearer validity</span>
      </CardFooter>
    </Card>
  );
}
