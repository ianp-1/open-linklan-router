import { assert, assertRenderedAndNoOverflow, assertUiHygiene, buildAppUrl, captureScreenshot, cardTitle, navigateSpa, pollUntil } from "./harness.mjs";

const ADMIN_PASS = "TestAdminPass123!";

export const ALL_ROUTES = [
  ["/", "dashboard"],
  ["/internet/esim", "internet-esim"],
  ["/internet/radio", "internet-radio"],
  ["/internet/wan", "internet-wan"],
  ["/internet/sms", "internet-sms"],
  ["/internet/at", "internet-at"],
  ["/network/clients", "network-clients"],
  ["/network/wifi", "network-wifi"],
  ["/network/topology", "network-topology"],
  ["/network/traffic", "network-traffic"],
  ["/services/vpn", "services-vpn"],
  ["/services/dns", "services-dns"],
  ["/services/automation", "services-automation"],
  ["/services/plugins", "services-plugins"],
  ["/settings/general", "settings-general"],
  ["/settings/battery", "settings-battery"],
  ["/settings/hardware", "settings-hardware"],
  ["/settings/security", "settings-security"],
  ["/settings/updates", "settings-updates"],
  ["/settings/cleanup", "settings-cleanup"],
  ["/settings/tools", "settings-tools"],
  ["/settings/logs", "settings-logs"],
];

const KEY_SCREENSHOT_SLUGS = new Set([
  "dashboard",
  "internet-esim",
  "internet-wan",
  "network-wifi",
  "services-vpn",
  "settings-general",
  "settings-battery",
  "settings-hardware",
]);
const MATRIX_CONFIGS = [
  { name: "desktop-light", vpName: "desktop", viewport: { width: 1280, height: 800 }, theme: "light", colorScheme: "light" },
  { name: "desktop-dark", vpName: "desktop", viewport: { width: 1280, height: 800 }, theme: "dark", colorScheme: "dark" },
  { name: "mobile-light", vpName: "mobile", viewport: { width: 390, height: 844 }, theme: "light", colorScheme: "light" },
  { name: "mobile-dark", vpName: "mobile", viewport: { width: 390, height: 844 }, theme: "dark", colorScheme: "dark" },
];

async function waitForDashboardReady(page) {
  await page.getByRole("heading", { name: "Router & Carrier Health" }).waitFor({ state: "visible", timeout: 15000 });
}

export async function runAuthJourney({ page, baseUrl, demoMode, sim, diagnostics, shotsDir, brainDir, shots }) {
  if (demoMode) {
    await page.goto(buildAppUrl(baseUrl, "/"), { waitUntil: "domcontentloaded" });
    await waitForDashboardReady(page);
    await diagnostics.withExpected401(async () => {
      await page.getByRole("button", { name: "Sign Out" }).click();
      await page.getByRole("heading", { name: "Sign In to LA7-5G" }).waitFor({ state: "visible", timeout: 10000 });
      const rememberSwitch = page.locator("#router-auth-remember");
      await rememberSwitch.waitFor({ state: "visible", timeout: 5000 });
      assert(
        (await rememberSwitch.getAttribute("aria-checked")) === "false",
        "Expected Remember me switch to default to unchecked",
      );
      await rememberSwitch.click();
      assert(
        (await rememberSwitch.getAttribute("aria-checked")) === "true",
        "Expected Remember me switch to toggle on",
      );
      await page.locator("#router-auth-password").fill(ADMIN_PASS);
      await page.getByRole("button", { name: "Sign In" }).click();
      await page.getByRole("heading", { name: "Sign In to LA7-5G" }).waitFor({ state: "hidden", timeout: 10000 });
    });
    await waitForDashboardReady(page);
    return { mode: "demo", setupVerified: false, logoutLoginVerified: true, rememberMeVerified: true };
  }

  let setupVerified = false;
  await diagnostics.withExpected401(async () => {
    await page.goto(buildAppUrl(baseUrl, "/"), { waitUntil: "domcontentloaded" });
    const dialog = page.getByRole("dialog");
    await dialog.waitFor({ state: "visible", timeout: 15000 });
    await captureScreenshot(page, shotsDir, brainDir, "auth-gate.png", "Unauthenticated router login gate", shots);

    const rememberSwitch = page.locator("#router-auth-remember");
    await rememberSwitch.waitFor({ state: "visible", timeout: 5000 });
    assert(
      (await rememberSwitch.getAttribute("aria-checked")) === "false",
      "Expected Remember me switch to default to unchecked on initial auth",
    );

    const setupHeading = page.getByRole("heading", { name: "Set Router Password" });
    const firstBootBtn = page.getByRole("button", { name: /First boot\? Set initial password/i });
    const alreadyInSetup = await setupHeading.isVisible().catch(() => false);
    const needsSetupClick = !alreadyInSetup && !sim.hasAuthFile() && (await firstBootBtn.isVisible().catch(() => false));
    if (alreadyInSetup || needsSetupClick) {
      if (needsSetupClick) {
        await firstBootBtn.click();
        await setupHeading.waitFor({ state: "visible", timeout: 5000 });
      }
      await page.locator("#router-auth-password").fill(ADMIN_PASS);
      await page.locator("#router-auth-confirm").fill(ADMIN_PASS);
      await page.getByRole("button", { name: "Save Password & Continue" }).click();
      setupVerified = true;
    } else {
      await page.locator("#router-auth-password").fill(ADMIN_PASS);
      await page.getByRole("button", { name: "Sign In", exact: true }).click();
    }
    await dialog.waitFor({ state: "hidden", timeout: 15000 });
    await waitForDashboardReady(page);
  });

  const initialCookies = await page.context().cookies();
  const initialSessionCookie = initialCookies.find((c) => c.name === "linklan_session");
  assert(Boolean(initialSessionCookie), "Expected linklan_session cookie after initial auth");
  assert(
    initialSessionCookie.expires === -1,
    `Expected ephemeral session cookie (expires === -1) when Remember me is unchecked, got expires=${initialSessionCookie.expires}`,
  );

  assert(
    diagnostics.allowed401Count === 0,
    `Expected zero wasted 401 responses before auth with inline auth meta, got ${diagnostics.allowed401Count}`,
  );

  await diagnostics.withExpected401(async () => {
    await page.getByRole("button", { name: "Sign Out" }).click();
    const loginHeading = page.getByRole("heading", { name: "Sign In to LA7-5G" });
    await loginHeading.waitFor({ state: "visible", timeout: 10000 });
    const rememberSwitch = page.locator("#router-auth-remember");
    await rememberSwitch.waitFor({ state: "visible", timeout: 5000 });
    assert(
      (await rememberSwitch.getAttribute("aria-checked")) === "false",
      "Expected Remember me switch to reset to unchecked after sign out",
    );
    await rememberSwitch.click();
    assert(
      (await rememberSwitch.getAttribute("aria-checked")) === "true",
      "Expected Remember me switch to toggle on",
    );
    await page.locator("#router-auth-password").fill(ADMIN_PASS);
    await page.getByRole("button", { name: "Sign In" }).click();
    await loginHeading.waitFor({ state: "hidden", timeout: 15000 });
  });
  await waitForDashboardReady(page);

  const rememberedCookies = await page.context().cookies();
  const rememberedSessionCookie = rememberedCookies.find((c) => c.name === "linklan_session");
  assert(Boolean(rememberedSessionCookie), "Expected linklan_session cookie after remembered sign-in");
  const minExpectedExpiry = Math.floor(Date.now() / 1000) + 25 * 86_400;
  assert(
    rememberedSessionCookie.expires > minExpectedExpiry,
    `Expected persistent linklan_session cookie (>25d expiry), got expires=${rememberedSessionCookie.expires}`,
  );

  return {
    mode: "live",
    setupVerified,
    logoutLoginVerified: true,
    rememberMeVerified: true,
    allowed401Count: diagnostics.allowed401Count,
  };
}

export async function runVisualMatrix({
  browser,
  baseUrl,
  storageState,
  shotsDir,
  brainDir,
  diagnostics,
  shots,
  routes = ALL_ROUTES,
  parallel = true,
  requireMain = true,
  skipThemeAssert = false,
  extraHTTPHeaders,
  setupContext,
  setupPage,
  afterRoute,
  onRouteCheck,
  shotNameFn,
  captionFn,
  brainShotFilter,
}) {
  const runConfig = async (cfg) => {
    const cfgResults = [];
    const context = await browser.newContext({
      viewport: cfg.viewport,
      colorScheme: cfg.colorScheme,
      reducedMotion: "reduce",
      storageState: storageState ?? undefined,
      extraHTTPHeaders: extraHTTPHeaders ?? undefined,
    });
    if (setupContext) await setupContext(context, cfg);
    const page = await context.newPage();
    const pageState = setupPage ? await setupPage(page, cfg, context) : null;
    if (!setupPage && diagnostics) diagnostics.attachPage(page);

    try {
      const useSpaNav = !setupPage && !afterRoute && routes.length > 1;
      for (let i = 0; i < routes.length; i += 1) {
        const [routePath, slug] = routes[i];
        const label = `${cfg.name} ${routePath}`;
        const runOne = async () => {
          const url = buildAppUrl(baseUrl, routePath, { theme: cfg.theme });
          if (useSpaNav && i > 0) {
            await page.evaluate(
              ({ targetUrl, expectedPath }) => {
                window.history.pushState(null, "", targetUrl);
                window.dispatchEvent(new PopStateEvent("popstate"));
                return window.location.pathname === expectedPath;
              },
              { targetUrl: url, expectedPath: routePath },
            );
            await page.waitForFunction((expectedPath) => window.location.pathname === expectedPath, routePath, {
              timeout: 10000,
            });
            await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
          } else {
            await page.goto(url, { waitUntil: useSpaNav ? "domcontentloaded" : "load", timeout: 30000 });
          }
          await page.waitForSelector("#root *", { timeout: 20000 });
          if (requireMain) {
            await page.locator("main").waitFor({ state: "visible", timeout: 10000 });
            await page.locator('main [aria-busy="true"]').waitFor({ state: "hidden", timeout: 10000 }).catch(() => {});
          }

          if (!skipThemeAssert) {
            const isDarkApplied = await page.evaluate(() => document.documentElement.classList.contains("dark"));
            assert(
              cfg.theme === "dark" ? isDarkApplied : !isDarkApplied,
              `${label}: expected dark=${cfg.theme === "dark"}, got ${isDarkApplied}`,
            );
          }

          let detail = null;
          if (afterRoute) {
            detail = await afterRoute({ page, cfg, routePath, slug, label, pageState });
          }
          const metrics = await assertRenderedAndNoOverflow(page, label);
          await assertUiHygiene(page, label, { isMobile: cfg.vpName === "mobile" });
          const shotName = shotNameFn
            ? shotNameFn(cfg, routePath, slug)
            : KEY_SCREENSHOT_SLUGS.has(slug) &&
                (cfg.name === "desktop-light" || cfg.name === "desktop-dark" || slug === "dashboard" || slug === "internet-wan")
              ? `${cfg.name}-${slug}.png`
              : null;
          if (shotName) {
            const targetBrain = brainShotFilter ? (brainShotFilter(cfg, routePath, slug) ? brainDir : null) : brainDir;
            const caption = captionFn ? captionFn(cfg, routePath, slug) : `${cfg.name} ${slug} view`;
            await captureScreenshot(page, shotsDir, targetBrain, shotName, caption, shots);
          }
          cfgResults.push({ config: cfg.name, route: routePath, overflow: metrics.overflow, height: Math.round(metrics.height) });
          return detail ?? `textLen=${metrics.textLen}`;
        };
        if (onRouteCheck) await onRouteCheck(label, runOne);
        else await runOne();
      }
    } finally {
      await context.close();
    }
    return cfgResults;
  };

  if (parallel) {
    const groups = await Promise.all(MATRIX_CONFIGS.map(runConfig));
    return groups.flat();
  }
  const results = [];
  for (const cfg of MATRIX_CONFIGS) {
    results.push(...(await runConfig(cfg)));
  }
  return results;
}

export async function runDashboardJourney({ page, baseUrl, sim, shotsDir, brainDir, shots }) {
  await page.goto(buildAppUrl(baseUrl, "/"), { waitUntil: "domcontentloaded" });
  await waitForDashboardReady(page);

  await page.getByRole("button", { name: "RF Signal" }).click();
  await page.getByText(/RSRP\s+-?\d+\s+dBm/i).waitFor({ state: "visible", timeout: 5000 });
  await page.getByText(/SINR\s+-?\d+(\.\d+)?\s+dB/i).waitFor({ state: "visible", timeout: 5000 });
  await captureScreenshot(page, shotsDir, brainDir, "dashboard-rf-signal.png", "Dashboard RF signal chart view", shots);

  await cardTitle(page, /Battery & Thermal Health/i).waitFor({ state: "visible", timeout: 5000 });
  await page.getByText(/5G NR PA/i).waitFor({ state: "visible", timeout: 5000 });
  await page.getByRole("button", { name: /Battery & Thermals/i }).waitFor({ state: "visible", timeout: 5000 });

  if (sim.enabled) {
    const state = await sim.getState();
    const expectedCap = state?.sysfs?.capacity;
    if (typeof expectedCap === "number") {
      await page
        .locator('[data-slot="card"]', { hasText: /Battery & Thermal Health/i })
        .getByText(new RegExp(`\\b${expectedCap}%`))
        .waitFor({ state: "visible", timeout: 5000 });
    }
  }

  await navigateSpa(page, "Internet", /Bands & RF/i);
  await cardTitle(page, /Cellular Signal|RF & Radio Policy/i).waitFor({ state: "visible", timeout: 8000 });
  await navigateSpa(page, "Dashboard");
  await waitForDashboardReady(page);

  return { rfChartVerified: true };
}

export async function runChaosJourney({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Dashboard");
  await waitForDashboardReady(page);

  if (!sim.enabled) {
    await page.getByText(/\bLive\b/).first().waitFor({ state: "visible", timeout: 5000 });
    return { mode: "demo", liveBadgeVerified: true };
  }

  await sim.scenario("signal_loss");
  await pollUntil(
    async () => {
      const txt = await page.locator("main").innerText();
      return /Weak|No Service|Offline|IP: Disconnected|IP: Pending|-120 dBm/i.test(txt);
    },
    { timeoutMs: 12000, intervalMs: 300, label: "UI signal_loss degradation" },
  );
  await captureScreenshot(page, shotsDir, brainDir, "chaos-signal-loss.png", "Dashboard degraded on signal loss", shots);

  await sim.scenario("signal_restore");
  await pollUntil(
    async () => {
      const txt = await page.locator("main").innerText();
      return /Connected/i.test(txt) && !/Weak|No Service/i.test(txt);
    },
    { timeoutMs: 12000, intervalMs: 300, label: "UI signal_restore recovery" },
  );
  await captureScreenshot(page, shotsDir, brainDir, "chaos-signal-restore.png", "Dashboard recovered after signal restore", shots);

  return { mode: "live", signalLossVerified: true, signalRestoreVerified: true };
}
