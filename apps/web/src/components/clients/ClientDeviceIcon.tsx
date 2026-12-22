import {
  Cpu,
  Gamepad2,
  Laptop,
  Monitor,
  Printer,
  Router,
  Server,
  Smartphone,
  Speaker,
  Tablet,
  Tv,
  Usb,
  Watch,
  Wifi,
} from "lucide-react";
import type { ComponentType } from "react";
import type { ClientCategory, ConnectedClient } from "@/api/types";
import { cn } from "@/lib/utils";

export interface ClientIconOption {
  key: string;
  label: string;
  category: ClientCategory;
}

const RAW_ICON_OPTIONS = `
iphone\tiPhone\tphone
smartphone\tPhone\tphone
ipad\tiPad\ttablet
tablet\tTablet\ttablet
macbook\tMacBook\tlaptop
laptop\tLaptop\tlaptop
desktop\tDesktop\tlaptop
apple-watch\tApple Watch\tunknown
watch\tWatch\tunknown
apple-tv\tApple TV\tunknown
tv\tTV\tunknown
console\tConsole\tunknown
homepod\tHomePod\tunknown
speaker\tSpeaker\tunknown
iot\tSmart / IoT\tunknown
printer\tPrinter\tunknown
server\tServer / NAS\tlaptop
router\tNetwork\tunknown
usb\tUSB Host\tlaptop
device\tDevice\tunknown
`.trim();

export const CLIENT_ICON_OPTIONS: readonly ClientIconOption[] = RAW_ICON_OPTIONS.split("\n").map((line) => {
  const [key, label, category] = line.split("\t");
  return { key, label, category: category as ClientCategory };
});

const ICON_KEY_SET = new Set(CLIENT_ICON_OPTIONS.map((o) => o.key));
const CATEGORY_DEFAULT_ICON: Record<ClientCategory, string> = {
  phone: "smartphone",
  tablet: "tablet",
  laptop: "laptop",
  unknown: "device",
};

export function resolveClientIconKey(category: ClientCategory, icon?: string | null): string {
  return icon && ICON_KEY_SET.has(icon) ? icon : (CATEGORY_DEFAULT_ICON[category] ?? "device");
}

export function formatClientIdentitySubtitle(client: {
  name: string;
  vendor?: string | null;
  model?: string | null;
}): string | null {
  const vendor = client.vendor?.trim() || null;
  const model = client.model?.trim() || null;
  if (!vendor && !model) return null;
  const combined =
    vendor && model && !model.toLowerCase().includes(vendor.toLowerCase())
      ? `${vendor} · ${model}`
      : (model ?? vendor);
  if (!combined) return null;
  return combined.toLowerCase() === client.name.trim().toLowerCase() ? null : combined;
}

const LUCIDE_ICON_MAP: Record<
  string,
  ComponentType<{ className?: string; strokeWidth?: number; "aria-hidden"?: boolean | "true" }>
> = {
  smartphone: Smartphone,
  tablet: Tablet,
  laptop: Laptop,
  desktop: Monitor,
  watch: Watch,
  tv: Tv,
  console: Gamepad2,
  speaker: Speaker,
  iot: Cpu,
  printer: Printer,
  server: Server,
  router: Router,
  usb: Usb,
};

function AppleGlyph({ iconKey, className }: { iconKey: string; className: string }) {
  const props = {
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.65,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    className,
    "aria-hidden": true as const,
  };
  switch (iconKey) {
    case "iphone":
      return (
        <svg {...props}>
          <rect x="6.5" y="2.5" width="11" height="19" rx="2.5" />
          <line x1="10" y1="5" x2="14" y2="5" />
          <line x1="10.5" y1="18.7" x2="13.5" y2="18.7" />
        </svg>
      );
    case "ipad":
      return (
        <svg {...props}>
          <rect x="4" y="2.8" width="16" height="18.4" rx="2" />
          <circle cx="12" cy="5.2" r="0.6" fill="currentColor" stroke="none" />
        </svg>
      );
    case "macbook":
      return (
        <svg {...props}>
          <rect x="4" y="5" width="16" height="11" rx="1.6" />
          <path d="M2.2 18.2h19.6" />
          <path d="M10.2 16h3.6" />
        </svg>
      );
    case "apple-watch":
      return (
        <svg {...props}>
          <path d="M9.2 6.2V3.8a1 1 0 0 1 1-1h3.6a1 1 0 0 1 1 1v2.4" />
          <path d="M9.2 17.8v2.4a1 1 0 0 0 1 1h3.6a1 1 0 0 0 1-1v-2.4" />
          <rect x="7" y="6.2" width="10" height="11.6" rx="2.8" />
          <path d="M17.2 9.4h0.8v2.4h-0.8" />
        </svg>
      );
    case "apple-tv":
      return (
        <svg {...props}>
          <rect x="4.5" y="6.5" width="15" height="11" rx="3" />
          <path d="M9.5 12h5" />
          <circle cx="12" cy="12" r="0.7" fill="currentColor" stroke="none" />
        </svg>
      );
    case "homepod":
      return (
        <svg {...props}>
          <rect x="6.2" y="4.5" width="11.6" height="15" rx="5" />
          <ellipse cx="12" cy="6.8" rx="3.4" ry="1.1" />
          <line x1="9" y1="11.2" x2="15" y2="11.2" />
          <line x1="9" y1="14.2" x2="15" y2="14.2" />
        </svg>
      );
    default:
      return null;
  }
}

const APPLE_KEYS = new Set(["iphone", "ipad", "macbook", "apple-watch", "apple-tv", "homepod"]);

export function ClientDeviceGlyph({
  category,
  icon,
  className = "size-4",
}: {
  category: ClientCategory;
  icon?: string | null;
  className?: string;
}) {
  const key = resolveClientIconKey(category, icon);
  if (APPLE_KEYS.has(key)) return <AppleGlyph iconKey={key} className={className} />;
  const Icon = LUCIDE_ICON_MAP[key] ?? Wifi;
  return <Icon className={className} strokeWidth={1.75} aria-hidden="true" />;
}

export function ClientDeviceIcon({
  category,
  icon,
  blocked = false,
  size = "md",
}: {
  category: ConnectedClient["category"];
  icon?: string | null;
  blocked?: boolean;
  size?: "sm" | "md" | "lg";
}) {
  const boxCls =
    size === "lg" ? "size-11 rounded-xl" : size === "sm" ? "size-8 rounded-lg" : "size-9 rounded-lg";
  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center justify-center",
        boxCls,
        blocked ? "bg-status-bad-soft text-status-bad" : "bg-secondary/80 text-foreground/85",
      )}
      aria-hidden="true"
    >
      <ClientDeviceGlyph category={category} icon={icon} className={size === "lg" ? "size-5" : "size-4"} />
    </span>
  );
}
