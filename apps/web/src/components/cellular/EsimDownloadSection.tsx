import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Eye, EyeOff, Plus, QrCode } from "lucide-react";
import { type ChangeEvent, type FormEvent, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type { SseEsimProgressData } from "@/api/types";
import { Field, TextField } from "@/components/form-primitives";
import { SectionCard } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { Separator } from "@/components/ui/separator";
import { useApiMutation } from "@/hooks/useApiMutation";
import { parseLpaActivationCode } from "@/lib/qr";
import { safeEnumLabel } from "@/lib/sse";

export function EsimDownloadSection({
  activationCode,
  onActivationCodeChange,
  onToast,
}: {
  activationCode: string;
  onActivationCodeChange: (code: string) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const progressQuery = useQuery<SseEsimProgressData | null>({
    queryKey: ["esim-progress"],
    queryFn: () => null,
    enabled: false,
  });

  const [confirmationCode, setConfirmationCode] = useState("");
  const [showCc, setShowCc] = useState(false);
  const [decodingQr, setDecodingQr] = useState(false);
  const qrInputRef = useRef<HTMLInputElement>(null);

  const handleQrImageSelect = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    type BarcodeDetectorCtor = new (opts?: {
      formats?: string[];
    }) => {
      detect: (source: ImageBitmap) => Promise<Array<{ rawValue?: string }>>;
    };
    const Detector = (globalThis as { BarcodeDetector?: BarcodeDetectorCtor }).BarcodeDetector;
    if (!Detector || typeof createImageBitmap !== "function") {
      return onToast("Browser QR decoding is unavailable here. Paste the LPA:1$ activation code manually.");
    }
    setDecodingQr(true);
    let bitmap: ImageBitmap | null = null;
    try {
      bitmap = await createImageBitmap(file);
      const codes = await new Detector({ formats: ["qr_code"] }).detect(bitmap);
      const match =
        codes.find(
          (c) => typeof c.rawValue === "string" && c.rawValue.trim().toUpperCase().startsWith("LPA:"),
        )?.rawValue ?? codes.find((c) => typeof c.rawValue === "string" && c.rawValue.trim())?.rawValue;
      if (!match)
        return onToast("No QR code found in the selected image. Paste the LPA:1$ activation code manually.");
      onActivationCodeChange(match.trim());
      onToast("Decoded eSIM QR code into Activation Code.");
    } catch {
      onToast("Could not decode QR image. Paste the LPA:1$ activation code manually.");
    } finally {
      bitmap?.close();
      setDecodingQr(false);
    }
  };

  const downloadMut = useApiMutation({
    mutationFn: routerApi.downloadEsim,
    onSuccess: (res) => {
      const isComplete = res.phase === "complete";
      const isCcRequired = res.phase === "cc_required" || res.confirmation_code_required;
      const isPprRequired = res.phase === "ppr_required";
      const isPaused = isCcRequired || isPprRequired;
      queryClient.setQueryData<SseEsimProgressData>(["esim-progress"], {
        timestamp: new Date().toISOString(),
        session_id: res.session_id,
        active: !isComplete && !isPaused && res.phase !== "error" && res.phase !== "cancelled",
        phase: res.phase,
        step: isComplete ? 5 : isPaused ? 3 : 4,
        total_steps: 5,
        phase_label: isComplete
          ? "Profile installed"
          : isCcRequired
            ? "Confirmation code required"
            : isPprRequired
              ? "Carrier policy confirmation required"
              : "Processing eSIM download on Slot 1",
        iccid_masked: res.iccid_masked ?? null,
        error_message: null,
      });
      if (isComplete) {
        void queryClient.invalidateQueries({ queryKey: ["esim-euicc"] });
        void queryClient.invalidateQueries({ queryKey: ["esim-notifications"] });
      }
      onToast(
        isCcRequired
          ? "Enter the carrier confirmation code above and retry Download eSIM."
          : isPprRequired
            ? "Carrier policy confirmation required. Retry Download eSIM to continue."
            : `eSIM download accepted (${safeEnumLabel(res.phase)}).`,
      );
    },
    onToast,
    errorFallback: "eSIM download failed.",
  });

  const cancelMut = useApiMutation({
    mutationFn: routerApi.cancelEsimDownload,
    invalidate: [["esim-euicc"]],
    onSuccess: (res) => {
      queryClient.setQueryData<SseEsimProgressData | null>(["esim-progress"], null);
      onToast(res.message || "eSIM download session cancelled.");
    },
    onToast,
    errorFallback: "Failed to cancel eSIM session.",
  });

  const parsedLpa = parseLpaActivationCode(activationCode);
  const progress = progressQuery.data;
  const ccRequired = Boolean(parsedLpa.ccRequired || progress?.phase === "cc_required");

  const handleDownloadSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!activationCode.trim()) return onToast("Paste an LPA activation code first.");
    downloadMut.mutate({
      activation_code: activationCode.trim(),
      confirmation_code: confirmationCode.trim() || null,
      ppr_confirmed: true,
    });
  };

  const ccInput = (label: string) => (
    <Field id="esim-confirm-code" label={label}>
      <div className="flex gap-2">
        <Input
          id="esim-confirm-code"
          type={showCc ? "text" : "password"}
          inputMode="numeric"
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          value={confirmationCode}
          onChange={(e) => setConfirmationCode(e.target.value)}
          placeholder="0000"
          className="flex-1 tabular-mono"
        />
        <Button
          type="button"
          variant="outline"
          size="icon"
          aria-label={showCc ? "Hide confirmation code" : "Show confirmation code"}
          onClick={() => setShowCc((prev) => !prev)}
          className="shrink-0"
        >
          {showCc ? (
            <EyeOff className="size-4" aria-hidden="true" />
          ) : (
            <Eye className="size-4" aria-hidden="true" />
          )}
        </Button>
      </div>
    </Field>
  );

  return (
    <SectionCard
      title="Add eSIM Profile"
      className="h-full"
      contentClassName="flex-1"
      headerRight={
        <>
          <input
            ref={qrInputRef}
            type="file"
            accept="image/*"
            onChange={(e) => void handleQrImageSelect(e)}
            className="sr-only"
            aria-label="Upload eSIM QR code image"
          />
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={decodingQr}
            onClick={() => qrInputRef.current?.click()}
            className="gap-1.5"
          >
            <QrCode className="size-3.5" aria-hidden="true" />
            <span>{decodingQr ? "Decoding..." : "Upload QR Image"}</span>
          </Button>
        </>
      }
      footer={
        <Button
          type="submit"
          form="esim-download-form"
          disabled={downloadMut.isPending}
          className="w-full gap-1.5"
        >
          <Plus className="size-4" aria-hidden="true" />
          <span>{downloadMut.isPending ? "Starting Download…" : "Download eSIM"}</span>
        </Button>
      }
    >
      <form id="esim-download-form" onSubmit={handleDownloadSubmit} className="space-y-3">
        <TextField
          id="esim-lpa-input"
          label="Activation Code (LPA:1$)"
          value={activationCode}
          onChange={(e) => onActivationCodeChange(e.target.value)}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          placeholder="LPA:1$smdp.example.test$MATCHING-ID"
          className="tabular-mono"
        />

        {parsedLpa.valid && (
          <div className="break-all border-y border-border py-2 text-[0.8125rem] text-muted-foreground tabular-mono">
            SM-DP+: {parsedLpa.smdp} · Matching ID: {parsedLpa.matchingId || "EID-bound (none)"}
          </div>
        )}

        {ccRequired ? (
          ccInput("Confirmation Code (required)")
        ) : (
          <TechnicalDisclosure title="Carrier Options" className="border-t-0 pt-0">
            {ccInput("Confirmation Code (optional)")}
          </TechnicalDisclosure>
        )}
      </form>

      {progress && (
        <>
          <Separator className="my-4" />
          <div className="space-y-2 text-[0.8125rem]">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-medium text-foreground tabular-nums">
                Step {progress.step}/{progress.total_steps}: {progress.phase_label}
              </span>
              {progress.active && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={cancelMut.isPending}
                  onClick={() => cancelMut.mutate()}
                  className="px-3"
                >
                  {cancelMut.isPending ? "Cancelling…" : "Cancel Download"}
                </Button>
              )}
            </div>
            {progress.phase === "cc_required" && !progress.error_message && (
              <p className="text-muted-foreground">
                Enter the carrier confirmation code above and retry Download eSIM.
              </p>
            )}
            {progress.phase === "ppr_required" && !progress.error_message && (
              <p className="text-muted-foreground">
                Carrier policy confirmation required. Retry Download eSIM to continue.
              </p>
            )}
            {progress.error_message && <p className="text-status-bad">{progress.error_message}</p>}
          </div>
        </>
      )}
    </SectionCard>
  );
}
