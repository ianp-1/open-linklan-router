import { ArrowUp } from "lucide-react";
import type { FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { calculateSmsSegments } from "@/lib/cellular";

interface SmsComposeFormProps {
  body: string;
  slot: 0 | 1 | null;
  isSending: boolean;
  onBodyChange: (value: string) => void;
  onSlotChange: (slot: 0 | 1 | null) => void;
  onSubmit: (e: FormEvent) => void;
}

export function SmsComposeForm({
  body,
  slot,
  isSending,
  onBodyChange,
  onSlotChange,
  onSubmit,
}: SmsComposeFormProps) {
  const seg = calculateSmsSegments(body);
  const showCounter = body.length > 0 && (seg.encoding === "ucs2" || seg.segments > 1);
  const encodingLabel = seg.encoding === "ucs2" ? "UCS-2" : "GSM-7";

  return (
    <form onSubmit={onSubmit} className="border-t border-border bg-card px-4 py-3">
      <div className="flex items-center gap-2">
        <Select
          aria-label="SMS SIM slot"
          value={slot === null ? "" : String(slot)}
          onChange={(e) => {
            const v = e.target.value;
            onSlotChange(v === "0" ? 0 : v === "1" ? 1 : null);
          }}
          wrapperClassName="w-[5.75rem] shrink-0"
          className="min-h-10 rounded-full pl-3 pr-7 text-[0.8125rem] sm:min-h-9"
        >
          {slot === null && <option value="">Active SIM</option>}
          <option value="1">Slot 1</option>
          <option value="0">Slot 0</option>
        </Select>
        <Input
          value={body}
          onChange={(e) => onBodyChange(e.target.value)}
          placeholder="Text Message"
          aria-label="SMS message body"
          enterKeyHint="send"
          className="min-h-10 min-w-0 flex-1 rounded-full px-4 sm:min-h-9"
        />
        <Button
          type="submit"
          size="icon"
          disabled={isSending || !body.trim()}
          aria-label="Send"
          className="size-10 shrink-0 rounded-full sm:size-9"
        >
          <ArrowUp className="size-4" strokeWidth={2.25} aria-hidden="true" />
        </Button>
      </div>
      {showCounter && (
        <p className="mt-1.5 px-2 text-[0.8125rem] text-muted-foreground tabular-nums">
          {encodingLabel} · {seg.units}/{seg.segments <= 1 ? seg.singleLimit : seg.multiLimit * seg.segments}{" "}
          {seg.segments === 1 ? "(1 part)" : `(${seg.segments} parts)`}
        </p>
      )}
    </form>
  );
}
