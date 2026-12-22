import { ChevronRight, HelpCircle } from "lucide-react";
import { type ReactNode, useId, useState } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";

interface InfoHintProps {
  label: string;
  text: string;
  className?: string;
}

export function formatInfoHintAriaLabel(label: string): string {
  const cleaned = label.trim().replace(/^about\s+/i, "");
  return `About ${cleaned || "this setting"}`;
}

export function InfoHint({ label, text, className }: InfoHintProps) {
  const [open, setOpen] = useState(false);

  return (
    <Tooltip open={open} onOpenChange={setOpen}>
      <TooltipTrigger asChild>
        <button
          type="button"
          aria-label={formatInfoHintAriaLabel(label)}
          aria-expanded={open}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            setOpen((prev) => !prev);
          }}
          className={cn(
            "relative inline-flex size-6 shrink-0 items-center justify-center rounded-full text-muted-foreground outline-none transition-colors before:absolute before:-inset-2.5 before:content-[''] hover:bg-secondary hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring sm:before:hidden",
            className,
          )}
        >
          <HelpCircle className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
        </button>
      </TooltipTrigger>
      <TooltipContent
        side="top"
        sideOffset={6}
        className="max-w-64 px-3 py-2 text-left text-[0.8125rem] leading-snug font-normal"
      >
        {text}
      </TooltipContent>
    </Tooltip>
  );
}

interface TechnicalDisclosureProps {
  title: string;
  children: ReactNode;
  defaultOpen?: boolean;
  summary?: string;
  className?: string;
}

export function TechnicalDisclosure({
  title,
  children,
  defaultOpen = false,
  summary,
  className,
}: TechnicalDisclosureProps) {
  const [open, setOpen] = useState(defaultOpen);
  const contentId = useId();

  return (
    <div className={cn("border-t border-border pt-2.5", className)}>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={contentId}
        onClick={() => setOpen((prev) => !prev)}
        className="flex min-h-11 w-full items-center justify-between gap-2 rounded-md text-left text-[0.8125rem] font-medium text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8"
      >
        <span className="truncate">{title}</span>
        <span className="flex shrink-0 items-center gap-2">
          {!open && summary ? (
            <span className="max-w-[10rem] truncate text-[0.8125rem] font-normal text-muted-foreground tabular-nums">
              {summary}
            </span>
          ) : null}
          <ChevronRight
            className={cn("size-4 shrink-0 transition-transform duration-150", open && "rotate-90")}
            strokeWidth={1.75}
            aria-hidden="true"
          />
        </span>
      </button>
      {open && (
        <div id={contentId} className="pt-2.5">
          {children}
        </div>
      )}
    </div>
  );
}
