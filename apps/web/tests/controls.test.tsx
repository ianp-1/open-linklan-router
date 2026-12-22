import { afterEach, describe, expect, test } from "bun:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { createRouterApi, resolveRequestTimeoutMs } from "@/api/client";
import type {
  ControlAction,
  ControlSimulateResponse,
  ControlsState,
  SseControlsEventData,
} from "@/api/types";
import { ControlsRemapTab } from "@/components/settings/ControlsRemapTab";
import {
  ACTION_CATEGORIES,
  ACTION_META_BY_ID,
  CONTROL_ACTIONS,
  formatControlsPresetBadge,
  getPresetDefaults,
  inferControlsPreset,
  isControlsDirty,
  STOCK_BINDINGS,
  summarizeHotspot,
  TWO_BUTTON_NAV_BINDINGS,
  timingToDraft,
  validateTimingDraft,
} from "@/components/settings/controlsCatalog";
import { La7RouterDiagram } from "@/components/settings/La7RouterDiagram";
import { TooltipProvider } from "@/components/ui/tooltip";
import { applySseEventToCache } from "@/hooks/sseCacheReducer";
import { parseSseText } from "@/lib/sse";
import { SettingsPage } from "@/pages/SettingsPage";
import { handleControlsDemoRoute } from "../scripts/demo-routes-controls.mjs";
import { readFixture, readFixtureText } from "./test-helpers";

const origFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = origFetch;
});

function callDemoControls(
  state: { controls: ControlsState },
  method: string,
  urlPath: string,
  body: Record<string, unknown> = {},
) {
  let status = 0;
  let raw = "";
  const sendJson = (_res: unknown, code: number, payload: unknown) => {
    status = code;
    raw = JSON.stringify(payload);
  };
  const handled = handleControlsDemoRoute(method, urlPath, body, state, {}, sendJson);
  return {
    handled,
    status,
    json: <T,>() => JSON.parse(raw) as T,
  };
}

describe("Controls catalog, presets, and validation", () => {
  test("maps every ControlAction across 4 categories with destructive safety flags", () => {
    expect(ACTION_CATEGORIES).toEqual([
      "LCD Navigation",
      "Network & Privacy",
      "Cellular & Troubleshooting",
      "Power & System",
    ]);
    expect(CONTROL_ACTIONS).toHaveLength(21);

    const expectedActions: ControlAction[] = [
      "none",
      "nav_next",
      "nav_prev",
      "confirm",
      "nav_home",
      "screen_sleep",
      "cycle_wifi_qr",
      "toggle_signal_finder",
      "toggle_tailscale",
      "toggle_wireguard",
      "toggle_doh",
      "toggle_wifi_ap",
      "wan_reprobe",
      "switch_sim_slot",
      "clear_rf_locks",
      "modem_reset",
      "run_speedtest",
      "cycle_charge_preset",
      "toggle_top_up",
      "toggle_lcd_stealth",
      "reboot_router",
    ];
    for (const id of expectedActions) {
      expect(ACTION_META_BY_ID[id]?.id).toBe(id);
      expect(ACTION_META_BY_ID[id]?.description.length).toBeGreaterThan(10);
    }
    expect(ACTION_META_BY_ID.modem_reset.destructive).toBe(true);
    expect(ACTION_META_BY_ID.reboot_router.destructive).toBe(true);
    expect(ACTION_META_BY_ID.nav_next.destructive).toBeUndefined();
  });

  test("switches presets cleanly, infers custom bindings, and summarizes hotspots", () => {
    const stock = getPresetDefaults("stock");
    expect(stock.intercept_power_button).toBe(false);
    expect(inferControlsPreset(stock.bindings, stock.intercept_power_button)).toBe("stock");
    expect(summarizeHotspot("power", stock.bindings, false)).toBe("Stock Sleep / Wake");
    expect(summarizeHotspot("chord", stock.bindings, false)).toBe("Inactive in Stock");
    expect(summarizeHotspot("side", stock.bindings, false)).toBe("Tap NEXT · Hold OK");

    const twoBtn = getPresetDefaults("two_button_nav");
    expect(twoBtn.intercept_power_button).toBe(true);
    expect(inferControlsPreset(twoBtn.bindings, true)).toBe("two_button_nav");
    expect(summarizeHotspot("power", twoBtn.bindings, true)).toBe("Tap PREV · Hold SLEEP");
    expect(summarizeHotspot("chord", twoBtn.bindings, true)).toBe("Press OK · Hold RF AUTO");

    const customBindings = { ...twoBtn.bindings, side_long: "toggle_tailscale" as const };
    expect(inferControlsPreset(customBindings, true)).toBe("custom");
    expect(formatControlsPresetBadge("two_button_nav")).toBe("2-Button D-Pad");
    expect(formatControlsPresetBadge("field_shortcuts")).toBe("Field Shortcuts");
    expect(formatControlsPresetBadge("stock")).toBe("1-Button Stock");
    expect(formatControlsPresetBadge("custom")).toBe("Custom Map");
  });

  test("validates timing bounds and tracks dirty state accurately", () => {
    const fixture = readFixture<ControlsState>("controls.json");
    const draft = timingToDraft(fixture.timing);
    expect(validateTimingDraft(draft)).toEqual({ ok: true, value: fixture.timing });
    expect(validateTimingDraft({ ...draft, holdMs: "499" }).ok).toBe(false);
    expect(validateTimingDraft({ ...draft, holdMs: "2501" }).ok).toBe(false);
    expect(validateTimingDraft({ ...draft, doubleTapMs: "179" }).ok).toBe(false);
    expect(validateTimingDraft({ ...draft, chordWindowMs: "451" }).ok).toBe(false);
    expect(validateTimingDraft({ ...draft, poweroffHoldMs: "2999" }).ok).toBe(false);
    expect(validateTimingDraft({ ...draft, poweroffHoldMs: "6001" }).ok).toBe(false);

    expect(
      isControlsDirty(fixture, {
        interceptPowerButton: fixture.intercept_power_button,
        bindings: fixture.bindings,
        timing: fixture.timing,
      }),
    ).toBe(false);
    expect(
      isControlsDirty(fixture, {
        interceptPowerButton: false,
        bindings: STOCK_BINDINGS,
        timing: fixture.timing,
      }),
    ).toBe(true);
  });
});

describe("Controls API client, SSE reducer, and demo routes", () => {
  test("calls GET/PUT /api/controls and POST /api/controls/simulate with proper timeouts", async () => {
    const fixture = readFixture<ControlsState>("controls.json");
    const calls: Array<{ method: string; url: string; body?: string }> = [];

    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? (input instanceof Request ? input.method : "GET");
      const bodyText =
        typeof init?.body === "string"
          ? init.body
          : input instanceof Request && method !== "GET"
            ? await input.clone().text()
            : undefined;
      calls.push({ method, url, body: bodyText });
      if (url.endsWith("/api/controls/simulate")) {
        const simRes: ControlSimulateResponse = {
          ok: true,
          trigger: "chord_short",
          action: "confirm",
          executed: true,
          feedback: "OK",
          lcd_command: "confirm",
        };
        return new Response(JSON.stringify(simRes), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(JSON.stringify(fixture), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }) as typeof fetch;

    const api = createRouterApi("http://127.0.0.1:9090");
    const loaded = await api.getControls();
    expect(loaded.preset).toBe("two_button_nav");

    await api.updateControls({
      preset: "custom",
      intercept_power_button: true,
      bindings: { ...TWO_BUTTON_NAV_BINDINGS, side_long: "toggle_tailscale" },
    });
    const sim = await api.simulateControl({ trigger: "chord_short", dry_run: false });
    expect(sim.feedback).toBe("OK");
    expect(sim.lcd_command).toBe("confirm");

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://127.0.0.1:9090/api/controls",
      "PUT http://127.0.0.1:9090/api/controls",
      "POST http://127.0.0.1:9090/api/controls/simulate",
    ]);
    expect(resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/controls/simulate" })).toBe(
      30_000,
    );
  });

  test("handles ControlsEvent SSE frames and invalidates controls query on config_updated", () => {
    const frames = parseSseText(readFixtureText("sse/sms-otp-and-ota.txt"));
    const ctrlFrame = frames.find((f) => f.kind === "event" && f.event === "ControlsEvent");
    expect(ctrlFrame?.kind).toBe("event");
    if (ctrlFrame?.kind !== "event") return;

    const qc = new QueryClient();
    const invalidated: string[] = [];
    const origInvalidate = qc.invalidateQueries.bind(qc);
    qc.invalidateQueries = ((filters?: { queryKey?: unknown[] }) => {
      invalidated.push(String(filters?.queryKey?.[0] ?? ""));
      return origInvalidate(filters);
    }) as typeof qc.invalidateQueries;

    qc.setQueryData(["controls"], readFixture<ControlsState>("controls.json"));
    applySseEventToCache(qc, ctrlFrame.payload);
    expect(qc.getQueryData<SseControlsEventData>(["controls-last-event"])?.feedback).toBe("OK");
    expect(invalidated).toEqual([]);

    applySseEventToCache(qc, {
      type: "ControlsEvent",
      data: {
        timestamp: "2026-12-21T09:20:00.000Z",
        kind: "config_updated",
        preset: "field_shortcuts",
        intercept_power_button: true,
      },
    });
    expect(qc.getQueryData<ControlsState>(["controls"])?.preset).toBe("field_shortcuts");
    expect(invalidated).toEqual(["controls"]);
  });

  test("demo routes support preset switch, custom remapping, validation, and Test Press simulation", () => {
    const state = { controls: readFixture<ControlsState>("controls.json") };

    const initial = callDemoControls(state, "GET", "/api/controls");
    expect(initial.status).toBe(200);
    expect(initial.json<ControlsState>().preset).toBe("two_button_nav");

    const stock = callDemoControls(state, "PUT", "/api/controls", { preset: "stock" });
    expect(stock.status).toBe(200);
    expect(stock.json<ControlsState>().intercept_power_button).toBe(false);
    expect(stock.json<ControlsState>().runtime.grab_active).toBe(false);

    const stockPowerSim = callDemoControls(state, "POST", "/api/controls/simulate", {
      trigger: "power_short",
      dry_run: false,
    });
    expect(stockPowerSim.status).toBe(200);
    expect(stockPowerSim.json<ControlSimulateResponse>().executed).toBe(false);

    const custom = callDemoControls(state, "PUT", "/api/controls", {
      intercept_power_button: true,
      bindings: { ...TWO_BUTTON_NAV_BINDINGS, side_long: "reboot_router" },
    });
    expect(custom.status).toBe(200);
    expect(custom.json<ControlsState>().preset).toBe("custom");
    expect(custom.json<ControlsState>().runtime.grab_active).toBe(true);

    const dryRunSim = callDemoControls(state, "POST", "/api/controls/simulate", {
      trigger: "side_long",
      dry_run: true,
    });
    expect(dryRunSim.status).toBe(200);
    expect(dryRunSim.json<ControlSimulateResponse>().executed).toBe(false);
    expect(dryRunSim.json<ControlSimulateResponse>().feedback).toBe("Dry run: REBOOT");

    const badTiming = callDemoControls(state, "PUT", "/api/controls", {
      timing: { hold_ms: 100, double_tap_ms: 320, chord_window_ms: 240, poweroff_hold_ms: 4000 },
    });
    expect(badTiming.status).toBe(400);
  });
});

describe("Controls UI components SSR verification", () => {
  test("renders La7RouterDiagram hotspots, ControlsRemapTab studio, and SettingsPage controls section", () => {
    const fixture = readFixture<ControlsState>("controls.json");

    const diagramHtml = renderToStaticMarkup(
      <La7RouterDiagram
        selectedHotspot="chord"
        onSelectHotspot={() => {}}
        bindings={fixture.bindings}
        interceptPowerButton={true}
        pulsingHotspot="chord"
        lcdFeedback="OK"
      />,
    );
    expect(diagramHtml).toContain('role="radiogroup"');
    const powerIdx = diagramHtml.indexOf('data-hotspot-pill="power"');
    const chordIdx = diagramHtml.indexOf('data-hotspot-pill="chord"');
    const sideIdx = diagramHtml.indexOf('data-hotspot-pill="side"');
    expect(powerIdx).toBeGreaterThan(-1);
    expect(chordIdx).toBeGreaterThan(powerIdx);
    expect(sideIdx).toBeGreaterThan(chordIdx);
    expect(diagramHtml).toContain("Press OK · Hold RF AUTO");
    expect(diagramHtml).toContain("LA7-5G Pocket Router");

    const qc = new QueryClient();
    qc.setQueryData(["controls"], fixture);

    const tabHtml = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <TooltipProvider>
          <ControlsRemapTab onRequestConfirm={() => {}} onToast={() => {}} />
        </TooltipProvider>
      </QueryClientProvider>,
    );
    expect(tabHtml).toContain("Hardware Controls");
    expect(tabHtml).toContain("Classic 1-Button");
    expect(tabHtml).toContain("Two-Button D-Pad");
    expect(tabHtml).toContain("Field Shortcuts");
    expect(tabHtml).toContain("Hardware Grab Active");
    expect(tabHtml).toContain("Intercept Power Button for Remapping");
    expect(tabHtml).toContain("Hardware Power Off (4.0s Hold)");
    expect(tabHtml).toContain("Locked Safety");
    expect(tabHtml).toContain('data-test-trigger="power_short"');
    expect(tabHtml).toContain("Gesture Timing &amp; Hardware Diagnostics");
    expect(tabHtml).toContain('label="LCD Navigation"');
    expect(tabHtml).toContain('label="Network &amp; Privacy"');
    expect(tabHtml).toContain('label="Cellular &amp; Troubleshooting"');
    expect(tabHtml).toContain('label="Power &amp; System"');

    const settingsHtml = renderToStaticMarkup(
      <QueryClientProvider client={qc}>
        <SettingsPage
          activeSub="hardware"
          navigate={() => {}}
          onRequestConfirm={() => {}}
          onRebooting={() => {}}
          onToast={() => {}}
        />
      </QueryClientProvider>,
    );
    expect(settingsHtml).toContain("Display &amp; Buttons");
    expect(settingsHtml).toContain("Hardware Controls");
    expect(settingsHtml).toContain("2-Button D-Pad");
    expect(settingsHtml).toContain("Two-Button D-Pad");
  });
});
