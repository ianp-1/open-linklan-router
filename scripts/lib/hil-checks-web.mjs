// Suite 6: live web console (served by the device over Tailscale) driven by headless Playwright with a bearer header.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { assertNotBannedHttp } from "./hil-adb.mjs";
import { DiagnosticsTracker, findChromium, loadPlaywright } from "../../.agents/skills/verify/scripts/lib/harness.mjs";
import { ALL_ROUTES, runVisualMatrix } from "../../.agents/skills/verify/scripts/lib/journeys-core.mjs";

export const ROUTES = ALL_ROUTES.map(([routePath]) => routePath);
const KEY_SHOTS = new Set(["/|desktop|light", "/|mobile|dark", "/cellular/radio|desktop|dark", "/cellular/esim|mobile|light", "/services/tailscale|desktop|light",
  "/settings/diagnostics|mobile|dark", "/settings/battery|desktop|dark", "/clients/topology|mobile|light"]);
const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

export async function suiteWeb(ctx) {
  const { report: r, token, out, brainDir } = ctx;
  r.begin("Suite 6: Live Web Console over Tailscale (Playwright)");
  if (ctx.skipWeb) { r.skip("all routes", "--skip-web"); return; }
  const exe = findChromium();
  if (!exe) { r.skip("all routes", "no Chromium found (set PLAYWRIGHT_EXECUTABLE_PATH)"); return; }
  const { chromium: pw } = loadPlaywright(path.join(repoRoot, "apps/web"));
  const origin = new URL(ctx.url).origin;
  const shotsDir = path.join(out, "screenshots");
  fs.mkdirSync(shotsDir, { recursive: true });
  const shots = [];
  const browser = await pw.launch({ executablePath: exe, headless: true });
  const sse = { statuses: [], bannedBlocked: [] };
  try {
    await runVisualMatrix({
      browser,
      baseUrl: origin,
      storageState: null,
      shotsDir,
      brainDir,
      shots,
      routes: ALL_ROUTES,
      parallel: false,
      requireMain: false,
      extraHTTPHeaders: { Authorization: `Bearer ${token}` },
      setupContext: async (context) => {
        await context.route("**/*", (route) => {
          const u = new URL(route.request().url());
          try { assertNotBannedHttp(route.request().method(), u.pathname, undefined); } catch { sse.bannedBlocked.push(`${route.request().method()} ${u.pathname}`); return route.abort(); }
          return route.continue();
        });
      },
      setupPage: (page) => {
        const tracker = new DiagnosticsTracker(origin);
        tracker.attachPage(page);
        page.on("response", (res) => { if (new URL(res.url()).pathname === "/api/events") sse.statuses.push(res.status()); });
        const pending = new Set();
        const apiPath = (req) => { const p = new URL(req.url()).pathname; return p.startsWith("/api/") && p !== "/api/events"; };
        page.on("request", (req) => { if (apiPath(req)) pending.add(req); });
        for (const ev of ["requestfinished", "requestfailed"]) page.on(ev, (req) => pending.delete(req));
        const settle = async () => { for (let i = 0; i < 100 && pending.size; i++) await page.waitForTimeout(50); };
        return { tracker, settle, mark: null };
      },
      afterRoute: async ({ page, pageState }) => {
        const { tracker, settle } = pageState;
        const mark = [tracker.consoleErrors.length, tracker.pageErrors.length, tracker.failedRequests.length, tracker.httpErrors.length, tracker.externalRequests.length];
        await page.waitForTimeout(4000);
        await settle();
        const text = await page.evaluate(() => document.body.innerText);
        if (/\bNaN\b|\bundefined\b/.test(text)) throw new Error(`NaN/undefined rendered: ${text.match(/.{0,30}(NaN|undefined).{0,30}/)?.[0]}`);
        if (/Stale \(>5s\)|Telemetry stream stale|Router link offline|Router restarting/.test(text)) throw new Error("SSE badge not live (Stale/Offline banner visible)");
        if (!/Live/.test(text)) throw new Error("no 'Live' SSE badge text rendered");
        const diag = [["console.error", tracker.consoleErrors], ["pageerror", tracker.pageErrors], ["requestfailed", tracker.failedRequests], ["HTTP>=400", tracker.httpErrors], ["external request", tracker.externalRequests]]
          .map(([n, a], i) => [n, a.slice(mark[i])]).filter(([, a]) => a.length);
        if (diag.length) throw new Error(diag.map(([n, a]) => `${n}: ${a.slice(0, 2).join(" | ")}`).join(" ; "));
      },
      onRouteCheck: (label, fn) => r.check(`route ${label}`, fn),
      shotNameFn: (cfg, routePath) => `${routePath === "/" ? "home" : routePath.slice(1).replace(/\//g, "-")}-${cfg.vpName}-${cfg.theme}.png`,
      captionFn: (cfg, routePath) => `${routePath} ${cfg.vpName}/${cfg.theme} live LA7-5G`,
      brainShotFilter: (cfg, routePath) => KEY_SHOTS.has(`${routePath}|${cfg.vpName}|${cfg.theme}`),
    });
  } finally { await browser.close(); }
  await r.check("EventSource authenticates with extraHTTPHeaders bearer (/api/events 200, never 401)", () => {
    must(sse.statuses.length > 0, "no /api/events request observed");
    must(sse.statuses.every((s) => s === 200), `/api/events statuses: ${[...new Set(sse.statuses)]}`);
    return `${sse.statuses.length} SSE connections`;
  });
  await r.check("no banned HTTP method/path issued by the web console", () => must(sse.bannedBlocked.length === 0, `blocked: ${sse.bannedBlocked.join(", ")}`));
  ctx.screenshots = shots.filter((s) => s.brainPath).map((s) => ({ path: s.brainPath, caption: s.caption }));
  ctx.screenshotsAll = shots.length;
}

function must(c, m) { if (!c) throw new Error(m); }
