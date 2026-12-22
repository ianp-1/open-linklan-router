import { assert, captureScreenshot, cardTitle, navigateSpa } from "./harness.mjs";

const TEST_LPA = "LPA:1$smdp.sim-la7.local$TEST-MATCH-01";
const DENYLIST_AT = 'AT+EGMR=1,7,"123456789012345"';

async function runEsimFlow({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Internet", /Cellular & SIM/i);
  await cardTitle(page, /SIM Slot & (eSIM|eUICC)/i).waitFor({ state: "visible", timeout: 10000 });

  const initialCount = sim.enabled ? ((await sim.getState())?.rild?.euicc_profiles ?? []).length : 0;
  await page.locator("#esim-lpa-input").fill(TEST_LPA);
  await page.getByText(/SM-DP\+: smdp\.sim-la7\.local/i).waitFor({ state: "visible", timeout: 5000 });
  await page.getByRole("button", { name: "Download eSIM" }).click();

  if (sim.enabled) {
    await sim.waitForState(
      (st) => (st?.rild?.euicc_profiles ?? []).length > initialCount,
      "new eSIM profile installed in rild.euicc_profiles",
      20000,
    );
    await sim.waitForState(
      (st) => (st?.rild?.pending_notifications ?? []).filter((n) => !(n.acked_by_smdp === true || n.pending === false)).length === 0,
      "pending eSIM notifications flushed",
      10000,
    );
    await page.getByText(/Profile installed|Step 5\/5/i).waitFor({ state: "visible", timeout: 10000 });
    const receiptsToggle = page.getByRole("button", { name: /Carrier Sync Receipts/i });
    assert((await receiptsToggle.getAttribute("aria-expanded")) === "false", "Expected Carrier Sync Receipts collapsed by default");
    await receiptsToggle.click();
    const flushBtn = page.getByRole("button", { name: /Sync Now|Flush Notifications/i });
    await flushBtn.waitFor({ state: "visible", timeout: 10000 });
    if (await flushBtn.isEnabled().catch(() => false)) {
      await flushBtn.click();
      await page.getByText(/Flushed \d+ notifications/i).waitFor({ state: "visible", timeout: 10000 });
    } else {
      assert(await flushBtn.isDisabled(), "Expected notification sync button disabled at 0 pending");
      await page.getByText(/All carrier receipts are synced|No pending (carrier|eUICC) notifications/i).waitFor({ state: "visible", timeout: 10000 });
    }
  } else {
    await page.getByText(/Processing eSIM download on Slot 1/i).waitFor({ state: "visible", timeout: 5000 });
    await page.getByRole("button", { name: /Cancel (Download|Session \(ES10b\))/i }).click();
    const receiptsToggle = page.getByRole("button", { name: /Carrier Sync Receipts/i });
    assert((await receiptsToggle.getAttribute("aria-expanded")) === "false", "Expected Carrier Sync Receipts collapsed by default");
    await receiptsToggle.click();
    const flushBtn = page.getByRole("button", { name: /Sync Now|Flush Notifications/i });
    await flushBtn.waitFor({ state: "visible", timeout: 5000 });
    await flushBtn.click();
    await page.getByText(/Flushed \d+ notifications/i).waitFor({ state: "visible", timeout: 5000 });
  }
  await captureScreenshot(page, shotsDir, brainDir, "cellular-esim.png", "Cellular eSIM download and notifications", shots);
  return { esimVerified: true };
}

async function runBandsRfFlow({ page, demoMode, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Internet", /Bands & RF/i);
  await cardTitle(page, /Cellular Signal|RF & Radio Policy/i).waitFor({ state: "visible", timeout: 10000 });

  await page.locator("#nr-mode-select").selectOption("sa_only");
  await page.getByText(/5G NR mode set to/i).waitFor({ state: "visible", timeout: 8000 });
  if (sim.enabled) {
    await sim.waitForState((st) => st?.rild?.e5gopt === 3, "rild.e5gopt == 3", 8000);
  }

  await page.locator("#nr-mode-select").selectOption("sa_nsa");
  if (sim.enabled) {
    await sim.waitForState((st) => st?.rild?.e5gopt === 7, "rild.e5gopt == 7", 8000);
  }

  const sigOptDisclosure = page.getByRole("button", { name: /^Signal Optimization/i });
  await sigOptDisclosure.waitFor({ state: "visible", timeout: 8000 });
  assert((await sigOptDisclosure.getAttribute("aria-expanded")) === "false", "Expected Signal Optimization collapsed by default");

  const bandsDisclosure = page.getByRole("button", { name: /Cellular Band Selection/i });
  await bandsDisclosure.waitFor({ state: "visible", timeout: 8000 });
  assert((await bandsDisclosure.getAttribute("aria-expanded")) === "false", "Expected Cellular Band Selection collapsed by default");
  await bandsDisclosure.click();

  const b7Btn = page.getByRole("button", { name: /^B7(\s|$)/ });
  await b7Btn.waitFor({ state: "visible", timeout: 5000 });
  const before = await b7Btn.getAttribute("aria-pressed");
  await b7Btn.click();
  await page.getByRole("button", { name: "Apply Band Mask" }).click();
  await page.getByText(/Modem band mask applied/i).waitFor({ state: "visible", timeout: 8000 });
  if (sim.enabled) {
    const st = await sim.getState();
    assert(st?.rild?.epbseh, "Expected rild.epbseh in /_sim/state");
  }
  if (before === "true") {
    await b7Btn.click();
    await page.getByRole("button", { name: "Apply Band Mask" }).click();
  }

  await page.getByRole("button", { name: "Airplane Mode" }).click();
  await page.getByRole("button", { name: "Suspend Radio" }).click();
  await page.getByText(/Cellular radio suspended/i).waitFor({ state: "visible", timeout: 8000 });
  if (await page.getByRole("button", { name: "Resume Cellular Radio" }).isVisible().catch(() => false)) {
    await page.getByRole("button", { name: "Resume Cellular Radio" }).waitFor({ state: "visible", timeout: 8000 });
    await page.getByText("Airplane", { exact: true }).waitFor({ state: "visible", timeout: 5000 });
  }
  if (sim.enabled) {
    await sim.waitForState((st) => st?.rild?.cfun === 4 || st?.rild?.cfun === 0, "rild.cfun off (4 or 0)", 8000);
  }
  await captureScreenshot(page, shotsDir, brainDir, "cellular-airplane-on.png", "Airplane mode active on Bands and RF", shots);

  if (await page.getByRole("button", { name: "Resume Cellular Radio" }).isVisible().catch(() => false)) {
    await page.getByRole("button", { name: "Resume Cellular Radio" }).click();
    await page.getByRole("button", { name: "Resume Radio" }).click();
    await page.getByRole("button", { name: "Airplane Mode" }).waitFor({ state: "visible", timeout: 8000 });
    if (sim.enabled) {
      await sim.waitForState((st) => st?.rild?.cfun === 1, "rild.cfun == 1", 8000);
    }
  }

  return { nrModeVerified: true, bandMaskVerified: true, airplaneToggleVerified: true };
}

async function runSmsFlow({ page, agentUrl, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Internet", /^SMS$/i);
  await cardTitle(page, /Messages|Inbox Threads/i).waitFor({ state: "visible", timeout: 10000 });

  if (sim.enabled) {
    const otp = "482910";
    const stubToken = sim.readStubToken();
    await sim.scenario("sms_inject", {
      sender: "+15550199999",
      body: `Your LA7 verification code is ${otp}. Valid for 5 minutes.`,
      agent_url: agentUrl,
      ...(stubToken ? { stub_token: stubToken } : {}),
    });
    await page.getByText(new RegExp(`OTP ${otp}`)).first().waitFor({ state: "visible", timeout: 12000 });
    await sim.scenario("sms_inject", {
      sender: "+15550188888",
      body: "Unread test message",
      agent_url: agentUrl,
      ...(stubToken ? { stub_token: stubToken } : {}),
    });
    const unreadBtn = page.getByRole("button", { name: /\+15550188888/ }).first();
    await unreadBtn.waitFor({ state: "visible", timeout: 12000 });
    await unreadBtn.locator("span.bg-primary").waitFor({ state: "visible", timeout: 5000 });
    await unreadBtn.click();
    await unreadBtn.locator("span.bg-primary").waitFor({ state: "hidden", timeout: 5000 });
    await page.reload({ waitUntil: "domcontentloaded" });
    await cardTitle(page, /Messages|Inbox Threads/i).waitFor({ state: "visible", timeout: 10000 });
    const reloadedBtn = page.getByRole("button", { name: /\+15550188888/ }).first();
    await reloadedBtn.waitFor({ state: "visible", timeout: 10000 });
    assert(
      (await reloadedBtn.locator("span.bg-primary").count()) === 0,
      "Expected unread indicator on +15550188888 to stay cleared after reload",
    );
    await captureScreenshot(page, shotsDir, brainDir, "cellular-sms-otp.png", "Live injected OTP in SMS inbox", shots);
  } else {
    const firstRow = page.getByRole("button", { name: /\+15550148820/ }).first();
    await firstRow.waitFor({ state: "visible", timeout: 10000 });
    await firstRow.click();
    await firstRow.locator("span.bg-primary").waitFor({ state: "hidden", timeout: 5000 });
    await page.getByRole("button", { name: /Copy OTP/i }).first().click();
    await page.getByText(/OTP .* copied|Clipboard unavailable/i).waitFor({ state: "visible", timeout: 5000 });
    await page.reload({ waitUntil: "domcontentloaded" });
    await cardTitle(page, /Messages|Inbox Threads/i).waitFor({ state: "visible", timeout: 10000 });
    const demoRow = page.getByRole("button", { name: /\+15550148820/ }).first();
    await demoRow.waitFor({ state: "visible", timeout: 10000 });
    assert(
      (await demoRow.locator("span.bg-primary").count()) === 0,
      "Expected demo unread indicator on +15550148820 to stay cleared after reload",
    );
  }

  return { smsVerified: true };
}

async function runAtConsoleFlow({ page, sim, diagnostics, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Internet", /AT Console/i);
  await cardTitle(page, /Direct rild-atci Console/i).waitFor({ state: "visible", timeout: 10000 });

  const atInput = page.getByLabel("AT command");
  await atInput.fill("AT+CGMI");
  await page.getByRole("button", { name: "Execute AT" }).click();
  await page.locator("pre").first().waitFor({ state: "visible", timeout: 8000 });
  const transcriptText = await page.locator("main").innerText();
  assert(transcriptText.includes("AT+CGMI"), "AT+CGMI missing from Command Transcript");
  if (sim.enabled) {
    assert(/\bOK\b/.test(transcriptText), `Expected AT+CGMI to return OK, got: ${transcriptText.slice(0, 300)}`);
  }

  const hitsBefore = sim.enabled ? ((await sim.getState())?.rild?.denylist_hits ?? []).length : 0;
  await atInput.fill(DENYLIST_AT);
  await page.getByText(/Denylist match:/i).waitFor({ state: "visible", timeout: 5000 });
  await page.getByRole("button", { name: "Execute AT" }).click();
  await page.getByRole("heading", { name: /Denylisted AT Command Detected|Send Denylisted AT Command/i }).waitFor({ state: "visible", timeout: 5000 });

  await diagnostics.withDenylist403(async () => {
    await page.getByRole("button", { name: /Send Anyway|Send Command/i }).click();
    await page.getByText(/blocked_by_denylist|Blocked by Denylist|Request failed \(403\)/i).waitFor({ state: "visible", timeout: 8000 });
  });
  if (sim.enabled) {
    assert(diagnostics.allowed403Count >= 1, "Expected intentional HTTP 403 on AT denylist dispatch");
    const hitsAfter = ((await sim.getState())?.rild?.denylist_hits ?? []).length;
    assert(hitsAfter === hitsBefore, `Expected rild.denylist_hits to stay ${hitsBefore}, got ${hitsAfter}`);
  }
  await captureScreenshot(page, shotsDir, brainDir, "cellular-at-denylist.png", "AT console denylist guard verification", shots);

  return { atConsoleVerified: true };
}

export async function runCellularJourneys(ctx) {
  const esim = await runEsimFlow(ctx);
  const bandsRf = await runBandsRfFlow(ctx);
  const sms = await runSmsFlow(ctx);
  const atConsole = await runAtConsoleFlow(ctx);
  return { ...esim, ...bandsRf, ...sms, ...atConsole };
}
