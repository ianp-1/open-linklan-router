#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import {
  assert,
  DiagnosticsTracker,
  findChromium,
  loadPlaywright,
  startVitePreview,
  stopChild,
  waitForReady,
} from "./lib/harness.mjs";
import { runCellularJourneys } from "./lib/journeys-cellular.mjs";
import { runAuthJourney, runChaosJourney, runDashboardJourney, runVisualMatrix } from "./lib/journeys-core.mjs";
import { runClientsJourneys, runServicesJourneys } from "./lib/journeys-network.mjs";
import { runSettingsJourneys } from "./lib/journeys-settings.mjs";
import { SimControlClient } from "./lib/sim-control.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(HERE, "../../../..");
const WEB_DIR = path.join(REPO_ROOT, "apps", "web");

function parseArgs(argv) {
  const cmd = argv[0] && !argv[0].startsWith("-") ? argv[0] : "run";
  const rest = argv[0] && !argv[0].startsWith("-") ? argv.slice(1) : argv;
  if (cmd !== "run" && cmd !== "doctor") {
    throw new Error(`Unknown command: ${cmd}`);
  }
  const opts = {
    cmd,
    url: null,
    controlUrl: null,
    dataDir: null,
    outDir: null,
    brainDir: null,
    demo: false,
    noBuild: false,
    smoke: false,
    skipVisualMatrix: false,
  };
  for (let i = 0; i < rest.length; i++) {
    const arg = rest[i];
    if (arg === "--") continue;
    else if (arg === "--url" && rest[i + 1]) opts.url = rest[++i].replace(/\/+$/, "");
    else if (arg === "--control-url" && rest[i + 1]) opts.controlUrl = rest[++i].replace(/\/+$/, "");
    else if (arg === "--data-dir" && rest[i + 1]) opts.dataDir = path.resolve(rest[++i]);
    else if (arg === "--out" && rest[i + 1]) opts.outDir = path.resolve(rest[++i]);
    else if (arg === "--brain-dir" && rest[i + 1]) opts.brainDir = path.resolve(rest[++i]);
    else if (arg === "--demo") opts.demo = true;
    else if (arg === "--no-build") opts.noBuild = true;
    else if (arg === "--smoke") opts.smoke = true;
    else if (arg === "--skip-visual-matrix") opts.skipVisualMatrix = true;
    else throw new Error(`Unknown or incomplete flag: ${arg}`);
  }
  if (opts.controlUrl && !opts.url) {
    throw new Error("--control-url requires --url <agent_url>");
  }
  if (!opts.url && !opts.controlUrl) {
    opts.demo = true;
  }
  return opts;
}

function runDoctor() {
  const viteBin = path.join(WEB_DIR, "node_modules", "vite", "bin", "vite.js");
  const pkgExists = fs.existsSync(path.join(WEB_DIR, "package.json"));
  const viteExists = fs.existsSync(viteBin);
  const distExists = fs.existsSync(path.join(WEB_DIR, "dist", "index.html"));
  let pwResolved = false;
  try {
    loadPlaywright(WEB_DIR);
    pwResolved = true;
  } catch {
    pwResolved = false;
  }
  const chromiumPath = findChromium();
  const status = {
    ok: pkgExists && viteExists && pwResolved && Boolean(chromiumPath),
    webDir: WEB_DIR,
    packageJson: pkgExists,
    viteBin: viteExists,
    playwrightCore: pwResolved,
    distIndex: distExists,
    chromiumPath,
  };
  console.log(JSON.stringify(status, null, 2));
  return status.ok ? 0 : 1;
}

async function runSuite(opts) {
  const chromiumPath = findChromium();
  assert(chromiumPath, "No Chromium/Chrome executable found. Set PLAYWRIGHT_EXECUTABLE_PATH or install Playwright Chromium.");

  let child = null;
  let serverLogs = [];
  let baseUrl = opts.url;

  if (!baseUrl) {
    const started = await startVitePreview(WEB_DIR, opts.noBuild);
    baseUrl = started.baseUrl;
    child = started.child;
    serverLogs = started.serverLogs;
  }

  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const defaultPrefix = opts.smoke ? "web" : "web-e2e";
  const outDir = opts.outDir ?? path.join(REPO_ROOT, ".audit", "verify", `${defaultPrefix}-${stamp}`);
  const shotsDir = opts.smoke ? outDir : path.join(outDir, "screenshots");
  fs.mkdirSync(shotsDir, { recursive: true });

  const targetOrigin = new URL(baseUrl).origin;
  const sim = new SimControlClient(opts.controlUrl, opts.dataDir);
  const diagnostics = new DiagnosticsTracker(targetOrigin);
  const shots = [];
  const journeys = {};
  let visualMatrix = [];
  let runError = null;
  let browser;

  try {
    await waitForReady(`${baseUrl}/`, child);
    if (sim.enabled) {
      await sim.health();
    }

    const { chromium } = loadPlaywright(WEB_DIR);
    browser = await chromium.launch({
      executablePath: chromiumPath,
      headless: true,
      args: [
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-default-apps",
        "--disable-sync",
        "--metrics-recording-only",
        "--no-first-run",
      ],
    });

    if (opts.smoke) {
      visualMatrix = await runVisualMatrix({
        browser,
        baseUrl,
        storageState: null,
        shotsDir,
        brainDir: opts.brainDir,
        diagnostics,
        shots,
        routes: [["/", "dashboard"]],
        requireMain: false,
        skipThemeAssert: true,
        shotNameFn: (cfg) => `${cfg.name}.png`,
        captionFn: (cfg) => `${cfg.name} smoke view`,
      });
    } else {
      const authContext = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        colorScheme: "light",
        reducedMotion: "reduce",
      });
      const authPage = await authContext.newPage();
      diagnostics.attachPage(authPage);

      let storageState = null;
      try {
        journeys.auth = await runAuthJourney({
          page: authPage,
          baseUrl,
          demoMode: opts.demo,
          sim,
          diagnostics,
          shotsDir,
          brainDir: opts.brainDir,
          shots,
        });
        storageState = await authContext.storageState();
      } finally {
        await authContext.close();
      }

      if (!opts.skipVisualMatrix) {
        visualMatrix = await runVisualMatrix({
          browser,
          baseUrl,
          storageState,
          shotsDir,
          brainDir: opts.brainDir,
          diagnostics,
          shots,
        });
      }

      const fnContext = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        colorScheme: "light",
        reducedMotion: "reduce",
        storageState: storageState ?? undefined,
      });
      const fnPage = await fnContext.newPage();
      diagnostics.attachPage(fnPage);

      try {
        const ctx = {
          page: fnPage,
          baseUrl,
          agentUrl: baseUrl,
          demoMode: opts.demo,
          dataDir: opts.dataDir,
          sim,
          diagnostics,
          shotsDir,
          brainDir: opts.brainDir,
          shots,
        };
        journeys.dashboard = await runDashboardJourney(ctx);
        journeys.cellular = await runCellularJourneys(ctx);
        journeys.clients = await runClientsJourneys(ctx);
        journeys.services = await runServicesJourneys(ctx);
        journeys.settings = await runSettingsJourneys(ctx);
        journeys.chaos = await runChaosJourney(ctx);
      } finally {
        await fnContext.close();
      }
    }
  } catch (err) {
    runError = err instanceof Error ? err.message : String(err);
  } finally {
    await browser?.close().catch(() => {});
    await stopChild(child);
  }

  const ok = !runError && !diagnostics.hasErrors();
  const reportPath = path.join(outDir, "report.json");
  const report = {
    ok,
    mode: opts.smoke ? "smoke" : sim.enabled ? "live-sim" : opts.demo ? "demo" : "live-agent",
    baseUrl,
    controlUrl: opts.controlUrl,
    chromiumPath,
    runError,
    journeys,
    visualChecks: visualMatrix.length,
    visualMatrix,
    diagnostics: {
      consoleErrors: diagnostics.consoleErrors,
      pageErrors: diagnostics.pageErrors,
      failedRequests: diagnostics.failedRequests,
      httpErrors: diagnostics.httpErrors,
      externalRequests: diagnostics.externalRequests,
      allowed401Count: diagnostics.allowed401Count,
      allowed403Count: diagnostics.allowed403Count,
    },
    screenshots: shots,
    serverLogs: ok ? undefined : serverLogs.join("").slice(-2000),
  };
  fs.writeFileSync(reportPath, `${JSON.stringify(report, null, 2)}\n`, "utf8");

  assert(fs.existsSync(reportPath), "E2E report.json missing after cleanup");
  for (const shot of shots) {
    assert(fs.existsSync(shot.path), `Missing screenshot: ${shot.path}`);
  }

  console.log(
    JSON.stringify(
      {
        ok,
        mode: report.mode,
        reportPath,
        visualChecks: report.visualChecks,
        journeys,
        diagnostics: report.diagnostics,
        screenshotCount: shots.length,
        runError,
      },
      null,
      2,
    ),
  );
  return ok ? 0 : 1;
}

try {
  const opts = parseArgs(process.argv.slice(2));
  process.exitCode = opts.cmd === "doctor" ? runDoctor() : await runSuite(opts);
} catch (err) {
  console.error(err instanceof Error ? err.message : String(err));
  process.exitCode = 1;
}
