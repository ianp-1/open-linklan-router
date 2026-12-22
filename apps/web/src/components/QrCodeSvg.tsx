import { useMemo } from "react";
import { buildQrSvgPath, encodeQrMatrix } from "@/lib/qr";
import { cn } from "@/lib/utils";

interface QrCodeSvgProps {
  value: string;
  label: string;
  sizePx?: number;
  className?: string;
}

export function QrCodeSvg({ value, label, sizePx = 176, className }: QrCodeSvgProps) {
  const { size, path } = useMemo(() => {
    const matrix = encodeQrMatrix(value);
    return { size: matrix.size, path: buildQrSvgPath(matrix) };
  }, [value]);

  return (
    <div className={cn("inline-flex items-center justify-center rounded-xl bg-white p-3", className)}>
      <svg
        width={sizePx}
        height={sizePx}
        viewBox={`0 0 ${size} ${size}`}
        shapeRendering="crispEdges"
        role="img"
        aria-label={label}
      >
        <rect width={size} height={size} fill="#ffffff" />
        <path d={path} fill="#0f172a" />
      </svg>
    </div>
  );
}
