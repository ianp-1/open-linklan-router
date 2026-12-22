export const nowIso = () => new Date().toISOString();

export const isPlainObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

export const str = (v, fallback = "") => String(v ?? fallback).trim();

export function clamp(val, min, max, fallback) {
  const n = Number(val);
  return Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : fallback;
}

export const clampInt = (val, min, max, fallback) => Math.round(clamp(val, min, max, fallback));

export function cleanStrings(arr, lower = false) {
  if (!Array.isArray(arr)) return null;
  const items = arr.map((s) => (lower ? String(s).trim().toLowerCase() : String(s).trim())).filter(Boolean);
  return lower ? [...new Set(items)] : items;
}

export function slugify(raw, fallback) {
  return (
    String(raw ?? "")
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 32) || fallback
  );
}

export function sendOk(sendJson, res, payload, status = 200) {
  sendJson(res, status, payload);
  return true;
}

export function sendErr(sendJson, res, status, code, message) {
  sendJson(res, status, { code, message, retryable: false });
  return true;
}

export const badReq = (sendJson, res, message) => sendErr(sendJson, res, 400, "bad_request", message);
export const notFound = (sendJson, res, message) => sendErr(sendJson, res, 404, "not_found", message);
export const conflict = (sendJson, res, message) => sendErr(sendJson, res, 409, "conflict", message);

export function dispatch(routes, method, urlPath, ctx) {
  const handler = routes[`${method} ${urlPath}`];
  if (!handler) return false;
  const out = handler(ctx);
  if (out !== undefined) ctx.ok(out);
  return true;
}
