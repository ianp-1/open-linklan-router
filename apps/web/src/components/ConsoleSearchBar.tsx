import { Search, X } from "lucide-react";
import { type KeyboardEvent as ReactKeyboardEvent, useEffect, useId, useMemo, useRef, useState } from "react";
import type { SectionId } from "@/api/types";
import { Button } from "@/components/ui/button";
import { type SearchIndexItem, searchSettings } from "@/lib/searchIndex";
import { cn } from "@/lib/utils";

const SEARCH_INPUT_CLASS =
  "flex w-full min-w-0 rounded-full border border-input bg-card py-1.5 text-foreground shadow-xs outline-none transition-[color,box-shadow] placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 dark:bg-input/30 [&::-webkit-search-cancel-button]:hidden";

interface ConsoleSearchBarProps {
  onNavigate: (path: string) => void;
  onPrefetchSection?: (section: SectionId, sub?: string) => void;
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

function scrollAndHighlightCard(cardTitle: string): void {
  const needle = cardTitle.trim().toLowerCase();
  let attempts = 0;
  const maxAttempts = 12;

  const tryFind = () => {
    const titles = document.querySelectorAll<HTMLElement>('[data-slot="card-title"]');
    for (const el of titles) {
      const text = el.textContent?.trim().toLowerCase() ?? "";
      if (text.includes(needle)) {
        const card = el.closest<HTMLElement>('[data-slot="card"]') ?? el;
        card.scrollIntoView({ behavior: "smooth", block: "center" });
        card.classList.add("ring-2", "ring-primary/60", "transition-shadow");
        window.setTimeout(() => {
          card.classList.remove("ring-2", "ring-primary/60", "transition-shadow");
        }, 1600);
        return;
      }
    }
    attempts += 1;
    if (attempts < maxAttempts) {
      window.setTimeout(tryFind, 50);
    }
  };

  window.requestAnimationFrame(tryFind);
}

function parseSubFromPath(path: string): string | undefined {
  const clean = path.split("?")[0] ?? path;
  const seg = clean.split("/")[2];
  return seg || undefined;
}

export function ConsoleSearchBar({ onNavigate, onPrefetchSection }: ConsoleSearchBarProps) {
  const [query, setQuery] = useState("");
  const [desktopOpen, setDesktopOpen] = useState(false);
  const [mobileOpen, setMobileOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);

  const containerRef = useRef<HTMLDivElement>(null);
  const desktopInputRef = useRef<HTMLInputElement>(null);
  const mobileInputRef = useRef<HTMLInputElement>(null);
  const listboxId = useId();

  const results = useMemo(() => searchSettings(query), [query]);

  useEffect(() => {
    const onGlobalKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (window.matchMedia("(min-width: 768px)").matches) {
          desktopInputRef.current?.focus();
          setDesktopOpen(true);
        } else {
          setMobileOpen(true);
        }
        return;
      }
      if (event.key === "/" && !event.metaKey && !event.ctrlKey && !event.altKey) {
        if (isEditableElement(event.target)) return;
        event.preventDefault();
        if (window.matchMedia("(min-width: 768px)").matches) {
          desktopInputRef.current?.focus();
          setDesktopOpen(true);
        } else {
          setMobileOpen(true);
        }
      }
    };
    document.addEventListener("keydown", onGlobalKeyDown);
    return () => document.removeEventListener("keydown", onGlobalKeyDown);
  }, []);

  useEffect(() => {
    if (!desktopOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        setDesktopOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [desktopOpen]);

  useEffect(() => {
    if (mobileOpen) {
      window.setTimeout(() => mobileInputRef.current?.focus(), 40);
    }
  }, [mobileOpen]);

  const handleSelect = (item: SearchIndexItem) => {
    onPrefetchSection?.(item.sectionId, parseSubFromPath(item.path));
    setDesktopOpen(false);
    setMobileOpen(false);
    setQuery("");
    desktopInputRef.current?.blur();
    onNavigate(item.path);
    if (item.cardTitle) {
      scrollAndHighlightCard(item.cardTitle);
    }
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      if (!desktopOpen) setDesktopOpen(true);
      setActiveIndex((prev) => (results.length > 0 ? (prev + 1) % results.length : 0));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex((prev) => (results.length > 0 ? (prev - 1 + results.length) % results.length : 0));
    } else if (event.key === "Enter") {
      const target = results[activeIndex];
      if (target) {
        event.preventDefault();
        handleSelect(target);
      }
    } else if (event.key === "Escape") {
      event.preventDefault();
      setDesktopOpen(false);
      setMobileOpen(false);
      desktopInputRef.current?.blur();
    }
  };

  const renderResults = (idPrefix: string) => {
    if (results.length === 0) {
      return (
        <div className="px-3.5 py-6 text-center text-[0.8125rem] text-muted-foreground">
          No matching settings found for &ldquo;{query.trim()}&rdquo;.
        </div>
      );
    }
    return (
      <div className="py-1.5">
        <div className="px-3.5 pb-1 text-[0.8125rem] font-medium text-muted-foreground">
          {query.trim() ? "Matches" : "Quick Jump"}
        </div>
        {results.map((item, idx) => {
          const active = idx === activeIndex;
          return (
            <button
              key={item.id}
              id={`${idPrefix}-${item.id}`}
              type="button"
              role="option"
              aria-selected={active}
              onMouseEnter={() => setActiveIndex(idx)}
              onClick={() => handleSelect(item)}
              className={cn(
                "flex min-h-11 w-full flex-col items-start justify-center px-3.5 py-2 text-left outline-none transition-colors",
                active ? "bg-accent text-accent-foreground" : "text-foreground hover:bg-muted/60",
              )}
            >
              <span className="truncate text-sm font-medium leading-snug">{item.title}</span>
              <span className="truncate text-[0.8125rem] text-muted-foreground">{item.section}</span>
            </button>
          );
        })}
      </div>
    );
  };

  return (
    <>
      <div ref={containerRef} className="relative hidden md:block">
        <Search
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
          strokeWidth={1.75}
          aria-hidden="true"
        />
        <input
          ref={desktopInputRef}
          type="search"
          role="combobox"
          aria-label="Search settings"
          aria-expanded={desktopOpen}
          aria-controls={desktopOpen ? listboxId : undefined}
          aria-activedescendant={
            desktopOpen && results[activeIndex] ? `desktop-opt-${results[activeIndex].id}` : undefined
          }
          value={query}
          onFocus={() => setDesktopOpen(true)}
          onChange={(e) => {
            setQuery(e.target.value);
            setActiveIndex(0);
            if (!desktopOpen) setDesktopOpen(true);
          }}
          onKeyDown={handleKeyDown}
          placeholder="Search settings..."
          className={cn(SEARCH_INPUT_CLASS, "min-h-9 w-56 pr-12 pl-9 text-sm lg:w-64")}
        />
        {query ? (
          <button
            type="button"
            aria-label="Clear search"
            onClick={() => {
              setQuery("");
              desktopInputRef.current?.focus();
            }}
            className="absolute top-1/2 right-2.5 inline-flex size-6 -translate-y-1/2 items-center justify-center rounded-full text-muted-foreground hover:bg-muted hover:text-foreground"
          >
            <X className="size-3.5" aria-hidden="true" />
          </button>
        ) : (
          <kbd className="pointer-events-none absolute top-1/2 right-2.5 hidden -translate-y-1/2 rounded border border-border bg-muted px-1.5 py-0.5 text-[0.8125rem] leading-none font-medium text-muted-foreground lg:inline-flex">
            ⌘K
          </kbd>
        )}

        {desktopOpen && (
          <div
            id={listboxId}
            role="listbox"
            aria-label="Settings search results"
            data-testid="settings-search-results"
            className="smooth-shadow-ring-lg absolute top-full right-0 z-50 mt-2 max-h-[min(24rem,65dvh)] w-80 overflow-y-auto rounded-xl bg-popover text-popover-foreground outline-none"
          >
            {renderResults("desktop-opt")}
          </div>
        )}
      </div>

      <Button
        type="button"
        variant="outline"
        size="icon"
        aria-label="Search settings"
        data-testid="mobile-search-btn"
        onClick={() => setMobileOpen(true)}
        className="size-10 shrink-0 md:hidden"
      >
        <Search className="size-4" strokeWidth={1.75} aria-hidden="true" />
      </Button>

      {mobileOpen && (
        <div
          className="fixed inset-0 z-50 flex items-start justify-center bg-black/50 p-4 pt-[12vh] md:hidden"
          onPointerDown={(e) => {
            if (e.target === e.currentTarget) setMobileOpen(false);
          }}
        >
          <div
            role="dialog"
            aria-modal="true"
            aria-label="Search settings"
            className="smooth-shadow-ring-lg w-full max-w-md space-y-3 rounded-xl bg-popover p-4 text-popover-foreground outline-none"
          >
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-base font-semibold text-foreground">Search Settings</h2>
              <button
                type="button"
                aria-label="Close search"
                onClick={() => setMobileOpen(false)}
                className="inline-flex size-9 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
              >
                <X className="size-4" aria-hidden="true" />
              </button>
            </div>
            <div className="relative">
              <Search
                className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
                strokeWidth={1.75}
                aria-hidden="true"
              />
              <input
                ref={mobileInputRef}
                type="search"
                aria-label="Search settings"
                value={query}
                onChange={(e) => {
                  setQuery(e.target.value);
                  setActiveIndex(0);
                }}
                onKeyDown={handleKeyDown}
                placeholder="Search settings..."
                className={cn(SEARCH_INPUT_CLASS, "min-h-11 pr-9 pl-9 text-base sm:min-h-9 md:text-sm")}
              />
              {query && (
                <button
                  type="button"
                  aria-label="Clear search"
                  onClick={() => {
                    setQuery("");
                    mobileInputRef.current?.focus();
                  }}
                  className="absolute top-1/2 right-2.5 inline-flex size-7 -translate-y-1/2 items-center justify-center rounded-full text-muted-foreground hover:bg-muted hover:text-foreground"
                >
                  <X className="size-3.5" aria-hidden="true" />
                </button>
              )}
            </div>
            <div
              role="listbox"
              aria-label="Settings search results"
              className="max-h-[min(20rem,55dvh)] overflow-y-auto border-t border-border"
            >
              {renderResults("mobile-opt")}
            </div>
          </div>
        </div>
      )}
    </>
  );
}
