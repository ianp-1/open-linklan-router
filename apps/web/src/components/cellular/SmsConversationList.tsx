import { Bell, MessageSquare, Search, SquarePen } from "lucide-react";
import type { SmsThreadsResponse } from "@/api/types";
import { avatarLabel } from "@/components/cellular/SmsThreadPane";
import { QueryState } from "@/components/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { formatTimeShort } from "@/lib/sse";
import { cn } from "@/lib/utils";

type SmsThread = SmsThreadsResponse["threads"][number];

interface SmsConversationListProps {
  threads: SmsThread[];
  filteredThreads: SmsThread[];
  activeThreadId: string | null;
  composingNew: boolean;
  unreadTotal: number;
  mobileShowChat: boolean;
  showForwarding: boolean;
  search: string;
  isPending: boolean;
  isError: boolean;
  hasData: boolean;
  onRetry: () => void;
  onToggleForwarding: () => void;
  onNewMessage: () => void;
  onSearchChange: (value: string) => void;
  onSelectThread: (thr: SmsThread) => void;
}

export function SmsConversationList({
  threads,
  filteredThreads,
  activeThreadId,
  composingNew,
  unreadTotal,
  mobileShowChat,
  showForwarding,
  search,
  isPending,
  isError,
  hasData,
  onRetry,
  onToggleForwarding,
  onNewMessage,
  onSearchChange,
  onSelectThread,
}: SmsConversationListProps) {
  return (
    <Card className={cn(mobileShowChat && "hidden lg:flex")}>
      <CardHeader>
        <div className="flex min-w-0 items-center gap-2">
          <MessageSquare
            className="size-4 shrink-0 text-primary-text"
            strokeWidth={1.75}
            aria-hidden="true"
          />
          <CardTitle>Messages</CardTitle>
          {unreadTotal > 0 && <Badge className="tabular-nums">{unreadTotal}</Badge>}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          <Button
            type="button"
            variant={showForwarding ? "default" : "outline"}
            size="sm"
            aria-label="Forwarding settings"
            onClick={onToggleForwarding}
            className="min-h-11 px-2.5 sm:min-h-9"
          >
            <Bell className="size-3.5" aria-hidden="true" />
            <span>Forwarding</span>
          </Button>
          <Button type="button" variant="outline" size="icon" aria-label="New message" onClick={onNewMessage}>
            <SquarePen className="size-4" aria-hidden="true" />
          </Button>
        </div>
      </CardHeader>

      <CardContent className="space-y-3">
        <div className="relative">
          <Search
            className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
            aria-hidden="true"
          />
          <Input
            value={search}
            onChange={(e) => onSearchChange(e.target.value)}
            placeholder="Search conversations…"
            aria-label="Search messages"
            className="rounded-full pl-9"
          />
        </div>

        <div className="space-y-1 lg:max-h-[460px] lg:overflow-y-auto">
          <QueryState
            isPending={isPending}
            isError={isError}
            hasData={hasData}
            loadingLabel="Loading conversations…"
            errorLabel="Unable to load messages."
            onRetry={onRetry}
          >
            {filteredThreads.length === 0 ? (
              <p className="py-4 text-sm text-muted-foreground">
                {threads.length === 0 ? "No SMS conversations yet." : "No matching conversations."}
              </p>
            ) : (
              filteredThreads.map((thr) => {
                const selected = !composingNew && activeThreadId === thr.thread_id;
                return (
                  <button
                    key={thr.thread_id}
                    type="button"
                    aria-current={selected ? "true" : undefined}
                    onClick={() => onSelectThread(thr)}
                    className={cn(
                      "flex min-h-11 w-full items-center gap-3 rounded-xl px-2.5 py-2.5 text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring active:scale-[0.99]",
                      selected ? "bg-accent/70" : "hover:bg-accent/35",
                    )}
                  >
                    <div className="relative flex shrink-0 items-center">
                      <span
                        className={cn(
                          "absolute -left-1.5 size-2 rounded-full",
                          thr.unread_count > 0 ? "bg-primary" : "bg-transparent",
                        )}
                        aria-hidden="true"
                      />
                      <div className="flex size-10 items-center justify-center rounded-full bg-secondary text-[0.8125rem] font-semibold text-foreground tabular-nums">
                        {avatarLabel(thr.address)}
                      </div>
                    </div>
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="flex items-center justify-between gap-2">
                        <span className="min-w-0 truncate text-sm font-semibold text-foreground tabular-nums">
                          {thr.address}
                        </span>
                        <span className="shrink-0 text-[0.8125rem] text-muted-foreground tabular-nums">
                          {formatTimeShort(thr.last_message_at)}
                        </span>
                      </div>
                      <div className="flex items-center justify-between gap-2 text-[0.8125rem] text-muted-foreground">
                        <span className="min-w-0 truncate">{thr.messages.at(-1)?.body ?? ""}</span>
                        {thr.latest_otp_code && (
                          <Badge className="shrink-0 bg-status-good-soft px-2 py-0 text-[0.8125rem] text-status-good tabular-nums">
                            {thr.latest_otp_code}
                          </Badge>
                        )}
                      </div>
                    </div>
                  </button>
                );
              })
            )}
          </QueryState>
        </div>
      </CardContent>
    </Card>
  );
}
