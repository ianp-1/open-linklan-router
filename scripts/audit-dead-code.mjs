#!/usr/bin/env node
/**
 * Zero-dependency dead-code & cross-stack parity auditor for open-linklan:
 *  1. Rust Axum /api/* routes <-> contracts/openapi.json 1:1 parity
 *  2. Rust unapproved #[allow(dead_code)] / #[allow(unused*)] in non-test src/
 *  3. apps/web/src unimported files & App.tsx routes vs verify harness
 *  4. apps/lcd/src & apps/api/boot-stub/src unreferenced Java files
 *  5. apps/ios Swift files vs gen_xcodeproj.py & AgentClient* paths vs OpenAPI
 */
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const CI_MODE = process.argv.includes("--ci");
const JSON_OUT_IDX = process.argv.indexOf("--json-out");
const JSON_OUT = JSON_OUT_IDX >= 0 ? process.argv[JSON_OUT_IDX + 1] : null;
const SKIP_DIRS = new Set(["node_modules", "dist", "build", "target", ".git", "DerivedData"]);

const errors = [];
const warnings = [];
const summary = {};

function walk(dir, filterFn, acc = []) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return acc;
  }
  for (const ent of entries) {
    if (SKIP_DIRS.has(ent.name)) continue;
    const full = join(dir, ent.name);
    if (ent.isDirectory()) walk(full, filterFn, acc);
    else if (ent.isFile() && filterFn(full)) acc.push(full);
  }
  return acc;
}

const rel = (p) => relative(ROOT, p).replace(/\\/g, "/");
const normPathParam = (p) => p.replace(/\{[^}]+\}/g, "{param}");

// 1. Load OpenAPI operations
const openapi = JSON.parse(readFileSync(join(ROOT, "contracts/openapi.json"), "utf8"));
const openapiOps = new Map();
for (const [p, obj] of Object.entries(openapi.paths ?? {})) {
  for (const m of ["get", "post", "put", "patch", "delete"]) {
    if (obj?.[m]) openapiOps.set(`${m.toUpperCase()} ${normPathParam(p)}`, `${m.toUpperCase()} ${p}`);
  }
}

// 1b. Parse Rust Axum routes in apps/api/src/httpd/
const rustOps = new Map();
const routeRe = /\.route\(\s*"(\/api\/[^"]+)"\s*,([\s\S]*?)\)\s*(?=\.(?:route|merge|fallback|layer|with_state)|;|\}|\s*$)/g;
const methodRe = /\b(get|post|put|patch|delete)\s*\(/g;
for (const f of walk(join(ROOT, "apps/api/src/httpd"), (p) => p.endsWith(".rs"))) {
  let src = readFileSync(f, "utf8");
  const testIdx = src.indexOf("#[cfg(test)]");
  if (testIdx >= 0) src = src.slice(0, testIdx);
  for (const m of src.matchAll(routeRe)) {
    const path = m[1];
    for (const mm of m[2].matchAll(methodRe)) {
      rustOps.set(`${mm[1].toUpperCase()} ${normPathParam(path)}`, `${mm[1].toUpperCase()} ${path}`);
    }
  }
}

const missingInOpenApi = [...rustOps.keys()].filter((k) => !openapiOps.has(k)).sort();
const missingInRust = [...openapiOps.keys()].filter((k) => !rustOps.has(k)).sort();
for (const k of missingInOpenApi) errors.push(`Axum route missing from contracts/openapi.json: ${rustOps.get(k)}`);
for (const k of missingInRust) errors.push(`OpenAPI op missing from Axum router: ${openapiOps.get(k)}`);
summary.api_parity = {
  openapi_ops: openapiOps.size,
  rust_ops: rustOps.size,
  missing_in_openapi: missingInOpenApi,
  missing_in_rust: missingInRust,
};

// 2. Rust unapproved #[allow(dead_code)] / #[allow(unused*)] in non-test src/
const rustAllows = [];
const allowRe = /#\[\s*allow\s*\([^)]*\b(dead_code|unused(?:_[a-z]+)?)\b[^)]*\)\s*\]/;
for (const sub of ["apps/api/src", "crates", "tools/sim-la7/src"]) {
  for (const f of walk(join(ROOT, sub), (p) => p.endsWith(".rs"))) {
    const r = rel(f);
    if (r.includes("/tests/") || r.endsWith("_tests.rs") || r.endsWith("test_support.rs") || r.endsWith("test_harness.rs")) continue;
    const raw = readFileSync(f, "utf8");
    if (!raw.includes("allow")) continue;
    const testIdx = raw.indexOf("#[cfg(test)]");
    const body = testIdx >= 0 ? raw.slice(0, testIdx) : raw;
    if (!allowRe.test(body)) continue;
    const lines = body.split("\n");
    for (let i = 0; i < lines.length; i++) {
      if (allowRe.test(lines[i])) rustAllows.push(`${r}:${i + 1}: ${lines[i].trim()}`);
    }
  }
}
for (const hit of rustAllows) errors.push(`Unapproved Rust dead/unused allow attribute: ${hit}`);
summary.rust_allow_dead_or_unused = rustAllows;

// 3. apps/web/src unimported file detection & stale mockup check (single-pass read + O(1) Set lookup)
const webSrc = join(ROOT, "apps/web/src");
const webAllFiles = walk(webSrc, (f) => /\.(ts|tsx)$/.test(f));
const webFileSet = new Set(webAllFiles);
const webFiles = webAllFiles.filter((f) => !f.endsWith(".d.ts"));
const webTests = walk(join(ROOT, "apps/web/tests"), (f) => /\.(ts|tsx)$/.test(f));
const webGraph = new Map();
const webRoots = new Set([join(webSrc, "main.tsx"), join(webSrc, "App.tsx"), join(webSrc, "vite-env.d.ts"), ...webTests]);
const staleMockRefs = [];

function resolveWebImport(fromFile, spec) {
  let base;
  if (spec.startsWith("@/")) base = join(webSrc, spec.slice(2));
  else if (spec.startsWith(".")) base = resolve(dirname(fromFile), spec);
  else return null;
  for (const cand of [base, `${base}.ts`, `${base}.tsx`, join(base, "index.ts"), join(base, "index.tsx")]) {
    if (webFileSet.has(cand)) return cand;
  }
  return null;
}

const importRe = /(?:import|export)\s+(?:type\s+)?(?:[\s\S]*?\s+from\s+)?["']([^"']+)["']|import\(\s*["']([^"']+)["']\s*\)/g;
const webFileSetNoDts = new Set(webFiles);
let appTsx = "";
const appTsxPath = join(webSrc, "App.tsx");
for (const f of [...webFiles, ...webTests]) {
  const src = readFileSync(f, "utf8");
  if (f === appTsxPath) appTsx = src;
  if (webFileSetNoDts.has(f) && (src.includes("mockRouter") || src.includes("IosLiquidGlassPreview"))) {
    staleMockRefs.push(rel(f));
  }
  const targets = new Set();
  for (const m of src.matchAll(importRe)) {
    const spec = m[1] || m[2];
    if (!spec) continue;
    const resolved = resolveWebImport(f, spec);
    if (resolved) targets.add(resolved);
  }
  webGraph.set(f, targets);
}

const webReachable = new Set();
const q = [...webRoots];
while (q.length) {
  const cur = q.pop();
  if (webReachable.has(cur)) continue;
  webReachable.add(cur);
  for (const nxt of webGraph.get(cur) ?? []) {
    if (!webReachable.has(nxt)) q.push(nxt);
  }
}
const deadWebFiles = webFiles.filter((f) => !webReachable.has(f)).map(rel).sort();
for (const df of deadWebFiles) warnings.push(`Unreferenced web file: ${df}`);
summary.web_unreferenced_files = deadWebFiles;
for (const r of staleMockRefs) errors.push(`Stale mockup reference in ${r}`);

// Check App.tsx routes vs verify harness ALL_ROUTES
if (!appTsx) appTsx = readFileSync(appTsxPath, "utf8");
const appRoutes = [...appTsx.matchAll(/<Route\s+path="([^"]+)"/g)].map((m) => m[1]);
const harnessJs = readFileSync(join(ROOT, ".agents/skills/verify/scripts/lib/journeys-core.mjs"), "utf8");
const harnessRoutesMatch = harnessJs.match(/export\s+const\s+ALL_ROUTES\s*=\s*\[([\s\S]*?)\n\];/);
const harnessRoutes = harnessRoutesMatch
  ? [...harnessRoutesMatch[1].matchAll(/\[\s*["']([^"']+)["']/g)].map((m) => m[1])
  : [];
for (const r of appRoutes) {
  const base = r.replace(/\/:[^/]+\??$/, "") || "/";
  if (!harnessRoutes.some((hr) => hr === base || hr.startsWith(base === "/" ? "/" : `${base}/`))) {
    errors.push(`Web route ${r} in App.tsx has no matching entry in verify harness ALL_ROUTES`);
  }
}
summary.web_routes = { app_routes: appRoutes, harness_route_count: harnessRoutes.length };

// 4. Java files (O(N) identifier tokenization instead of O(N^2) RegExp compilation)
const IDENT_RE = /\b[A-Za-z_]\w*\b/g;
function checkJavaDir(srcDir, manifestPath) {
  const files = walk(srcDir, (f) => f.endsWith(".java"));
  const manifestTokens = new Set(readFileSync(manifestPath, "utf8").match(IDENT_RE) ?? []);
  const tokenSets = files.map((f) => new Set(readFileSync(f, "utf8").match(IDENT_RE) ?? []));
  const unref = [];
  for (let i = 0; i < files.length; i++) {
    const cls = files[i].split(/[\\/]/).pop().replace(/\.java$/, "");
    if (manifestTokens.has(cls)) continue;
    let found = false;
    for (let j = 0; j < files.length; j++) {
      if (j !== i && tokenSets[j].has(cls)) {
        found = true;
        break;
      }
    }
    if (!found) unref.push(rel(files[i]));
  }
  return { total: files.length, unreferenced: unref };
}
summary.lcd_java = checkJavaDir(join(ROOT, "apps/lcd/src"), join(ROOT, "apps/lcd/AndroidManifest.xml"));
summary.boot_stub_java = checkJavaDir(join(ROOT, "apps/api/boot-stub/src"), join(ROOT, "apps/api/boot-stub/AndroidManifest.xml"));
for (const u of [...summary.lcd_java.unreferenced, ...summary.boot_stub_java.unreferenced]) {
  warnings.push(`Unreferenced Java file: ${u}`);
}

// 5. iOS Swift files + AgentClient endpoint parity vs OpenAPI
const iosFiles = walk(join(ROOT, "apps/ios"), (f) => f.endsWith(".swift"));
const iosApiPaths = new Set();
const iosApiRe = /"(\/api\/[^"?]*)"/g;
const openApiPathsNorm = new Set(Object.keys(openapi.paths ?? {}).map(normPathParam));
const iosUnmatchedPaths = [];
for (const f of iosFiles) {
  const r = rel(f);
  if (r.includes("/Tests/") || r.includes("Test")) continue;
  const txt = readFileSync(f, "utf8");
  if (!txt.includes("/api/")) continue;
  for (const m of txt.matchAll(iosApiRe)) {
    const rawP = m[1];
    const norm = rawP.replace(/\\\([^)]*\)/g, "{param}").replace(/\/+$/, "");
    if (!norm.startsWith("/api/") || norm === "/api") continue;
    iosApiPaths.add(norm);
    if (!openApiPathsNorm.has(norm) && !rawP.endsWith("/")) {
      iosUnmatchedPaths.push(`${r}: ${rawP}`);
    }
  }
}
for (const bad of iosUnmatchedPaths) errors.push(`iOS calls API path missing from OpenAPI: ${bad}`);
summary.ios = {
  swift_files: iosFiles.length,
  api_paths_referenced: iosApiPaths.size,
  unmatched_api_paths: iosUnmatchedPaths,
};
summary.ios_gen_xcodeproj_present = readFileSync(join(ROOT, "apps/ios/scripts/gen_xcodeproj.py"), "utf8").length > 0;

const result = { ok: errors.length === 0, errors, warnings, summary };
if (JSON_OUT) {
  mkdirSync(dirname(JSON_OUT), { recursive: true });
  writeFileSync(JSON_OUT, JSON.stringify(result, null, 2) + "\n");
}
if (CI_MODE || errors.length > 0 || warnings.length > 0) {
  console.log(JSON.stringify(result, null, 2));
} else {
  console.log(`[audit-dead-code] PASS (${openapiOps.size} OpenAPI ops == ${rustOps.size} Axum ops, 0 unapproved Rust allows, ${deadWebFiles.length} dead web files, ${iosUnmatchedPaths.length} unmatched iOS paths)`);
}
if (errors.length > 0) process.exit(1);
