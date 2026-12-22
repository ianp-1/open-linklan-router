import { RefreshCw } from "lucide-react";
import type { SmsForwardQueueStatus } from "@/api/types";
import { StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";

interface SmsForwardingRetryQueueProps {
  queue?: SmsForwardQueueStatus;
  isFetching: boolean;
  onRefresh: () => void;
}

export function SmsForwardingRetryQueue({ queue, isFetching, onRefresh }: SmsForwardingRetryQueueProps) {
  const title = queue
    ? `Offline Retry Queue (${queue.pending_count} / ${queue.max_entries})`
    : "Offline Retry Queue";
  const capacityText = queue ? ` (up to ${queue.max_entries} entries)` : "";

  return (
    <TechnicalDisclosure title={title}>
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
          <span className="text-muted-foreground">
            Failed deliveries are buffered locally{capacityText} and retried automatically.
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={isFetching}
            onClick={onRefresh}
            className="gap-1.5"
          >
            <RefreshCw
              className={isFetching ? "size-3.5 motion-safe:animate-spin" : "size-3.5"}
              aria-hidden="true"
            />
            <span>Refresh Queue</span>
          </Button>
        </div>
        {!queue || queue.entries.length === 0 ? (
          <p className="py-2 text-sm text-muted-foreground">Retry queue is empty.</p>
        ) : (
          <div className="divide-y divide-border border-y border-border text-[0.8125rem]">
            {queue.entries.map((entry) => (
              <div
                key={entry.id}
                className="flex flex-wrap items-center justify-between gap-2 py-2.5 tabular-nums"
              >
                <div className="min-w-0">
                  <div className="font-medium text-foreground">
                    {safeEnumLabel(entry.sink)} · msg {entry.message_id}
                  </div>
                  <div className="text-muted-foreground">
                    Attempts: {entry.attempts} · Next retry: {formatTimeShort(entry.next_retry_at)}
                    {entry.last_error ? ` · ${entry.last_error}` : ""}
                  </div>
                </div>
                <StatusBadge tone="warn" label={`Retry #${entry.attempts}`} />
              </div>
            ))}
          </div>
        )}
      </div>
    </TechnicalDisclosure>
  );
}
