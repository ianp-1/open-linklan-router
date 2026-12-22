import { ArrowLeft, Trash2 } from "lucide-react";
import type { FormEvent } from "react";
import type { ConfirmPrompt, SmsThreadsResponse } from "@/api/types";
import { SmsComposeForm } from "@/components/cellular/SmsComposeForm";
import { SmsMessageBubbles } from "@/components/cellular/SmsMessageBubbles";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

type SmsThread = SmsThreadsResponse["threads"][number];

export function avatarLabel(address: string): string {
  const digits = address.replace(/\D/g, "");
  return digits.length >= 2 ? digits.slice(-2) : address.trim().slice(0, 2).toUpperCase() || "SMS";
}

interface SmsThreadPaneProps {
  activeThread: SmsThread | null;
  mobileShowChat: boolean;
  recipient: string;
  body: string;
  slot: 0 | 1 | null;
  isDeleting: boolean;
  isSending: boolean;
  onBack: () => void;
  onRecipientChange: (value: string) => void;
  onBodyChange: (value: string) => void;
  onSlotChange: (slot: 0 | 1 | null) => void;
  onSend: (e: FormEvent) => void;
  onDeleteMessage: (id: string) => void;
  onDeleteThread: (threadId: string) => Promise<void>;
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}

export function SmsThreadPane({
  activeThread,
  mobileShowChat,
  recipient,
  body,
  slot,
  isDeleting,
  isSending,
  onBack,
  onRecipientChange,
  onBodyChange,
  onSlotChange,
  onSend,
  onDeleteMessage,
  onDeleteThread,
  onRequestConfirm,
  onToast,
}: SmsThreadPaneProps) {
  return (
    <Card
      className={cn(
        "min-h-[460px] justify-between gap-0 overflow-hidden p-0 lg:h-[580px]",
        !mobileShowChat && "hidden lg:flex",
      )}
    >
      <CardHeader className="flex-nowrap gap-3 border-b border-border px-5 py-3.5">
        <div className="flex min-w-0 items-center gap-3">
          <Button
            type="button"
            variant="outline"
            size="icon"
            aria-label="Back to conversations"
            onClick={onBack}
            className="shrink-0 lg:hidden"
          >
            <ArrowLeft className="size-4" aria-hidden="true" />
          </Button>
          {activeThread ? (
            <div className="flex min-w-0 items-center gap-2.5">
              <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-secondary text-[0.8125rem] font-semibold text-foreground tabular-nums">
                {avatarLabel(activeThread.address)}
              </div>
              <div className="min-w-0">
                <div className="truncate text-base font-semibold text-foreground tabular-nums">
                  {activeThread.address}
                </div>
                <div className="text-[0.8125rem] text-muted-foreground">
                  Text Message · {activeThread.messages.length}{" "}
                  {activeThread.messages.length === 1 ? "message" : "messages"}
                </div>
              </div>
            </div>
          ) : (
            <div className="flex flex-1 items-center gap-2">
              <span className="text-[0.8125rem] font-medium text-muted-foreground">To:</span>
              <Input
                type="tel"
                inputMode="tel"
                autoComplete="tel"
                value={recipient}
                onChange={(e) => onRecipientChange(e.target.value)}
                placeholder="+15550148820"
                aria-label="SMS recipient"
                className="max-w-[240px] rounded-full tabular-nums"
              />
            </div>
          )}
        </div>
        {activeThread && (
          <Button
            type="button"
            variant="outline"
            size="icon"
            disabled={isDeleting}
            aria-label="Delete conversation"
            onClick={() =>
              onRequestConfirm({
                title: "Delete Conversation?",
                description: `Delete all messages with ${activeThread.address}? This cannot be undone.`,
                confirmLabel: "Delete",
                destructive: true,
                onConfirm: () => onDeleteThread(activeThread.thread_id),
              })
            }
            className="shrink-0 border-status-bad/25 bg-status-bad-soft/55 text-status-bad hover:bg-status-bad-soft"
          >
            <Trash2 className="size-4" aria-hidden="true" />
          </Button>
        )}
      </CardHeader>

      <CardContent className="flex-1 overflow-y-auto px-5 py-4">
        <SmsMessageBubbles
          messages={activeThread?.messages ?? []}
          isDeleting={isDeleting}
          onDeleteMessage={onDeleteMessage}
          onRequestConfirm={onRequestConfirm}
          onToast={onToast}
        />
      </CardContent>

      <SmsComposeForm
        body={body}
        slot={slot}
        isSending={isSending}
        onBodyChange={onBodyChange}
        onSlotChange={onSlotChange}
        onSubmit={onSend}
      />
    </Card>
  );
}
