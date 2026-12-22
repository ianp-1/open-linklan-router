import fs from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import {
  buildBootstrapPlatformFields,
  handlePlatformDemoRoute,
  initPlatformState,
} from "./scripts/demo-platform-routes.mjs";
import { handleControlsDemoRoute } from "./scripts/demo-routes-controls.mjs";
import { handleCoreGetDemoRoute, handleCoreMutationDemoRoute } from "./scripts/demo-routes-core.mjs";
import { handleRfDemoRoute, syncStatusWithRf } from "./scripts/demo-routes-rf.mjs";
import { handleSystemDemoRoute, syncStatusWithWan } from "./scripts/demo-routes-system.mjs";
import { handleWave2DemoRoute, initWave2State } from "./scripts/demo-routes-wave2.mjs";
import { handleWave3DemoRoute, initWave3State } from "./scripts/demo-routes-wave3.mjs";

const FIXTURES_DIR = path.resolve(import.meta.dirname, "../../contracts/fixtures");

const FIXTURE_FILES = {
  status: "status.json",
  history: "telemetry-history.json",
  clients: "clients.json",
  charging: "power-charging.json",
  powerHardware: "power-hardware.json",
  thermalGovernor: "power-thermal-governor.json",
  thermals: "power-thermals.json",
  leds: "power-leds.json",
  health: "health.json",
  ota: "ota-status.json",
  lcd: "lcd-settings.json",
  controls: "controls.json",
  euicc: "esim-euicc.json",
  esimNotifications: "esim-notifications.json",
  simSlot: "modem-sim-slot.json",
  modemBands: "modem-bands.json",
  rfDiagnostics: "modem-rf-diagnostics.json",
  rfAuto: "modem-rf-auto.json",
  plmnScan: "modem-plmn-scan.json",
  apns: "modem-apns.json",
  smsThreads: "sms-threads.json",
  smsForwarding: "sms-forwarding.json",
  softAp: "wifi-softap.json",
  tailscale: "services-tailscale.json",
  doh: "services-doh.json",
  traffic: "traffic.json",
  wan: "wan.json",
  wanWifiScan: "wan-wifi-scan.json",
  wanWifiProfiles: "wan-wifi-profiles.json",
  debloat: "system-debloat.json",
  scheduler: "services-scheduler.json",
  diagnostics: "diagnostics-bundle.json",
  diagnosticsNet: "diagnostics-net.json",
  observability: "observability.json",
  authTokens: "auth-tokens.json",
  plugins: "plugins.json",
  vpn: "vpn.json",
  esimAutoPolicy: "esim-auto-policy.json",
  esimMetadata: "esim-metadata.json",
  configProfiles: "config-profiles.json",
  routerAlerts: "services-alerts.json",
  pushVapidKey: "services-push-vapid-key.json",
  pushSubscriptions: "services-push-subscriptions.json",
  speedtest: "diagnostics-speedtest.json",
} as const;

type FixtureKey = keyof typeof FIXTURE_FILES;
// biome-ignore lint/suspicious/noExplicitAny: Node preview middleware mutates fixture JSON clones dynamically
type State = Record<FixtureKey, any> & Record<string, any>;

function loadInitialState(): State {
  const entries = Object.entries(FIXTURE_FILES).map(([key, file]) => [
    key,
    JSON.parse(fs.readFileSync(path.join(FIXTURES_DIR, file), "utf8")),
  ]);
  const state = Object.fromEntries(entries) as State;
  syncStatusWithWan(state);
  syncStatusWithRf(state);
  initPlatformState(state);
  initWave2State(state);
  initWave3State(state);
  return state;
}

function sendJson(res: ServerResponse, status: number, payload: unknown): void {
  res.statusCode = status;
  res.setHeader("Content-Type", "application/json");
  res.end(JSON.stringify(payload));
}

function sendNoContent(res: ServerResponse): void {
  res.statusCode = 204;
  res.end();
}

function readJsonBody(req: IncomingMessage): Promise<Record<string, unknown>> {
  return new Promise((resolve) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => chunks.push(chunk));
    req.on("end", () => {
      if (chunks.length === 0) return resolve({});
      try {
        resolve(JSON.parse(Buffer.concat(chunks).toString("utf8")) as Record<string, unknown>);
      } catch {
        resolve({});
      }
    });
    req.on("error", () => resolve({}));
  });
}

function previewContractApiPlugin(): Plugin {
  return {
    name: "preview-contract-api",
    configurePreviewServer(server) {
      const state = loadInitialState();

      server.middlewares.use(async (req, res, next) => {
        const parsedUrl = new URL(req.url ?? "/", "http://127.0.0.1");
        const urlPath = parsedUrl.pathname;
        const method = req.method ?? "GET";
        if (!urlPath.startsWith("/api/")) return next();

        if (method === "GET" && urlPath === "/api/bootstrap") {
          return sendJson(res, 200, {
            status: state.status,
            history: state.history,
            clients: state.clients,
            charging: state.charging,
            thermals: state.thermals,
            ota: state.ota,
            lcd: state.lcd,
            observability: state.observability,
            ...buildBootstrapPlatformFields(state),
          });
        }
        if (
          method === "GET" &&
          (handleControlsDemoRoute(method, urlPath, {}, state, res, sendJson) ||
            handleWave3DemoRoute(method, urlPath, parsedUrl, {}, state, res, sendJson))
        ) {
          return;
        }
        if (handleCoreGetDemoRoute(method, urlPath, state, req, res, FIXTURES_DIR, sendJson)) {
          return;
        }

        const body = method === "GET" || method === "HEAD" ? {} : await readJsonBody(req);

        if (handleControlsDemoRoute(method, urlPath, body, state, res, sendJson)) {
          return;
        }
        if (handleWave3DemoRoute(method, urlPath, parsedUrl, body, state, res, sendJson)) {
          return;
        }
        if (handleRfDemoRoute(method, urlPath, body, state, res, sendJson)) {
          return;
        }
        if (handleWave2DemoRoute(method, urlPath, body, state, res, sendJson)) {
          return;
        }
        if (handlePlatformDemoRoute(method, urlPath, parsedUrl, body, state, res, sendJson, sendNoContent)) {
          return;
        }
        if (handleCoreMutationDemoRoute(method, urlPath, parsedUrl, body, state, res, sendJson)) {
          return;
        }
        if (handleSystemDemoRoute(method, urlPath, body, state, res, sendJson)) {
          return;
        }

        return sendJson(res, 404, {
          code: "not_found",
          message: `Unmocked route ${method} ${urlPath}`,
          retryable: false,
        });
      });
    },
  };
}

function offlineAssetsPlugin(): Plugin {
  return {
    name: "offline-assets",
    generateBundle(_options, bundle) {
      for (const item of Object.values(bundle)) {
        if (item.type === "asset" && item.fileName.endsWith(".css") && typeof item.source === "string") {
          item.source = item.source.replace(/\/\*![\s\S]*?https?:\/\/[\s\S]*?\*\//g, "");
        }
        if (item.type === "chunk" && item.fileName.endsWith(".js")) {
          item.code = item.code
            .replaceAll("https://react.dev/errors/", "react.dev/errors/")
            .replace(/(["'])(https?):\/\/([a-zA-Z0-9.-][^"']*)\1/g, "$1$2:$1+$1//$3$1");
        }
      }
    },
  };
}

const AUTH_DIALOG_CHUNK_MODULES = [
  "/src/components/AuthDialog.tsx",
  "/src/components/ui/dialog.tsx",
  "/src/components/ui/input.tsx",
  "/src/components/ui/switch.tsx",
  "/node_modules/lucide-react/dist/esm/icons/lock.js",
  "/node_modules/lucide-react/dist/esm/icons/shield-check.js",
  "/node_modules/react-dom/index.js?commonjs-es-import",
];

const AUTH_DIALOG_RADIX_RE =
  /\/node_modules\/(?:@radix-ui\/(?:react-(?:dialog|compose-refs|context|dismissable-layer|focus-guards|focus-scope|id|portal|presence|primitive|slot|use-callback-ref|use-controllable-state|use-effect-event|use-escape-keydown|use-is-hydrated|use-layout-effect|use-previous|use-size)|utils)|react-remove-scroll(?:-bar)?|react-style-singleton|use-callback-ref|use-sidecar|aria-hidden|get-nonce|tslib)\//;

function authDialogManualChunk(id: string): string | undefined {
  const norm = id.replaceAll("\\", "/");
  if (AUTH_DIALOG_CHUNK_MODULES.some((suffix) => norm.endsWith(suffix)) || AUTH_DIALOG_RADIX_RE.test(norm)) {
    return "auth-dialog";
  }
  return undefined;
}

export default defineConfig({
  plugins: [react(), tailwindcss(), previewContractApiPlugin(), offlineAssetsPlugin()],
  build: {
    target: "es2022",
    sourcemap: false,
    modulePreload: { polyfill: false },
    rollupOptions: {
      output: {
        manualChunks: authDialogManualChunk,
      },
    },
    minify: "oxc",
  },
  resolve: {
    alias: {
      "@": path.resolve(import.meta.dirname, "./src"),
    },
  },
});
