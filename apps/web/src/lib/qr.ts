import { encode } from "uqr";

export interface QrMatrix {
  size: number;
  data: boolean[][];
}

export function encodeQrMatrix(value: string): QrMatrix {
  const result = encode(value, { ecc: "M", border: 2 });
  return { size: result.size, data: result.data };
}

export function buildQrSvgPath(matrix: QrMatrix): string {
  const parts: string[] = [];
  for (let y = 0; y < matrix.size; y++) {
    const row = matrix.data[y];
    if (!row) continue;
    for (let x = 0; x < matrix.size; x++) {
      if (row[x]) parts.push(`M${x},${y}h1v1h-1z`);
    }
  }
  return parts.join("");
}

function escapeWifiQrField(value: string): string {
  return value.replace(/([\\;,:"])/g, "\\$1");
}

export function buildWifiQrPayload(params: {
  ssid: string;
  passphrase: string;
  hidden: boolean;
  securityType: string;
}): string {
  const ssid = escapeWifiQrField(params.ssid);
  const hidden = params.hidden ? "true" : "false";
  const sec = params.securityType.toLowerCase();
  if (sec === "open" || sec === "nopass") {
    return `WIFI:T:nopass;S:${ssid};H:${hidden};;`;
  }
  const auth = sec === "wpa3" ? "SAE" : "WPA";
  return `WIFI:T:${auth};S:${ssid};P:${escapeWifiQrField(params.passphrase)};H:${hidden};;`;
}

export interface ParsedLpaCode {
  valid: boolean;
  smdp: string;
  matchingId: string;
  oid: string | null;
  ccRequired: boolean;
}

export function parseLpaActivationCode(raw: string): ParsedLpaCode {
  const trimmed = raw.trim();
  const body = trimmed.toUpperCase().startsWith("LPA:1$")
    ? trimmed.slice(6)
    : trimmed.startsWith("1$")
      ? trimmed.slice(2)
      : null;
  if (body === null) {
    return { valid: false, smdp: "", matchingId: "", oid: null, ccRequired: false };
  }
  const parts = body.split("$");
  const smdp = (parts[0] ?? "").trim();
  const matchingId = (parts[1] ?? "").trim();
  return {
    valid: Boolean(smdp),
    smdp,
    matchingId,
    oid: parts[2]?.trim() || null,
    ccRequired: parts[3]?.trim() === "1",
  };
}

// Mirrors tools/sim-la7/src/rild.rs denylist so dangerous NVRAM/IMEI/host-mode commands warn before dispatch.
const AT_DENYLIST_PREFIXES = ["AT+EGMR=1", "AT+EMACW", "AT+EIMEI", "AT+EUSBMODE=1"];

export function isAtCommandDenylisted(command: string): boolean {
  const upper = command.trim().toUpperCase();
  return AT_DENYLIST_PREFIXES.some((prefix) => upper.startsWith(prefix)) || upper.includes("WIFIPA=");
}
