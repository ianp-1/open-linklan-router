export const RFC3339_FRAC_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3,}(?:Z|[+-]\d{2}:\d{2})$/;
export const RFC3339_ANY_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/;
export const HTTP_METHODS = ["get", "put", "post", "delete", "options", "head", "patch", "trace"];

const DEAD_KEYS = new Set([
  "latencyMs", "latency_ms", "signalScore", "signal_score",
  "dataUsedGb", "dataCapGb", "data_used_gb", "data_cap_gb", "trafficProtocols",
]);

export function resolveRef(root, ref) {
  if (!ref.startsWith("#/")) throw new Error(`Unsupported non-local $ref: ${ref}`);
  let cur = root;
  for (const part of ref.slice(2).split("/")) {
    const key = part.replace(/~1/g, "/").replace(/~0/g, "~");
    if (cur == null || !(key in cur)) throw new Error(`Unresolved $ref: ${ref}`);
    cur = cur[key];
  }
  return cur;
}

export function checkAllRefs(spec, node, fail, loc = "root") {
  if (Array.isArray(node)) return node.forEach((v, i) => checkAllRefs(spec, v, fail, `${loc}[${i}]`));
  if (!node || typeof node !== "object") return;
  if (typeof node.$ref === "string") {
    try { resolveRef(spec, node.$ref); } catch (err) { fail(`${loc}: ${err.message}`); }
  }
  for (const [k, v] of Object.entries(node)) checkAllRefs(spec, v, fail, `${loc}.${k}`);
}

export function collectReachableSchemas(spec) {
  const reachable = new Set();
  const schemas = spec.components?.schemas ?? {};
  const queue = [spec.paths, spec.components?.responses, spec.components?.parameters];
  const visited = new WeakSet();
  while (queue.length > 0) {
    const node = queue.pop();
    if (!node || typeof node !== "object" || visited.has(node)) continue;
    visited.add(node);
    if (Array.isArray(node)) { queue.push(...node); continue; }
    if (typeof node.$ref === "string" && node.$ref.startsWith("#/components/schemas/")) {
      const name = node.$ref.slice("#/components/schemas/".length).split("/")[0];
      if (!reachable.has(name)) {
        reachable.add(name);
        if (schemas[name]) queue.push(schemas[name]);
      }
    }
    for (const val of Object.values(node)) if (val && typeof val === "object") queue.push(val);
  }
  return reachable;
}

function matchesType(val, expected) {
  if (expected === "null") return val === null;
  if (expected === "array") return Array.isArray(val);
  if (expected === "object") return val !== null && typeof val === "object" && !Array.isArray(val);
  if (expected === "integer") return typeof val === "number" && Number.isInteger(val);
  if (expected === "number") return typeof val === "number" && Number.isFinite(val);
  return typeof val === expected;
}

export function createSchemaValidator(spec) {
  return function validateSchema(val, schema, path) {
    const s = schema.$ref ? resolveRef(spec, schema.$ref) : schema;
    const errs = [];
    if (s.oneOf) {
      const hits = s.oneOf.filter((sub) => validateSchema(val, sub, path).length === 0).length;
      if (hits !== 1) errs.push(`${path}: expected exactly 1 oneOf match, got ${hits}`);
      return errs;
    }
    if (s.anyOf) {
      if (!s.anyOf.some((sub) => validateSchema(val, sub, path).length === 0)) errs.push(`${path}: did not match anyOf schema`);
      return errs;
    }
    if (s.type !== undefined) {
      const types = Array.isArray(s.type) ? s.type : [s.type];
      if (!types.some((t) => matchesType(val, t))) {
        errs.push(`${path}: expected type ${types.join("|")}, got ${val === null ? "null" : typeof val}`);
        return errs;
      }
    }
    if (s.enum && !s.enum.includes(val)) errs.push(`${path}: value ${JSON.stringify(val)} not in enum [${s.enum.join(", ")}]`);
    if (val === null) return errs;

    if (typeof val === "number") {
      if (s.minimum !== undefined && val < s.minimum) errs.push(`${path}: ${val} < minimum ${s.minimum}`);
      if (s.maximum !== undefined && val > s.maximum) errs.push(`${path}: ${val} > maximum ${s.maximum}`);
      if (s.multipleOf !== undefined && Math.abs(val % s.multipleOf) > 1e-9) errs.push(`${path}: ${val} not multipleOf ${s.multipleOf}`);
    } else if (typeof val === "string") {
      if (s.minLength !== undefined && val.length < s.minLength) errs.push(`${path}: length < ${s.minLength}`);
      if (s.maxLength !== undefined && val.length > s.maxLength) errs.push(`${path}: length > ${s.maxLength}`);
      if (s.pattern && !new RegExp(s.pattern).test(val)) errs.push(`${path}: failed pattern ${s.pattern}`);
      if (s.format === "date-time" && !RFC3339_ANY_RE.test(val)) errs.push(`${path}: invalid RFC3339 '${val}'`);
    } else if (Array.isArray(val)) {
      if (s.minItems !== undefined && val.length < s.minItems) errs.push(`${path}: items ${val.length} < ${s.minItems}`);
      if (s.maxItems !== undefined && val.length > s.maxItems) errs.push(`${path}: items ${val.length} > ${s.maxItems}`);
      if (s.items) val.forEach((item, i) => errs.push(...validateSchema(item, s.items, `${path}[${i}]`)));
    } else if (typeof val === "object") {
      for (const req of s.required ?? []) if (!(req in val)) errs.push(`${path}: missing required key '${req}'`);
      const props = s.properties ?? {};
      for (const [k, v] of Object.entries(val)) {
        if (k in props) errs.push(...validateSchema(v, props[k], `${path}.${k}`));
        else if (s.additionalProperties === false) errs.push(`${path}: unexpected property '${k}'`);
        else if (s.additionalProperties && typeof s.additionalProperties === "object") {
          errs.push(...validateSchema(v, s.additionalProperties, `${path}.${k}`));
        }
      }
    }
    return errs;
  };
}

export function scanDisallowed(node, path, fail) {
  if (Array.isArray(node)) return node.forEach((v, i) => scanDisallowed(v, `${path}[${i}]`, fail));
  if (node && typeof node === "object") {
    for (const [k, v] of Object.entries(node)) {
      if (DEAD_KEYS.has(k)) fail(`${path}.${k}: forbidden dead field present`);
      scanDisallowed(v, `${path}.${k}`, fail);
    }
  } else if (typeof node === "string" && /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/.test(node)) {
    fail(`${path}: private key material found`);
  }
}

export const signalQualityFor = (rsrp) => (rsrp >= -85 ? "strong" : rsrp >= -95 ? "good" : rsrp >= -105 ? "fair" : "weak");
export const thermalSeverityFor = (t, th) => (t >= th.hot_c ? "hot" : t >= th.elevated_c ? "elevated" : "normal");

export function checkThermalConsistency(spec, label, zones, highestTempC, thresholdsObj, overallSeverity, fail) {
  const expected = spec.components?.schemas?.PowerThermalsStatus?.["x-thresholds"];
  if (typeof expected?.elevated_c !== "number" || typeof expected?.hot_c !== "number") {
    return fail(`${label}: missing PowerThermalsStatus.x-thresholds`);
  }
  if (thresholdsObj && (thresholdsObj.elevated_c !== expected.elevated_c || thresholdsObj.hot_c !== expected.hot_c)) {
    fail(`${label}: thresholds != x-thresholds`);
  }
  if (!Array.isArray(zones) || !zones.length) return fail(`${label}: missing thermal zones array`);
  const keys = new Set();
  for (const z of zones) {
    if (keys.has(z.key)) fail(`${label}: duplicate thermal zone key '${z.key}'`);
    keys.add(z.key);
    if (typeof z.temp_c !== "number" || !Number.isFinite(z.temp_c) || z.temp_c <= -100) {
      fail(`${label}: zone '${z.key}' invalid temp_c=${z.temp_c}`);
    }
    if (z.elevated_c !== expected.elevated_c || z.hot_c !== expected.hot_c) {
      fail(`${label}: zone '${z.key}' thresholds != x-thresholds`);
    }
    if (z.severity !== thermalSeverityFor(z.temp_c, expected)) {
      fail(`${label}: zone '${z.key}' severity '${z.severity}' mismatch for temp_c=${z.temp_c}`);
    }
  }
  if (keys.size !== 8) fail(`${label}: expected 8 unique thermal zone keys, got ${keys.size}`);
  const maxTemp = Math.max(...zones.map((z) => z.temp_c));
  if (typeof highestTempC !== "number" || !Number.isFinite(highestTempC) || Math.abs(highestTempC - maxTemp) > 1e-9) {
    fail(`${label}: highest_temp_c=${highestTempC} != max=${maxTemp}`);
  }
  if (overallSeverity !== undefined && overallSeverity !== thermalSeverityFor(highestTempC, expected)) {
    fail(`${label}: overall_severity '${overallSeverity}' mismatch`);
  }
}

export function checkExactKeys(obj, expectedKeys, label, fail) {
  if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
    fail(`${label}: expected JSON object`);
    return false;
  }
  const set = new Set(expectedKeys);
  let ok = true;
  for (const k of expectedKeys) if (!Object.hasOwn(obj, k)) { fail(`${label}: missing required key '${k}'`); ok = false; }
  for (const k of Object.keys(obj)) if (!set.has(k)) { fail(`${label}: unexpected property '${k}'`); ok = false; }
  return ok;
}
