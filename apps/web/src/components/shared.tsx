import type { ComponentType, ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { InfoHint } from "@/components/ui/info-hint";
import { Skeleton } from "@/components/ui/skeleton";
import { copyToClipboard } from "@/lib/format";
import { cn } from "@/lib/utils";

export { formatConnectionLabel, StatusBadge, type StatusTone } from "@/components/status";

export function QueryState({
  isPending,
  isError,
  hasData,
  loadingLabel,
  errorLabel,
  onRetry,
  children,
}: {
  isPending?: boolean;
  isError: boolean;
  hasData: boolean;
  loadingLabel?: string;
  errorLabel: string;
  onRetry: () => void;
  children: ReactNode;
}) {
  if (isPending && !hasData) {
    return (
      <div className="space-y-3 py-2" aria-busy="true">
        <span className="sr-only">{loadingLabel ?? "Loading..."}</span>
        <Skeleton className="h-4 w-44" />
        <Skeleton className="h-10 w-full rounded-lg" />
      </div>
    );
  }
  if (isError && !hasData) {
    return (
      <div className="flex flex-wrap items-center justify-between gap-2 py-2 text-sm">
        <span className="text-status-bad">{errorLabel}</span>
        <Button type="button" variant="outline" onClick={onRetry}>
          Retry
        </Button>
      </div>
    );
  }
  return <>{children}</>;
}

export interface SectionCardQuery {
  isPending?: boolean;
  isError: boolean;
  data?: unknown;
  refetch: () => unknown;
}

export function SectionCard({
  icon: Icon,
  title,
  hint,
  hintLabel,
  headerRight,
  query,
  hasData,
  loadingLabel,
  errorLabel,
  className,
  contentClassName = "space-y-4",
  footer,
  footerClassName,
  children,
}: {
  icon?: ComponentType<{ className?: string; strokeWidth?: number; "aria-hidden"?: boolean | "true" }>;
  title: ReactNode;
  hint?: string;
  hintLabel?: string;
  headerRight?: ReactNode;
  query?: SectionCardQuery;
  hasData?: boolean;
  loadingLabel?: string;
  errorLabel?: string;
  className?: string;
  contentClassName?: string;
  footer?: ReactNode;
  footerClassName?: string;
  children: ReactNode;
}) {
  const titleText = typeof title === "string" ? title : undefined;
  return (
    <Card className={className}>
      <CardHeader className="gap-3">
        <div className="flex flex-wrap items-center gap-2">
          {Icon && (
            <Icon className="size-4 shrink-0 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
          )}
          <CardTitle>{title}</CardTitle>
          {hint && <InfoHint label={hintLabel ?? titleText ?? "Details"} text={hint} />}
        </div>
        {headerRight && <div className="flex flex-wrap items-center gap-2">{headerRight}</div>}
      </CardHeader>
      <CardContent className={contentClassName}>
        {query ? (
          <QueryState
            isPending={query.isPending}
            isError={query.isError}
            hasData={hasData ?? Boolean(query.data)}
            loadingLabel={loadingLabel}
            errorLabel={errorLabel ?? "Unable to load data."}
            onRetry={() => void query.refetch()}
          >
            {children}
          </QueryState>
        ) : (
          children
        )}
      </CardContent>
      {footer && <CardFooter className={footerClassName}>{footer}</CardFooter>}
    </Card>
  );
}

export function SegmentedControl<T extends string>({
  options,
  value,
  onChange,
  ariaLabel,
  mode = "pressed",
  className,
}: {
  options: ReadonlyArray<{ id: T; label: string; disabled?: boolean }>;
  value: T;
  onChange: (next: T) => void;
  ariaLabel: string;
  mode?: "pressed" | "tablist";
  className?: string;
}) {
  const isTabs = mode === "tablist";
  const btnCls = (selected: boolean, disabled?: boolean) =>
    cn(
      "min-h-10 rounded-md px-3 text-[0.8125rem] font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8",
      selected ? "bg-card text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
      disabled && !selected && "opacity-60",
    );

  if (isTabs) {
    return (
      <div
        className={cn("inline-flex rounded-[10px] bg-muted p-1", className)}
        role="tablist"
        aria-label={ariaLabel}
      >
        {options.map((opt, idx) => {
          const selected = value === opt.id;
          return (
            <button
              key={opt.id}
              type="button"
              role="tab"
              tabIndex={selected ? 0 : -1}
              aria-selected={selected}
              disabled={opt.disabled}
              onClick={() => onChange(opt.id)}
              onKeyDown={(e) => {
                let nextIdx: number | null = null;
                if (e.key === "ArrowRight") nextIdx = (idx + 1) % options.length;
                else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + options.length) % options.length;
                else if (e.key === "Home") nextIdx = 0;
                else if (e.key === "End") nextIdx = options.length - 1;
                if (nextIdx === null) return;
                e.preventDefault();
                onChange(options[nextIdx].id);
                e.currentTarget.parentElement
                  ?.querySelectorAll<HTMLButtonElement>('[role="tab"]')
                  ?.[nextIdx]?.focus();
              }}
              className={btnCls(selected, opt.disabled)}
            >
              {opt.label}
            </button>
          );
        })}
      </div>
    );
  }

  return (
    <fieldset
      aria-label={ariaLabel}
      className={cn("inline-flex rounded-lg border border-border bg-muted/50 p-0.5", className)}
    >
      {options.map((opt) => {
        const selected = value === opt.id;
        return (
          <button
            key={opt.id}
            type="button"
            aria-pressed={selected}
            disabled={opt.disabled}
            onClick={() => onChange(opt.id)}
            className={btnCls(selected, opt.disabled)}
          >
            {opt.label}
          </button>
        );
      })}
    </fieldset>
  );
}

export interface KeyValueItem {
  label: string;
  value: ReactNode;
  mono?: boolean;
  nums?: boolean;
}

export function KeyValueGrid({
  items,
  className = "grid grid-cols-2 gap-3 text-[0.8125rem] sm:grid-cols-4",
}: {
  items: readonly KeyValueItem[];
  className?: string;
}) {
  return (
    <dl className={className}>
      {items.map((item) => (
        <div key={item.label}>
          <dt className="text-muted-foreground">{item.label}</dt>
          <dd
            className={cn(
              "mt-0.5 font-medium text-foreground",
              item.mono && "tabular-mono",
              item.nums && "tabular-nums",
            )}
          >
            {item.value}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export async function copyWithToast(
  text: string,
  successMessage: string,
  onToast: (msg: string) => void,
): Promise<boolean> {
  const ok = await copyToClipboard(text);
  onToast(ok ? successMessage : "Clipboard unavailable.");
  return ok;
}
