import { cn } from "@/lib/utils";

function Slider({
  id,
  className,
  min = 0,
  max = 100,
  step = 1,
  value,
  onValueChange,
  "aria-label": ariaLabel,
}: {
  id?: string;
  className?: string;
  min?: number;
  max?: number;
  step?: number;
  value: number;
  onValueChange: (value: number) => void;
  "aria-label"?: string;
}) {
  return (
    <div id={id} data-slot="slider" className={cn("relative flex min-h-11 w-full items-center sm:min-h-6", className)}>
      <input
        type="range"
        role="slider"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-label={ariaLabel}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        onChange={(e) => onValueChange(Number(e.target.value))}
        className="min-h-11 w-full cursor-pointer rounded-full accent-primary outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50 sm:min-h-6"
      />
    </div>
  );
}

export { Slider };
