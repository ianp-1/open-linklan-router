import { assert, ensureSwitch, captureScreenshot, cardTitle, navigateSpa, pollUntil } from "./harness.mjs";
import { extractSettingValue, hasIp6tablesForwardDrop } from "./sim-control.mjs";

export async function runClientsJourneys({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Network", /^Clients$/i);
  await cardTitle(page, "Connected Clients").waitFor({ state: "visible", timeout: 10000 });

  if (sim.enabled) {
    const joinMac = "02:00:00:00:00:77";
    const joinIp = "192.168.43.77";
    const joinHost = "E2E-Test-Laptop";
    await sim.scenario("client_join", { mac: joinMac, ip: joinIp, hostname: joinHost });
    await page.getByText(new RegExp(`${joinHost}|${joinIp}`)).first().waitFor({ state: "visible", timeout: 12000 });
    const joinedRowBtn = page.getByRole("button", { name: new RegExp(joinIp.replaceAll(".", "\\.")) }).first();
    await pollUntil(
      async () => /RSSI\s+-\d+\s*dBm/.test(await joinedRowBtn.innerText()),
      { timeoutMs: 8000, intervalMs: 250, label: "joined Wi-Fi client RSSI displayed" },
    );
    await captureScreenshot(page, shotsDir, brainDir, "clients-joined.png", "Live client join via scenario API", shots);

    await sim.scenario("client_leave", { mac: joinMac });
    await pollUntil(
      async () => {
        const txt = await page.locator("main").innerText();
        return !txt.includes(joinIp) && !txt.includes(joinHost);
      },
      { timeoutMs: 12000, intervalMs: 300, label: "client_leave removed from UI" },
    );
  } else {
    const usbRow = page.getByRole("button", { name: /Field-Workstation-USB/i });
    await usbRow.click();
    await cardTitle(page, "Client Detail").waitFor({ state: "visible", timeout: 5000 });
    await page.getByLabel("Filter connected clients").fill("iPhone");
    await page.getByText("Test-iPhone-18-Pro").first().waitFor({ state: "visible", timeout: 5000 });
    await page.getByLabel("Filter connected clients").fill("");
  }

  await navigateSpa(page, "Network", /^Topology$/i);
  await cardTitle(page, "End-to-End Link Topology").waitFor({ state: "visible", timeout: 10000 });
  await cardTitle(page, /Wi-Fi SoftAP \(ap0\)/i).waitFor({ state: "visible", timeout: 5000 });
  await cardTitle(page, /USB-C RNDIS \(rndis0\)/i).waitFor({ state: "visible", timeout: 5000 });

  await navigateSpa(page, "Network", /Wi-Fi AP/i);
  await cardTitle(page, /Wi-Fi Access Point/i).waitFor({ state: "visible", timeout: 10000 });
  await pollUntil(
    async () => (await page.locator("#softap-ssid").inputValue()).length > 0,
    { timeoutMs: 8000, intervalMs: 100, label: "softap-ssid hydrated" },
  );

  const enabledSwitch = page.locator("#softap-enabled");
  const prevEnabled = (await enabledSwitch.getAttribute("aria-checked")) === "true";
  const prevSsid = await page.locator("#softap-ssid").inputValue();
  if (!prevEnabled) {
    await enabledSwitch.click();
  }
  await page.locator("#softap-ssid").fill("OpenLinklan_E2E");
  await page.locator("#softap-band").selectOption("2.4ghz");
  await page.getByRole("button", { name: "Apply Wi-Fi Settings" }).click();
  await page.getByRole("heading", { name: /Apply Wi-Fi SoftAP Changes/i }).waitFor({ state: "visible", timeout: 5000 });
  await page.getByRole("button", { name: "Apply Wi-Fi Settings" }).last().click();
  await page.getByText(/Wi-Fi SoftAP configuration updated/i).waitFor({ state: "visible", timeout: 10000 });
  await page.getByRole("img", { name: /Wi-Fi QR code for OpenLinklan_E2E/i }).waitFor({ state: "visible", timeout: 5000 });

  if (sim.enabled) {
    await sim.waitForState(
      (st) => JSON.stringify(st?.shims?.softap ?? {}).includes("OpenLinklan_E2E"),
      "shims.softap updated with OpenLinklan_E2E",
      8000,
    );
  }
  await captureScreenshot(page, shotsDir, brainDir, "clients-wifi-ap.png", "Wi-Fi SoftAP updated with QR code", shots);

  if (prevSsid && prevSsid !== "OpenLinklan_E2E") {
    if (!prevEnabled && (await enabledSwitch.getAttribute("aria-checked")) === "true") {
      await enabledSwitch.click();
    }
    await page.locator("#softap-ssid").fill(prevSsid);
    await page.locator("#softap-band").selectOption("5ghz");
    await page.getByRole("button", { name: "Apply Wi-Fi Settings" }).click();
    await page.getByRole("button", { name: "Apply Wi-Fi Settings" }).last().click();
    await page.getByText(/Wi-Fi SoftAP configuration updated/i).waitFor({ state: "visible", timeout: 10000 });
  }

  return { connectedVerified: true, topologyVerified: true, softApVerified: true };
}

export async function runServicesJourneys({ page, sim, shotsDir, brainDir, shots }) {
  await navigateSpa(page, "Internet", /Multi-WAN/i);
  await cardTitle(page, "Wi-Fi Repeater").waitFor({ state: "visible", timeout: 10000 });
  await cardTitle(page, "Failover Policy").waitFor({ state: "visible", timeout: 5000 });
  await cardTitle(page, /Ethernet & USB Tethering/i).waitFor({ state: "visible", timeout: 5000 });

  await page.getByRole("button", { name: /Scan Networks/i }).click();
  await page.getByText(/Found \d+ nearby Wi-Fi network/i).waitFor({ state: "visible", timeout: 15000 });

  const moveWifiUp = page.getByRole("button", { name: "Move Wi-Fi Repeater up" });
  const moveWifiDown = page.getByRole("button", { name: "Move Wi-Fi Repeater down" });
  if (await moveWifiUp.isEnabled()) {
    await moveWifiUp.click();
    await page.getByRole("button", { name: "Save Policy" }).click();
    await page.getByText(/WAN failover policy saved/i).waitFor({ state: "visible", timeout: 10000 });
    await moveWifiDown.click();
    await page.getByRole("button", { name: "Save Policy" }).click();
    await page.getByText(/WAN failover policy saved/i).waitFor({ state: "visible", timeout: 10000 });
  }

  await page.locator("label", { hasText: /^LAN Out$/ }).click();
  await page.getByText(/Ethernet set to LAN Out|Ethernet settings updated\. Local Wi-Fi turned off/i).waitFor({ state: "visible", timeout: 10000 });
  await page.locator("label", { hasText: /^WAN In$/ }).click();
  await page.getByText(/Ethernet set to WAN In|Ethernet settings updated\. Local Wi-Fi turned off/i).waitFor({ state: "visible", timeout: 10000 });

  const quietApSwitch = page.getByRole("switch", { name: /Quiet AP/i });
  if ((await quietApSwitch.getAttribute("aria-checked")) === "true") {
    await quietApSwitch.click();
    await pollUntil(
      async () => (await quietApSwitch.getAttribute("aria-checked")) === "false",
      { timeoutMs: 8000, intervalMs: 100, label: "Quiet AP toggled off before confirm dialog check" },
    );
  }
  await quietApSwitch.click();
  await page.getByRole("alertdialog").waitFor({ state: "visible", timeout: 5000 });
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("alertdialog").waitFor({ state: "hidden", timeout: 5000 });
  await captureScreenshot(page, shotsDir, brainDir, "services-wan.png", "Multi-WAN Internet control panel", shots);

  await navigateSpa(page, "Services", /^VPN$/i);
  await cardTitle(page, "Account & Routing").waitFor({ state: "visible", timeout: 10000 });
  await cardTitle(page, "Network Devices").waitFor({ state: "visible", timeout: 5000 });

  const wgDisclosure = page.getByRole("button", { name: /Configure WireGuard Tunnel/i });
  await wgDisclosure.waitFor({ state: "visible", timeout: 5000 });
  assert((await wgDisclosure.getAttribute("aria-expanded")) === "false", "Expected Configure WireGuard Tunnel collapsed by default");

  await ensureSwitch(page.getByRole("switch", { name: /Auto-Start on Boot/i }), true);
  await ensureSwitch(page.getByRole("switch", { name: "IPv6 Leak Protection" }), true);
  await page.getByRole("button", { name: "Save Settings" }).click();
  await page.getByText(/Tailscale configuration saved/i).waitFor({ state: "visible", timeout: 20000 });

  if (sim.enabled) {
    await sim.waitForState((st) => {
      const offload = String(extractSettingValue(st?.shims, "tether_offload_disabled") ?? "").trim();
      return offload === "1" && hasIp6tablesForwardDrop(st?.shims);
    }, "tether_offload_disabled=1 and ip6tables FORWARD DROP", 10000);
  }
  await captureScreenshot(page, shotsDir, brainDir, "services-tailscale.png", "Tailscale and IPv6 leak protection", shots);

  await navigateSpa(page, "Services", /DNS & Firewall/i);
  await cardTitle(page, /DNS-over-HTTPS/i).waitFor({ state: "visible", timeout: 10000 });

  await ensureSwitch(page.getByRole("switch", { name: "Enable Local DoH Proxy" }), true);
  await page.locator("#doh-provider").selectOption("quad9");
  await page.getByRole("button", { name: "Save DoH Config" }).click();
  await page.getByText(/DoH resolver settings saved/i).waitFor({ state: "visible", timeout: 10000 });

  await navigateSpa(page, "Network", /Traffic & QoS/i);
  await cardTitle(page, "Cellular Data Quotas").waitFor({ state: "visible", timeout: 10000 });
  await cardTitle(page, "Network Interface Counters").waitFor({ state: "visible", timeout: 5000 });
  const tableText = await page.locator("table").innerText();
  assert(tableText.includes("ccmni1"), "Expected ccmni1 in Traffic table");

  return { wanVerified: true, tailscaleVerified: true, dohVerified: true, trafficVerified: true };
}
