import * as React from "react";
import { createPortal } from "react-dom";
import { cn } from "@/lib/utils";

const TooltipProviderContext = React.createContext<{ delayDuration: number }>({
  delayDuration: 0,
});

function TooltipProvider({
  delayDuration = 0,
  children,
}: {
  delayDuration?: number;
  skipDelayDuration?: number;
  disableHoverableContent?: boolean;
  children: React.ReactNode;
}) {
  const value = React.useMemo(() => ({ delayDuration }), [delayDuration]);
  return <TooltipProviderContext.Provider value={value}>{children}</TooltipProviderContext.Provider>;
}

interface TooltipContextValue {
  open: boolean;
  setOpen: (next: boolean) => void;
  scheduleOpen: () => void;
  cancelOpen: () => void;
  triggerRef: React.RefObject<HTMLElement | null>;
  contentId: string;
}

const TooltipContext = React.createContext<TooltipContextValue | null>(null);

function Tooltip({
  open: controlledOpen,
  defaultOpen = false,
  onOpenChange,
  delayDuration,
  children,
}: {
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  delayDuration?: number;
  children: React.ReactNode;
}) {
  const provider = React.useContext(TooltipProviderContext);
  const [uncontrolledOpen, setUncontrolledOpen] = React.useState(defaultOpen);
  const open = controlledOpen ?? uncontrolledOpen;
  const triggerRef = React.useRef<HTMLElement | null>(null);
  const timerRef = React.useRef<number | null>(null);
  const contentId = React.useId();
  const effectiveDelay = delayDuration ?? provider.delayDuration;

  const setOpen = React.useCallback(
    (next: boolean) => {
      if (controlledOpen === undefined) setUncontrolledOpen(next);
      onOpenChange?.(next);
    },
    [controlledOpen, onOpenChange],
  );

  const cancelOpen = React.useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const scheduleOpen = React.useCallback(() => {
    cancelOpen();
    if (effectiveDelay <= 0) {
      setOpen(true);
      return;
    }
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      setOpen(true);
    }, effectiveDelay);
  }, [cancelOpen, effectiveDelay, setOpen]);

  React.useEffect(() => cancelOpen, [cancelOpen]);

  const ctx = React.useMemo<TooltipContextValue>(
    () => ({ open, setOpen, scheduleOpen, cancelOpen, triggerRef, contentId }),
    [open, setOpen, scheduleOpen, cancelOpen, contentId],
  );

  return <TooltipContext.Provider value={ctx}>{children}</TooltipContext.Provider>;
}

function mergeRefs<T>(
  a: React.Ref<T> | undefined,
  b: React.MutableRefObject<T | null>,
): React.RefCallback<T> {
  return (node) => {
    b.current = node;
    if (typeof a === "function") a(node);
    else if (a && typeof a === "object") (a as React.MutableRefObject<T | null>).current = node;
  };
}

function TooltipTrigger({
  asChild = false,
  children,
  ...props
}: React.ComponentProps<"button"> & { asChild?: boolean }) {
  const ctx = React.useContext(TooltipContext);
  if (!ctx) return <>{children}</>;

  const handlers = {
    onMouseEnter: (e: React.MouseEvent<HTMLElement>) => {
      props.onMouseEnter?.(e as React.MouseEvent<HTMLButtonElement>);
      ctx.scheduleOpen();
    },
    onMouseLeave: (e: React.MouseEvent<HTMLElement>) => {
      props.onMouseLeave?.(e as React.MouseEvent<HTMLButtonElement>);
      ctx.cancelOpen();
      ctx.setOpen(false);
    },
    onFocus: (e: React.FocusEvent<HTMLElement>) => {
      props.onFocus?.(e as React.FocusEvent<HTMLButtonElement>);
      ctx.setOpen(true);
    },
    onBlur: (e: React.FocusEvent<HTMLElement>) => {
      props.onBlur?.(e as React.FocusEvent<HTMLButtonElement>);
      ctx.cancelOpen();
      ctx.setOpen(false);
    },
  };

  if (asChild && React.isValidElement<Record<string, unknown>>(children)) {
    const childProps = children.props;
    const childRef = (children as unknown as { ref?: React.Ref<HTMLElement> }).ref;
    return React.cloneElement(children, {
      ...props,
      "data-slot": "tooltip-trigger",
      "data-state": ctx.open ? "open" : "closed",
      "aria-describedby": ctx.open ? ctx.contentId : childProps["aria-describedby"],
      ref: mergeRefs(childRef, ctx.triggerRef),
      onMouseEnter: (e: React.MouseEvent<HTMLElement>) => {
        (childProps.onMouseEnter as ((ev: React.MouseEvent<HTMLElement>) => void) | undefined)?.(e);
        handlers.onMouseEnter(e);
      },
      onMouseLeave: (e: React.MouseEvent<HTMLElement>) => {
        (childProps.onMouseLeave as ((ev: React.MouseEvent<HTMLElement>) => void) | undefined)?.(e);
        handlers.onMouseLeave(e);
      },
      onFocus: (e: React.FocusEvent<HTMLElement>) => {
        (childProps.onFocus as ((ev: React.FocusEvent<HTMLElement>) => void) | undefined)?.(e);
        handlers.onFocus(e);
      },
      onBlur: (e: React.FocusEvent<HTMLElement>) => {
        (childProps.onBlur as ((ev: React.FocusEvent<HTMLElement>) => void) | undefined)?.(e);
        handlers.onBlur(e);
      },
    });
  }

  return (
    <button
      type="button"
      data-slot="tooltip-trigger"
      data-state={ctx.open ? "open" : "closed"}
      aria-describedby={ctx.open ? ctx.contentId : undefined}
      ref={(node) => {
        ctx.triggerRef.current = node;
      }}
      {...props}
      {...handlers}
    >
      {children}
    </button>
  );
}

function TooltipContent({
  className,
  side = "top",
  sideOffset = 6,
  children,
  ...props
}: React.ComponentProps<"div"> & {
  side?: "top" | "bottom";
  sideOffset?: number;
}) {
  const ctx = React.useContext(TooltipContext);
  const contentRef = React.useRef<HTMLDivElement>(null);
  const [pos, setPos] = React.useState<{ top: number; left: number; placed: "top" | "bottom" } | null>(null);

  React.useLayoutEffect(() => {
    if (!ctx?.open) {
      setPos(null);
      return;
    }
    const update = () => {
      const trigger = ctx.triggerRef.current;
      const tip = contentRef.current;
      if (!trigger || !tip) return;
      const tr = trigger.getBoundingClientRect();
      const tb = tip.getBoundingClientRect();
      const pad = 8;
      let placed: "top" | "bottom" = side;
      let top =
        side === "top" ? tr.top - tb.height - sideOffset : tr.bottom + sideOffset;
      if (placed === "top" && top < pad) {
        placed = "bottom";
        top = tr.bottom + sideOffset;
      } else if (placed === "bottom" && top + tb.height > window.innerHeight - pad) {
        placed = "top";
        top = Math.max(pad, tr.top - tb.height - sideOffset);
      }
      const rawLeft = tr.left + tr.width / 2 - tb.width / 2;
      const left = Math.max(pad, Math.min(rawLeft, window.innerWidth - tb.width - pad));
      setPos({ top, left, placed });
    };
    update();
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") ctx.setOpen(false);
    };
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (
        target &&
        !ctx.triggerRef.current?.contains(target) &&
        !contentRef.current?.contains(target)
      ) {
        ctx.setOpen(false);
      }
    };
    window.addEventListener("scroll", update, true);
    window.addEventListener("resize", update);
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("pointerdown", onPointerDown);
    return () => {
      window.removeEventListener("scroll", update, true);
      window.removeEventListener("resize", update);
      document.removeEventListener("keydown", onKeyDown);
      document.removeEventListener("pointerdown", onPointerDown);
    };
  }, [ctx, side, sideOffset]);

  if (!ctx?.open || typeof document === "undefined") return null;

  return createPortal(
    <div
      ref={contentRef}
      id={ctx.contentId}
      role="tooltip"
      data-slot="tooltip-content"
      data-state="open"
      data-side={pos?.placed ?? side}
      style={{
        position: "fixed",
        top: pos ? pos.top : -9999,
        left: pos ? pos.left : -9999,
        visibility: pos ? "visible" : "hidden",
      }}
      className={cn(
        "smooth-shadow-ring-sm pointer-events-none z-50 w-fit rounded-md bg-foreground px-3 py-1.5 text-[0.8125rem] text-balance text-background animate-in fade-in-0 zoom-in-95",
        className,
      )}
      {...props}
    >
      {children}
    </div>,
    document.body,
  );
}

export { Tooltip, TooltipTrigger, TooltipContent, TooltipProvider };
