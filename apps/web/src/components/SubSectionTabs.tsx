import type React from "react";
import { cn } from "@/lib/utils";

export interface SubTabItem<T extends string = string> {
  id: T;
  label: string;
}

interface SubSectionTabsProps<T extends string> {
  ariaLabel: string;
  items: readonly SubTabItem<T>[];
  activeId: T;
  onSelect: (id: T) => void;
  onPrefetch?: (id: T) => void;
}

export function SubSectionTabs<T extends string>({
  ariaLabel,
  items,
  activeId,
  onSelect,
  onPrefetch,
}: SubSectionTabsProps<T>) {
  const handleKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (items.length <= 1) return;
    let nextIndex: number | null = null;
    if (e.key === "ArrowRight") nextIndex = (index + 1) % items.length;
    else if (e.key === "ArrowLeft") nextIndex = (index - 1 + items.length) % items.length;
    else if (e.key === "Home") nextIndex = 0;
    else if (e.key === "End") nextIndex = items.length - 1;
    if (nextIndex === null) return;
    e.preventDefault();
    onSelect(items[nextIndex].id);
    const parent = e.currentTarget.parentElement;
    const buttons = parent?.querySelectorAll<HTMLButtonElement>('[role="tab"]');
    buttons?.[nextIndex]?.focus();
  };

  return (
    <div className="no-scrollbar w-fit max-w-full overflow-x-auto">
      <div
        role="tablist"
        aria-label={ariaLabel}
        className="inline-flex min-w-max flex-nowrap items-center gap-1 rounded-[10px] bg-muted p-1"
      >
        {items.map((item, idx) => {
          const selected = item.id === activeId;
          return (
            <button
              key={item.id}
              type="button"
              role="tab"
              tabIndex={selected ? 0 : -1}
              aria-selected={selected}
              onClick={() => onSelect(item.id)}
              onMouseEnter={() => onPrefetch?.(item.id)}
              onFocus={() => onPrefetch?.(item.id)}
              onTouchStart={() => onPrefetch?.(item.id)}
              onKeyDown={(e) => handleKeyDown(e, idx)}
              className={cn(
                "min-h-11 shrink-0 rounded-[8px] px-3.5 py-2 text-[0.8125rem] font-medium whitespace-nowrap transition-[background-color,color,box-shadow] duration-150 outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8 sm:py-1",
                selected
                  ? "bg-card text-foreground shadow-xs"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              {item.label}
            </button>
          );
        })}
      </div>
    </div>
  );
}
