import { ChevronDownIcon } from "lucide-react";
import type * as React from "react";
import { cn } from "@/lib/utils";

interface SelectProps extends React.ComponentProps<"select"> {
  wrapperClassName?: string;
}

function Select({ className, wrapperClassName, ...props }: SelectProps) {
  return (
    <div className={cn("relative flex w-full items-center", wrapperClassName)}>
      <select
        data-slot="select"
        className={cn(
          "flex min-h-11 w-full appearance-none items-center rounded-md border border-input bg-card px-3 py-1.5 pr-8 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 sm:min-h-9 md:text-sm dark:bg-input/30",
          className,
        )}
        {...props}
      />
      <ChevronDownIcon
        className="pointer-events-none absolute right-2.5 size-4 text-muted-foreground"
        aria-hidden="true"
      />
    </div>
  );
}

export { Select };
