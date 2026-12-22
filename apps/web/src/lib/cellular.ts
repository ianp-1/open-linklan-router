import type { CellLockRat, CellLockRequest, PlmnNetwork } from "@/api/types";

const GSM7_BASIC = new Set(
  Array.from(
    "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà",
  ),
);

const GSM7_EXTENDED = new Set(["\f", "^", "{", "}", "\\", "[", "~", "]", "|", "€"]);

export const APN_AUTH_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 0, label: "None" },
  { value: 1, label: "PAP" },
  { value: 2, label: "CHAP" },
  { value: 3, label: "PAP + CHAP" },
];

export function formatApnAuthLabel(authType: number | null | undefined): string {
  return APN_AUTH_OPTIONS.find((opt) => opt.value === authType)?.label ?? "None";
}

export function formatPlmnRatLabel(rat: PlmnNetwork["rat"] | string | null | undefined): string {
  switch (rat) {
    case "5G_NR":
      return "5G NR";
    case "5G_NSA":
      return "5G NSA";
    case "LTE":
      return "4G LTE";
    case "UMTS":
      return "3G UMTS";
    case "GSM":
      return "2G GSM";
    case "UNKNOWN":
      return "Unknown";
    default:
      return "Unknown";
  }
}

export function formatServingRatLabel(rat: number | null | undefined): string | null {
  if (rat === null || rat === undefined) return null;
  switch (rat) {
    case 0:
    case 1:
    case 3:
      return "GSM";
    case 2:
    case 4:
    case 5:
    case 6:
      return "UMTS";
    case 7:
      return "LTE";
    case 10:
    case 11:
    case 12:
    case 13:
      return "5G NR";
    default:
      return `RAT ${rat}`;
  }
}

export function formatCellLockModeLabel(mode: 0 | 3): string {
  return mode === 0 ? "0 · Frequency (ARFCN)" : "3 · Cell (ARFCN + PCI)";
}

function parseStrictNonNegativeInt(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const parsed = Number.parseInt(trimmed, 10);
  return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : null;
}

export type CellLockValidationResult = { ok: true; value: CellLockRequest } | { ok: false; error: string };

export function validateCellLockInput(input: {
  rat: CellLockRat;
  lockMode: 0 | 3;
  arfcnRaw: string;
  pciRaw: string;
  gsm1900?: boolean;
}): CellLockValidationResult {
  const arfcn = parseStrictNonNegativeInt(input.arfcnRaw);
  if (arfcn === null) {
    return { ok: false, error: "Enter a valid ARFCN (0 or higher)." };
  }

  const trimmedPci = input.pciRaw.trim();
  let pci: number | null = null;
  if (input.lockMode === 3) {
    if (!trimmedPci) {
      return { ok: false, error: "PCI (0 to 1007) is required for cell lock mode 3." };
    }
    const parsedPci = parseStrictNonNegativeInt(trimmedPci);
    if (parsedPci === null || parsedPci > 1007) {
      return { ok: false, error: "Enter a valid PCI between 0 and 1007." };
    }
    pci = parsedPci;
  } else if (trimmedPci.length > 0) {
    const parsedPci = parseStrictNonNegativeInt(trimmedPci);
    if (parsedPci === null || parsedPci > 1007) {
      return {
        ok: false,
        error: "Enter a valid PCI between 0 and 1007, or leave it blank for frequency lock.",
      };
    }
    pci = parsedPci;
  }

  const value: CellLockRequest = {
    rat: input.rat,
    arfcn,
    pci,
    lock_mode: input.lockMode,
    ...(input.rat === "GSM" ? { gsm1900: Boolean(input.gsm1900) } : {}),
  };
  return { ok: true, value };
}

export interface SmsSegmentInfo {
  encoding: "gsm7" | "ucs2";
  chars: number;
  units: number;
  singleLimit: number;
  multiLimit: number;
  segments: number;
}

export function calculateSmsSegments(body: string): SmsSegmentInfo {
  let gsm7Units = 0;
  let isGsm7 = true;
  let chars = 0;

  for (const ch of body) {
    chars += 1;
    if (GSM7_BASIC.has(ch)) {
      gsm7Units += 1;
    } else if (GSM7_EXTENDED.has(ch)) {
      gsm7Units += 2;
    } else {
      isGsm7 = false;
    }
  }

  if (isGsm7) {
    const singleLimit = 160;
    const multiLimit = 153;
    const segments = gsm7Units === 0 ? 0 : gsm7Units <= singleLimit ? 1 : Math.ceil(gsm7Units / multiLimit);
    return { encoding: "gsm7", chars, units: gsm7Units, singleLimit, multiLimit, segments };
  }

  const ucs2Units = body.length;
  const singleLimit = 70;
  const multiLimit = 67;
  const segments = ucs2Units === 0 ? 0 : ucs2Units <= singleLimit ? 1 : Math.ceil(ucs2Units / multiLimit);
  return { encoding: "ucs2", chars, units: ucs2Units, singleLimit, multiLimit, segments };
}
