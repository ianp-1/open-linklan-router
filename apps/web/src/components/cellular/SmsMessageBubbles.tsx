import { Check, Copy, Trash2 } from "lucide-react";
import { useState } from "react";
import type { ConfirmPrompt, SmsMessage } from "@/api/types";
import { copyWithToast } from "@/components/shared";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

interface SmsMessageBubblesProps {
  messages: SmsMessage[];
  isDeleting: boolean;
  onDeleteMessage: (id: string) => void;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}

export function SmsMessageBubbles({
  messages,
  isDeleting,
  onDeleteMessage,
  onRequestConfirm,
  onToast,
}: SmsMessageBubblesProps) {
  const [copiedId, setCopiedId] = useState<string | null>(null);

  if (messages.length === 0) {
    return (
      <div className="flex min-h-[240px] flex-col items-center justify-center px-4 text-center">
        <p className="text-sm font-medium text-foreground">No messages in this conversation</p>
        <p className="mt-1 text-[0.8125rem] text-muted-foreground">
          Enter a phone number above or type below to send an SMS through the router SIM.
        </p>
      </div>
    );
  }

  return (
    <div className="space-y-3">
      {messages.map((msg) => {
        const outbound = msg.direction === "outbound";
        const copied = copiedId === msg.id;
        return (
          <div
            key={msg.id}
            className={cn("group flex flex-col gap-1", outbound ? "items-end" : "items-start")}
          >
            <div
              className={cn(
                "flex max-w-[85%] items-end gap-1.5 sm:max-w-[78%]",
                outbound ? "flex-row-reverse" : "flex-row",
              )}
            >
              <div
                className={cn(
                  "rounded-2xl px-3.5 py-2.5 text-sm leading-relaxed break-words",
                  outbound
                    ? "rounded-br-sm bg-primary text-primary-foreground"
                    : "rounded-bl-sm bg-secondary text-secondary-foreground",
                )}
              >
                {msg.body}
              </div>

              <button
                type="button"
                disabled={isDeleting}
                aria-label="Delete message"
                onClick={() =>
                  onRequestConfirm({
                    title: "Delete Message?",
                    description: "Permanently delete this SMS message from the router?",
                    confirmLabel: "Delete",
                    destructive: true,
                    onConfirm: () => onDeleteMessage(msg.id),
                  })
                }
                className="inline-flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-full text-muted-foreground opacity-70 outline-none transition-opacity hover:bg-status-bad-soft hover:text-status-bad focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8 sm:min-w-8 [@media(hover:hover)]:opacity-0 [@media(hover:hover)]:group-hover:opacity-100"
              >
                <Trash2 className="size-3.5" aria-hidden="true" />
              </button>
            </div>

            {msg.otp_code && (
              <button
                type="button"
                onClick={async () => {
                  const ok = await copyWithToast(msg.otp_code ?? "", `OTP ${msg.otp_code} copied.`, onToast);
                  if (ok) {
                    setCopiedId(msg.id);
                    window.setTimeout(() => setCopiedId((cur) => (cur === msg.id ? null : cur)), 1800);
                  }
                }}
                className="inline-flex min-h-11 items-center gap-1.5 rounded-full border border-border bg-card px-3 py-1 text-[0.8125rem] font-medium text-primary-text outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring active:scale-[0.98] sm:min-h-9"
              >
                {copied ? (
                  <Check className="size-3.5 text-status-good" aria-hidden="true" />
                ) : (
                  <Copy className="size-3.5" aria-hidden="true" />
                )}
                <span className="tabular-nums">
                  {copied ? `Copied ${msg.otp_code}` : `Copy OTP ${msg.otp_code}`}
                </span>
              </button>
            )}

            <div className="px-1 text-[0.8125rem] text-muted-foreground tabular-nums">
              {formatTimeShort(msg.timestamp)}
              {outbound ? ` · ${safeEnumLabel(msg.delivery_status)}` : ""}
            </div>
          </div>
        );
      })}
    </div>
  );
}
