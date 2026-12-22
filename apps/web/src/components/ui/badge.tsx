import type * as React from "react";
import { cn } from "@/lib/utils";

function Badge({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="badge"
      className={cn(
        "inline-flex w-fit shrink-0 items-center justify-center gap-1.5 overflow-hidden rounded-full bg-secondary px-2.5 py-0.5 text-[0.8125rem] font-medium whitespace-nowrap text-secondary-foreground",
        className,
      )}
      {...props}
    />
  );
}

export { Badge };
