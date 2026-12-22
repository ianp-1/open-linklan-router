import { assert, captureScreenshot, cardTitle, ensureSwitch, navigateSpa, pollUntil } from "./harness.mjs";
import { hasDisabledPackage } from "./sim-control.mjs";

async function runBatteryThermalsFlow({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Settings", /Battery & Thermals/i);
  await cardTitle(page, /Battery & Smart Charging/i).waitFor({ state: "visible", timeout: 10000 });

  await ensureSwitch(page.getByRole("switch", { name: "Enable Smart Charging Bypass" }), true);
  const scThumb = page.locator("#sc-soc-slider [role='slider']");
  await scThumb.focus();
  for (let i = 0; i < 16; i += 1) {
    const cur = Number(await scThumb.getAttribute("aria-valuenow"));
    if (cur === 80) break;
    await page.keyboard.press(cur < 80 ? "ArrowRight" : "ArrowLeft");
  }
  await page.getByRole("button", { name: "Save Charging Policy" }).click();
  await page.getByText(/Smart Charging configuration saved/i).waitFor({ state: "visible", timeout: 10000 });

  if (sim.enabled) {
    await sim.waitForState(
      (st) => st?.sysfs?.enable_sc === true && Number(st?.sysfs?.sc_tuisoc) === 80,
      "sysfs.enable_sc=true and sysfs.sc_tuisoc=80",
      8000,
    );

    await sim.scenario("thermal_spike");
    await pollUntil(
      async () => {
        const txt = await page.locator("main").innerText();
        return /Peak\s+(8[0-9]|9\d|\d{3})\.\d°C/i.test(txt);
      },
      { timeoutMs: 12000, intervalMs: 300, label: "thermal_spike UI update" },
    );
    await captureScreenshot(page, shotsDir, brainDir, "settings-thermal-spike.png", "Thermal spike alert in Battery and Thermals", shots);

    await sim.scenario("thermal_normal");
    await pollUntil(
      async () => {
        const txt = await page.locator("main").innerText();
        return /Peak\s+([0-6]\d|7[0-4])\.\d°C/i.test(txt);
      },
      { timeoutMs: 12000, intervalMs: 300, label: "thermal_normal recovery" },
    );
  } else {
    const sensorsDisclosure = page.getByRole("button", { name: /All Thermal Sensors/i });
    await sensorsDisclosure.waitFor({ state: "visible", timeout: 5000 });
    if ((await sensorsDisclosure.getAttribute("aria-expanded")) === "false") {
      await sensorsDisclosure.click();
    }
    const zoneCount = await page.locator('[data-testid="thermal-zone-row"]').count();
    assert(zoneCount >= 6, `Expected thermal zones rendered, saw ${zoneCount}`);
  }

  return { smartChargingVerified: true, thermalScenarioVerified: sim.enabled };
}

async function clickDebloatSwitchAndWait(page, locator, desired) {
  await locator.click();
  await pollUntil(
    async () => (await locator.getAttribute("aria-checked")) === desired && !(await locator.isDisabled()),
    { timeoutMs: 25000, intervalMs: 200, label: `debloat switch aria-checked=${desired}` },
  );
  await page.getByText(/Optimization updated|Debloat policy updated/i).waitFor({ state: "visible", timeout: 5000 });
}

async function runDebloatHardwareFlow({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Settings", /System Cleanup/i);
  await cardTitle(page, /Reversible Stock Debloat/i).waitFor({ state: "visible", timeout: 10000 });

  const tier1Switch = page.getByRole("switch", { name: "Tier 1 Safe Router Cleanup" });
  if ((await tier1Switch.getAttribute("aria-checked")) !== "true") {
    await clickDebloatSwitchAndWait(page, tier1Switch, "true");
  } else {
    await clickDebloatSwitchAndWait(page, tier1Switch, "false");
    await clickDebloatSwitchAndWait(page, tier1Switch, "true");
  }

  if (sim.enabled) {
    await sim.waitForState(
      (st) => hasDisabledPackage(st?.shims, "com.android.launcher3") || hasDisabledPackage(st?.shims, "com.jintaiyi.update"),
      "Tier 1 packages disabled in shims",
      8000,
    );
  }

  await navigateSpa(page, "Settings", /Display & Buttons/i);
  await cardTitle(page, /Front 240x320 LCD/i).waitFor({ state: "visible", timeout: 10000 });

  const lcdDisclosure = page.getByRole("button", { name: /Display Brightness & Timeout/i });
  await lcdDisclosure.waitFor({ state: "visible", timeout: 5000 });
  assert((await lcdDisclosure.getAttribute("aria-expanded")) === "false", "Expected Display Brightness & Timeout collapsed by default");
  await lcdDisclosure.click();

  await page.locator("#lcd-brightness").fill("128");
  await page.locator("#lcd-timeout").fill("30");
  await page.getByRole("button", { name: "Save LCD Settings" }).click();
  await page.getByText(/Front LCD settings synced to router/i).waitFor({ state: "visible", timeout: 10000 });
  if (sim.enabled) {
    await sim.waitForState(
      (st) =>
        String(st?.shims?.settings_system?.screen_brightness ?? "") === "128" &&
        String(st?.shims?.settings_system?.screen_off_timeout ?? "") === "30000",
      "settings_system updated with screen_brightness=128 and screen_off_timeout=30000",
      8000,
    );
  }
  await captureScreenshot(page, shotsDir, brainDir, "settings-debloat-hardware.png", "Display and hardware controls settings", shots);

  return { tier1DebloatVerified: true, lcdSettingsVerified: true };
}

async function runSchedulerDiagnosticsUpdatesFlow({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Services", /^Automation$/i);
  await cardTitle(page, "Nightly Maintenance Scheduler").waitFor({ state: "visible", timeout: 10000 });
  await ensureSwitch(page.getByRole("switch", { name: "Enable Nightly Maintenance Reboot" }), true);
  await page.locator("#sched-time").fill("04:00");
  await page.locator("#sched-tz").fill("UTC");
  await page.getByRole("button", { name: "Save Schedule" }).click();
  await page.getByText(/Maintenance reboot schedule saved/i).waitFor({ state: "visible", timeout: 10000 });

  await navigateSpa(page, "Settings", /General & Power/i);
  await cardTitle(page, /Agent Health & Power Controls/i).waitFor({ state: "visible", timeout: 10000 });

  await navigateSpa(page, "Settings", /Network Tools/i);
  const netPlaneDisclosure = page.getByRole("button", { name: /Inspect Routing & DNS Plane/i });
  await netPlaneDisclosure.waitFor({ state: "visible", timeout: 5000 });
  assert((await netPlaneDisclosure.getAttribute("aria-expanded")) === "false", "Expected Inspect Routing & DNS Plane collapsed by default");

  await navigateSpa(page, "Settings", /Logs & Telemetry/i);
  const otlpSwitch = page.getByRole("switch", { name: /Enable (OTLP|OpenTelemetry)/i });
  await otlpSwitch.waitFor({ state: "visible", timeout: 10000 });
  if (sim.enabled) {
    await page.getByText("Env Override", { exact: true }).waitFor({ state: "visible", timeout: 10000 });
    assert((await otlpSwitch.getAttribute("aria-checked")) === "false", "Expected OTLP switch OFF under sim Env Override");
  } else {
    assert((await otlpSwitch.getAttribute("aria-checked")) === "false", "Expected OTLP switch default OFF");
  }
  await page.getByRole("button", { name: "Refresh" }).click();

  await navigateSpa(page, "Settings", /Security & Pairing/i);
  await page.getByLabel("iOS pairing device label").fill("iPhone E2E");
  await page.getByRole("button", { name: "Pair QR" }).click();
  await page.getByRole("img", { name: "iOS 27 Bearer pairing QR code" }).waitFor({ state: "visible", timeout: 10000 });
  await captureScreenshot(page, shotsDir, brainDir, "settings-diagnostics-qr.png", "Security and iOS pairing QR", shots);

  await navigateSpa(page, "Settings", /Software Update/i);
  await cardTitle(page, /Software Update/i).waitFor({ state: "visible", timeout: 10000 });
  await page
    .getByRole("button", { name: "Download and Install" })
    .or(page.getByText(/up to date/i))
    .waitFor({ state: "visible", timeout: 10000 });
  await captureScreenshot(page, shotsDir, brainDir, "settings-updates-check.png", "Simplified software update view", shots);

  return { schedulerVerified: true, diagnosticsVerified: true, otaCheckVerified: true };
}

export async function runSettingsJourneys(ctx) {
  const battery = await runBatteryThermalsFlow(ctx);
  const debloat = await runDebloatHardwareFlow(ctx);
  const rest = await runSchedulerDiagnosticsUpdatesFlow(ctx);
  return { ...battery, ...debloat, ...rest };
}
