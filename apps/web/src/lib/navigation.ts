export type SectionId = "dashboard" | "internet" | "network" | "services" | "settings";

export interface NavSectionDef {
  readonly id: SectionId;
  readonly label: string;
  readonly headerTitle: string;
  readonly compactTitle?: string;
  readonly defaultPath: string;
}

export const NAV_SECTIONS: readonly [
  NavSectionDef & { readonly id: "dashboard" },
  NavSectionDef & { readonly id: "internet" },
  NavSectionDef & { readonly id: "network" },
  NavSectionDef & { readonly id: "services" },
  NavSectionDef & { readonly id: "settings" },
] = [
  {
    id: "dashboard",
    label: "Dashboard",
    headerTitle: "Dashboard",
    defaultPath: "/",
  },
  {
    id: "internet",
    label: "Internet",
    headerTitle: "Internet",
    defaultPath: "/internet/esim",
  },
  {
    id: "network",
    label: "Network",
    headerTitle: "Network",
    defaultPath: "/network/clients",
  },
  {
    id: "services",
    label: "Services",
    headerTitle: "Services",
    defaultPath: "/services/vpn",
  },
  {
    id: "settings",
    label: "Settings",
    headerTitle: "Settings",
    defaultPath: "/settings/general",
  },
];

export const NAV_SECTION_BY_ID: Readonly<Record<SectionId, NavSectionDef>> = {
  dashboard: NAV_SECTIONS[0],
  internet: NAV_SECTIONS[1],
  network: NAV_SECTIONS[2],
  services: NAV_SECTIONS[3],
  settings: NAV_SECTIONS[4],
};

export type SettingsSub =
  "general" | "battery" | "hardware" | "security" | "updates" | "cleanup" | "tools" | "logs";

export type SettingsGroupId = "device" | "access" | "system";

export interface SettingsItemDef {
  readonly id: SettingsSub;
  readonly label: string;
  readonly defaultMeta: string;
}

export interface SettingsGroupDef {
  readonly id: SettingsGroupId;
  readonly label: string;
  readonly items: readonly SettingsItemDef[];
}

export const SETTINGS_GROUPS: readonly SettingsGroupDef[] = [
  {
    id: "device",
    label: "Device",
    items: [
      { id: "general", label: "General & Power", defaultMeta: "Identity & Health" },
      { id: "battery", label: "Battery & Thermals", defaultMeta: "Smart Cap" },
      { id: "hardware", label: "Display & Buttons", defaultMeta: "LCD & Keys" },
    ],
  },
  {
    id: "access",
    label: "Access",
    items: [{ id: "security", label: "Security & Pairing", defaultMeta: "Password & QR" }],
  },
  {
    id: "system",
    label: "System",
    items: [
      { id: "updates", label: "Software Update", defaultMeta: "Up to date" },
      { id: "cleanup", label: "System Cleanup", defaultMeta: "Stock Debloat" },
      { id: "tools", label: "Network Tools", defaultMeta: "Speedtest & Net" },
      { id: "logs", label: "Logs & Telemetry", defaultMeta: "Bundle & OTLP" },
    ],
  },
];

export const SETTINGS_ITEMS: readonly SettingsItemDef[] = SETTINGS_GROUPS.flatMap((group) => group.items);

const SECTION_ID_SET: ReadonlySet<string> = new Set(NAV_SECTIONS.map((s) => s.id));
const SETTINGS_SUB_SET: ReadonlySet<string> = new Set(SETTINGS_ITEMS.map((i) => i.id));

export function isSectionId(value: string | undefined): value is SectionId {
  return value !== undefined && SECTION_ID_SET.has(value);
}

export function isSettingsSub(value: string | undefined): value is SettingsSub {
  return value !== undefined && SETTINGS_SUB_SET.has(value);
}

const LEGACY_EXACT_REDIRECTS: Readonly<Record<string, string>> = {
  "/cellular": "/internet/esim",
  "/cellular/esim": "/internet/esim",
  "/cellular/radio": "/internet/radio",
  "/cellular/sms": "/internet/sms",
  "/cellular/at": "/internet/at",
  "/clients": "/network/clients",
  "/clients/connected": "/network/clients",
  "/clients/wifi": "/network/wifi",
  "/clients/topology": "/network/topology",
  "/services/wan": "/internet/wan",
  "/services/tailscale": "/services/vpn",
  "/services/alerts": "/services/automation",
  "/services/scenes": "/settings/general",
  "/services/traffic": "/network/traffic",
  "/settings/debloat": "/settings/cleanup",
  "/settings/controls": "/settings/hardware",
  "/settings/scheduler": "/services/automation",
  "/settings/diagnostics": "/settings/logs",
};

const LEGACY_PREFIX_FALLBACKS: readonly { readonly prefix: string; readonly target: string }[] = [
  { prefix: "/cellular/", target: "/internet/esim" },
  { prefix: "/clients/", target: "/network/clients" },
];

function splitPathAndQuery(input: string, explicitSearch?: string): { path: string; query: string } {
  const qIndex = input.indexOf("?");
  const rawPath = qIndex >= 0 ? input.slice(0, qIndex) : input;
  const embeddedSearch = qIndex >= 0 ? input.slice(qIndex) : "";
  const normalizedPath = rawPath.length > 1 ? rawPath.replace(/\/+$/, "") : rawPath;
  const rawQuery = embeddedSearch || explicitSearch || "";
  const query = rawQuery ? (rawQuery.startsWith("?") ? rawQuery : `?${rawQuery}`) : "";
  return { path: normalizedPath, query };
}

export function resolveLegacyPath(pathname: string, search?: string): string | null {
  const { path, query } = splitPathAndQuery(pathname, search);
  const exact = LEGACY_EXACT_REDIRECTS[path];
  if (exact) {
    return `${exact}${query}`;
  }
  const fallback = LEGACY_PREFIX_FALLBACKS.find((rule) => path.startsWith(rule.prefix));
  return fallback ? `${fallback.target}${query}` : null;
}

export function resolveSection(pathname: string): SectionId {
  const redirected = resolveLegacyPath(pathname);
  const { path } = splitPathAndQuery(redirected ?? pathname);
  const seg = path.split("/")[1];
  return isSectionId(seg) ? seg : "dashboard";
}
