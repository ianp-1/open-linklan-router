// HTTP + OpenAPI validation helpers for the Tailscale HIL suite (safe: every request passes the ban list).
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { assertNotBannedHttp } from "./hil-adb.mjs";

export const DEFAULT_HIL_URL = process.env.HIL_URL || process.env.LINKLAN_URL || "http://192.168.42.1:9090";

export function makeClient({ url = DEFAULT_HIL_URL, token = null, hostHeader = null } = {}) {
  const u = new URL(url);
  async function request(method, p, { body, auth = "default", host, headers = {}, timeoutMs = 15000, raw = false } = {}) {
    assertNotBannedHttp(method, p, body);
    const payload = body === undefined ? null : JSON.stringify(body);
    const h = { Host: host ?? hostHeader ?? `${u.hostname}:${u.port || 80}`, Accept: "application/json", ...headers };
    if (auth === "default" && token) h.Authorization = `Bearer ${token}`;
    else if (auth && auth !== "default" && auth !== "none") h.Authorization = `Bearer ${auth}`;
    if (payload !== null) { h["Content-Type"] = "application/json"; h["Content-Length"] = Buffer.byteLength(payload); }
    const t0 = Date.now();
    return new Promise((resolve, reject) => {
      const req = http.request({ host: u.hostname, port: u.port || 80, method, path: p, headers: h, timeout: timeoutMs }, (res) => {
        const chunks = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => {
          const text = Buffer.concat(chunks).toString("utf8");
          let json = null;
          if (!raw) { try { json = JSON.parse(text); } catch { /* non-JSON body */ } }
          resolve({ status: res.statusCode, headers: res.headers, text, json, ms: Date.now() - t0 });
        });
      });
      req.on("timeout", () => req.destroy(new Error(`HTTP timeout ${method} ${p.split("?")[0]}`)));
      req.on("error", reject);
      if (payload !== null) req.write(payload);
      req.end();
    });
  }
  /** Stream /api/events for `ms`, returning frames with arrival offsets (ms since connect). */
  function sse(ms = 6000, { host } = {}) {
    return new Promise((resolve, reject) => {
      const t0 = Date.now();
      const frames = [];
      let buf = "", status = 0;
      const req = http.request({ host: u.hostname, port: u.port || 80, method: "GET", path: "/api/events",
        headers: { Host: host ?? hostHeader ?? `${u.hostname}:${u.port || 80}`, Accept: "text/event-stream", Authorization: `Bearer ${token}` } }, (res) => {
        status = res.statusCode;
        res.setEncoding("utf8");
        res.on("data", (d) => {
          buf += d;
          let i;
          while ((i = buf.indexOf("\n\n")) >= 0) {
            const raw = buf.slice(0, i); buf = buf.slice(i + 2);
            const f = { at: Date.now() - t0, comment: raw.startsWith(":") ? raw : null, event: null, id: null, data: null };
            for (const line of raw.split("\n")) {
              if (line.startsWith("event: ")) f.event = line.slice(7);
              else if (line.startsWith("id: ")) f.id = line.slice(4);
              else if (line.startsWith("data: ")) { try { f.data = JSON.parse(line.slice(6)); } catch { f.data = "<invalid-json>"; } }
            }
            frames.push(f);
          }
        });
        res.on("error", () => {});
      });
      req.on("error", (e) => { if (!frames.length && !status) reject(e); });
      req.end();
      setTimeout(() => { req.destroy(); resolve({ status, frames }); }, ms);
    });
  }
  return { request, sse, get: (p, o) => request("GET", p, o), put: (p, body, o) => request("PUT", p, { body, ...o }), post: (p, body, o) => request("POST", p, { body, ...o }) };
}

const specCache = {};
export function loadSpec(repoRoot) {
  const f = path.join(repoRoot, "contracts/openapi.json");
  return (specCache[f] ??= JSON.parse(fs.readFileSync(f, "utf8")));
}

/** Minimal OpenAPI 3.x validator: $ref, required, type (incl. nullable/anyOf), enum, items. Returns error strings. */
export function validateSchema(spec, schema, value, at = "$", errs = []) {
  if (!schema) return errs;
  if (schema.$ref) return validateSchema(spec, spec.components.schemas[schema.$ref.split("/").pop()], value, at, errs);
  for (const key of ["anyOf", "oneOf"]) {
    if (schema[key]) {
      const ok = schema[key].some((s) => validateSchema(spec, s, value, at, []).length === 0);
      if (!ok) errs.push(`${at}: matches none of ${key}`);
      return errs;
    }
  }
  if (schema.allOf) { for (const s of schema.allOf) validateSchema(spec, s, value, at, errs); return errs; }
  const types = [].concat(schema.type ?? []);
  if (value === null) { if (types.length && !types.includes("null") && !schema.nullable) errs.push(`${at}: null not allowed`); return errs; }
  if (types.length) {
    const t = Array.isArray(value) ? "array" : typeof value === "number" ? (Number.isInteger(value) ? "integer" : "number") : typeof value;
    const okT = types.some((x) => x === t || (x === "number" && t === "integer"));
    if (!okT) { errs.push(`${at}: expected ${types.join("|")} got ${t}`); return errs; }
  }
  if (typeof value === "number" && !Number.isFinite(value)) errs.push(`${at}: non-finite number`);
  if (schema.enum && !schema.enum.includes(value)) errs.push(`${at}: value not in enum`);
  if (typeof value === "number" && schema.minimum !== undefined && value < schema.minimum) errs.push(`${at}: ${value} < minimum ${schema.minimum}`);
  if (Array.isArray(value) && schema.items) value.slice(0, 50).forEach((v, i) => validateSchema(spec, schema.items, v, `${at}[${i}]`, errs));
  if (value && typeof value === "object" && !Array.isArray(value)) {
    for (const r of schema.required ?? []) if (!(r in value)) errs.push(`${at}.${r}: missing required`);
    for (const [k, s] of Object.entries(schema.properties ?? {})) if (k in value) validateSchema(spec, s, value[k], `${at}.${k}`, errs);
  }
  return errs;
}

export function responseSchema(spec, method, p, status = "200") {
  const op = spec.paths[p]?.[method.toLowerCase()];
  return op?.responses?.[status]?.content?.["application/json"]?.schema ?? null;
}

export function allNumbersFinite(v, at = "$", bad = []) {
  if (typeof v === "number" && !Number.isFinite(v)) bad.push(at);
  else if (Array.isArray(v)) v.forEach((x, i) => allNumbersFinite(x, `${at}[${i}]`, bad));
  else if (v && typeof v === "object") for (const [k, x] of Object.entries(v)) allNumbersFinite(x, `${at}.${k}`, bad);
  return bad;
}
