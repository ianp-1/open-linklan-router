import type * as React from "react";
import { cn } from "@/lib/utils";

type ButtonVariant = "default" | "outline" | "secondary" | "ghost" | "destructive";
type ButtonSize = "default" | "sm" | "icon";

const VARIANTS: Record<ButtonVariant, string> = {
  default: "bg-primary text-primary-foreground hover:bg-primary/90",
  outline:
    "border border-border bg-card text-foreground hover:bg-secondary dark:border-border dark:bg-secondary dark:hover:bg-secondary/80",
  secondary: "bg-secondary text-secondary-foreground hover:bg-secondary/80",
  ghost: "hover:bg-accent hover:text-accent-foreground dark:hover:bg-accent/50",
  destructive: "bg-destructive-fill text-white hover:bg-destructive-fill/90 focus-visible:ring-destructive/25",
};

const SIZES: Record<ButtonSize, string> = {
  default: "min-h-11 px-4 py-2 sm:min-h-9 sm:h-9 has-[>svg]:px-3",
  sm: "min-h-11 gap-1.5 px-3 sm:min-h-8 sm:h-8 has-[>svg]:px-2.5",
  icon: "min-h-11 min-w-11 sm:min-h-9 sm:min-w-9 sm:size-9",
};

function Button({
  className,
  variant = "default",
  size = "default",
  ...props
}: React.ComponentProps<"button"> & {
  variant?: ButtonVariant;
  size?: ButtonSize;
}) {
  return (
    <button
      data-slot="button"
      className={cn(
        "inline-flex shrink-0 items-center justify-center gap-2 rounded-lg text-[0.8125rem] font-medium whitespace-nowrap transition-[color,background-color,border-color,box-shadow,opacity,transform] duration-150 ease-out active:scale-[0.98] disabled:active:scale-100 outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
        VARIANTS[variant],
        SIZES[size],
        className,
      )}
      {...props}
    />
  );
}

export { Button };
