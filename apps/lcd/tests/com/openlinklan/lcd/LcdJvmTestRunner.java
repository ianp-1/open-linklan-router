package com.openlinklan.lcd;

import javax.imageio.ImageIO;
import java.awt.image.BufferedImage;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

import static com.openlinklan.lcd.LcdTestSupport.assertQrEquals;
import static com.openlinklan.lcd.LcdTestSupport.assertTrue;

/**
 * Off-device JVM suite verifying 240x320 golden PNG snapshots from contracts/fixtures/sse/*.txt,
 * zxing QR decodability, OTP preference fallback, and button-only KeyStateMachine transitions.
 */
public final class LcdJvmTestRunner {
    private static final String SAMPLE_PASS = "linklan-test-psk";

    public static void main(String[] args) throws Exception {
        if (args.length < 3) {
            throw new IllegalArgumentException("usage: LcdJvmTestRunner <sseFixturesDir> <goldenDir> <outDir> [--update-golden]");
        }
        File sseDir = new File(args[0]);
        File goldenDir = new File(args[1]);
        File outDir = new File(args[2]);
        boolean updateGolden = args.length > 3 && "--update-golden".equals(args[3]);
        outDir.mkdirs();
        if (updateGolden) {
            goldenDir.mkdirs();
        }

        LcdState base = buildFixtureState(sseDir);
        List<Callable<Void>> tasks = new ArrayList<>();

        tasks.add(() -> { renderAndCheck("page1-signal.png", base.copy(), goldenDir, outDir, updateGolden); return null; });

        LcdState p1WifiFb = base.copy();
        String smsRaw = readUtf8(new File(sseDir, "sms-otp-and-ota.txt"));
        SseParser.applySseStreamText(smsRaw, p1WifiFb);
        p1WifiFb.otpOverlayActive = false;
        assertTrue("wifi".equals(p1WifiFb.activeWan) && p1WifiFb.wanFailoverActive
                        && "OpenLinklan_Hotel".equals(p1WifiFb.wifiWanSsid),
                "expected WiFi failover WanState from sms-otp-and-ota.txt");
        tasks.add(() -> { renderAndCheck("page1-wan-wifi-failover.png", p1WifiFb, goldenDir, outDir, updateGolden); return null; });

        LcdState p1Eth = base.copy();
        p1Eth.activeWan = "ethernet";
        p1Eth.wanFailoverActive = false;
        p1Eth.captivePortalActive = false;
        p1Eth.ethernetRole = "wan";
        p1Eth.wifiWanSsid = null;
        tasks.add(() -> { renderAndCheck("page1-wan-eth.png", p1Eth, goldenDir, outDir, updateGolden); return null; });

        LcdState p1Captive = base.copy();
        p1Captive.activeWan = "wifi";
        p1Captive.wanFailoverActive = true;
        p1Captive.captivePortalActive = true;
        p1Captive.wifiWanSsid = "HotelGuest_5G";
        tasks.add(() -> { renderAndCheck("page1-wan-captive.png", p1Captive, goldenDir, outDir, updateGolden); return null; });

        testWanJsonFixture(new File(sseDir.getParentFile(), "wan.json"));

        LcdState p2Wifi = base.copy();
        p2Wifi.pageIndex = 1;
        p2Wifi.wifiQrMode = LcdState.WIFI_MODE_JOIN_QR;
        tasks.add(() -> {
            BufferedImage wifiImg = renderAndCheck("page2-wifi-qr.png", p2Wifi, goldenDir, outDir, updateGolden);
            assertQrEquals(wifiImg, QrMatrix.formatWifiPayload(p2Wifi.wifiSsid, p2Wifi.wifiPassphrase, p2Wifi.wifiHidden));
            return null;
        });

        LcdState p2Web = base.copy();
        p2Web.pageIndex = 1;
        p2Web.wifiQrMode = LcdState.WIFI_MODE_WEB_QR;
        tasks.add(() -> {
            BufferedImage webImg = renderAndCheck("page2-web-qr.png", p2Web, goldenDir, outDir, updateGolden);
            assertQrEquals(webImg, p2Web.webConsoleUrl);
            return null;
        });

        LcdState p2Psk = base.copy();
        p2Psk.pageIndex = 1;
        p2Psk.wifiQrMode = LcdState.WIFI_MODE_PSK_REVEAL;
        p2Psk.pskRevealRemainingS = 15;
        tasks.add(() -> { renderAndCheck("page2-psk-reveal.png", p2Psk, goldenDir, outDir, updateGolden); return null; });

        LcdState p3 = base.copy();
        p3.pageIndex = 2;
        tasks.add(() -> { renderAndCheck("page3-power.png", p3, goldenDir, outDir, updateGolden); return null; });

        LcdState p3Desk50 = base.copy();
        p3Desk50.pageIndex = 2;
        p3Desk50.batteryPct = 50;
        p3Desk50.chargingState = "Capped";
        p3Desk50.chargingWatts = 0.0;
        p3Desk50.routerWatts = 6.4;
        p3Desk50.enableSc = true;
        p3Desk50.scTuisoc = 50;
        p3Desk50.deskPreset = "desk_50";
        p3Desk50.topUpActive = false;
        p3Desk50.pdReady = true;
        p3Desk50.configuredPowerProfile = "eco";
        p3Desk50.powerProfile = "eco";
        p3Desk50.thermalStage = "normal";
        tasks.add(() -> { renderAndCheck("page3-power-desk50.png", p3Desk50, goldenDir, outDir, updateGolden); return null; });

        LcdState p3TopUpThrottle = base.copy();
        p3TopUpThrottle.pageIndex = 2;
        p3TopUpThrottle.batteryPct = 74;
        p3TopUpThrottle.chargingState = "Charging";
        p3TopUpThrottle.chargingWatts = 2.4;
        p3TopUpThrottle.routerWatts = 9.2;
        p3TopUpThrottle.enableSc = false;
        p3TopUpThrottle.scTuisoc = 100;
        p3TopUpThrottle.deskPreset = "off";
        p3TopUpThrottle.topUpActive = true;
        p3TopUpThrottle.topUpRemainingS = 3240L;
        p3TopUpThrottle.underpoweredHub = true;
        p3TopUpThrottle.pdReady = false;
        p3TopUpThrottle.configuredPowerProfile = "performance";
        p3TopUpThrottle.powerProfile = "performance";
        p3TopUpThrottle.thermalStage = "stage2";
        p3TopUpThrottle.nrScgShed = true;
        p3TopUpThrottle.highestTempC = 76.4;
        p3TopUpThrottle.thermals.clear();
        p3TopUpThrottle.thermals.add(new LcdState.ThermalEntry("mtktsbtsnrpa", "5G NR PA", 76.4, "elevated"));
        p3TopUpThrottle.thermals.add(new LcdState.ThermalEntry("mtktscpu", "CPU", 71.2, "elevated"));
        p3TopUpThrottle.thermals.add(new LcdState.ThermalEntry("mtktsbtsmdpa", "Modem PA", 68.5, "elevated"));
        tasks.add(() -> { renderAndCheck("page3-power-topup-throttle.png", p3TopUpThrottle, goldenDir, outDir, updateGolden); return null; });

        LcdState p4 = base.copy();
        p4.pageIndex = 3;
        tasks.add(() -> { renderAndCheck("page4-network.png", p4, goldenDir, outDir, updateGolden); return null; });

        LcdState p5 = base.copy();
        p5.pageIndex = 4;
        p5.page5Cursor = LcdState.OPS_MODEM_RESET;
        tasks.add(() -> { renderAndCheck("page5-system.png", p5, goldenDir, outDir, updateGolden); return null; });

        LcdState otp = base.copy();
        SseParser.applySseStreamText(smsRaw, otp);
        assertTrue(otp.otpOverlayActive && "482910".equals(otp.otpCode), "expected OTP 482910 active from fixture");
        tasks.add(() -> { renderAndCheck("overlay-otp.png", otp, goldenDir, outDir, updateGolden); return null; });

        LcdState offline = base.copy();
        offline.linkState = LcdState.LINK_OFFLINE;
        offline.trialActive = false;
        offline.lastRollbackReason = "trial health timeout (60s)";
        offline.lastPanicSummary = null;
        tasks.add(() -> { renderAndCheck("offline-failsafe.png", offline, goldenDir, outDir, updateGolden); return null; });

        LcdState restarting = base.copy();
        restarting.linkState = LcdState.LINK_RESTARTING;
        restarting.trialActive = true;
        restarting.trialSecondsRemaining = 42;
        tasks.add(() -> { renderAndCheck("offline-restarting.png", restarting, goldenDir, outDir, updateGolden); return null; });

        LcdState p1Rf = base.copy();
        p1Rf.rfScore = 82;
        p1Rf.caBandwidthMhz = 160.0;
        p1Rf.rfAutoState = "monitoring";
        p1Rf.thermalThrottleActive = true;
        tasks.add(() -> { renderAndCheck("page1-rf-enhanced.png", p1Rf, goldenDir, outDir, updateGolden); return null; });

        LcdState sfSnap = base.copy();
        sfSnap.rfScore = 82;
        sfSnap.caBandwidthMhz = 160.0;
        sfSnap.servingPci = 101;
        sfSnap.signalFinder.start(120, -93.5, 9.0);
        double[] sfRsrps = {-92.0, -90.0, -87.5, -85.0, -82.0, -81.0, -82.5, -84.0, -83.0};
        double[] sfSinrs = {10.5, 12.0, 14.5, 17.0, 19.5, 21.0, 19.0, 17.5, 18.5};
        for (int i = 0; i < sfRsrps.length; i++) {
            sfSnap.signalFinder.recordSample(sfRsrps[i], sfSinrs[i]);
        }
        sfSnap.signalFinder.remainingS = 96;
        tasks.add(() -> { renderAndCheck("signal-finder.png", sfSnap, goldenDir, outDir, updateGolden); return null; });

        // Wave 3 golden PNGs: Page 1 Quota + Auto-SIM, Page 1 Cap Enforced,
        // Page 4 Network Tier 3 (WAN RTT/Degraded + VPN)
        LcdState p1Tier3 = base.copy();
        p1Tier3.autoSimEnabled = true;
        p1Tier3.autoSimActiveSlot = 1;
        p1Tier3.monthlyUsedMb = 82.0 * 1024.0;
        p1Tier3.monthlyLimitMb = 100.0 * 1024.0;
        tasks.add(() -> { renderAndCheck("page1-tier3-quota.png", p1Tier3, goldenDir, outDir, updateGolden); return null; });

        LcdState p1Cap = p1Tier3.copy();
        p1Cap.monthlyUsedMb = 100.0 * 1024.0;
        p1Cap.capEnforcedActive = true;
        tasks.add(() -> { renderAndCheck("page1-tier3-quota-cap.png", p1Cap, goldenDir, outDir, updateGolden); return null; });

        LcdState p4Tier3 = p1Tier3.copy();
        p4Tier3.pageIndex = LcdState.PAGE_NETWORK;
        p4Tier3.wanRollingRttMs = 340;
        p4Tier3.wanQualityDegraded = true;
        p4Tier3.wireguardConnected = true;
        p4Tier3.activeVpnCount = 1;
        tasks.add(() -> { renderAndCheck("page4-network-tier3.png", p4Tier3, goldenDir, outDir, updateGolden); return null; });

        tasks.add(() -> { testSpecialQrEscaping(); return null; });
        tasks.add(() -> { testOtpStoreAndKeyStateMachine(); return null; });
        tasks.add(() -> { testTransientOverlays(base.copy(), outDir); return null; });
        tasks.add(() -> { LcdRfSignalFinderTests.runAll(sseDir.getParentFile(), outDir); return null; });
        tasks.add(() -> { LcdPowerThermalTests.runAll(sseDir.getParentFile(), outDir); return null; });
        tasks.add(() -> { LcdTier3Tests.runAll(sseDir.getParentFile(), outDir); return null; });
        tasks.add(() -> { LcdRegressionTests.runAll(outDir); return null; });

        int threads = Math.min(8, Math.max(2, Runtime.getRuntime().availableProcessors()));
        ExecutorService pool = Executors.newFixedThreadPool(threads);
        try {
            List<Future<Void>> futs = pool.invokeAll(tasks);
            for (Future<Void> f : futs) {
                f.get();
            }
        } finally {
            pool.shutdownNow();
        }
        // Run after parallel tasks so loopback SSE thread assertions in LcdRegressionTests stay isolated.
        LcdControlsTests.runAll(sseDir.getParentFile(), outDir);
        System.out.println("PASS: 20 golden 240x320 PNGs + zxing QR + OtpStore + KeyStateMachine + Signal-Finder + Power/Thermal + Tier 3 + Controls + regression tests verified.");
    }

    private static void testWanJsonFixture(File wanJsonFile) throws Exception {
        LcdState s = new LcdState();
        s.activeWan = "cellular";
        s.wanFailoverActive = false;
        s.captivePortalActive = true;
        SseParser.applyWanJson(readUtf8(wanJsonFile), s);
        assertTrue("wifi".equals(s.activeWan), "wan.json active_wan must be wifi, got " + s.activeWan);
        assertTrue(s.wanFailoverActive, "wan.json failover_active must be true");
        assertTrue(!s.captivePortalActive, "wan.json captive_portal.state=clear must set false");
        assertTrue("OpenLinklan_Hotel".equals(s.wifiWanSsid), "wan.json wifi.connected_ssid mismatch: " + s.wifiWanSsid);
        assertTrue("wan".equals(s.ethernetRole) && !s.quietAp, "wan.json ethernet fields mismatch");
    }

    private static void testTransientOverlays(LcdState base, File outDir) throws Exception {
        LcdState noWan = base.copy();
        noWan.activeWan = "none";
        noWan.wanFailoverActive = false;
        noWan.captivePortalActive = false;
        renderOutOnly("transient-wan-none.png", noWan, outDir);

        LcdState hold = base.copy();
        hold.holdActive = true;
        hold.holdProgress = 0.65f;
        hold.dlMbps = 1240.5;
        hold.batteryPct = 12;
        renderOutOnly("transient-hold.png", hold, outDir);

        LcdState armed = base.copy();
        armed.pageIndex = 4;
        armed.page5Cursor = LcdState.OPS_REBOOT;
        armed.armedAction = LcdState.ARMED_REBOOT;
        armed.armedCountdownS = 2;
        renderOutOnly("transient-armed.png", armed, outDir);
    }

    private static void renderOutOnly(String name, LcdState state, File outDir) throws Exception {
        JvmSurface surf = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(surf, state);
        BufferedImage img = surf.getImage();
        assertTrue(img.getWidth() == 240 && img.getHeight() == 320, "expected 240x320 image for " + name);
        ImageIO.write(img, "PNG", new File(outDir, name));
    }

    private static LcdState buildFixtureState(File sseDir) throws Exception {
        LcdState s = new LcdState();
        s.simSlot = 1;
        s.wifiSsid = "LA7-5G-Field";
        s.wifiPassphrase = SAMPLE_PASS;
        s.wifiPassphraseMasked = "********";
        s.wifiBand = "5ghz";
        s.wifiChannel = 149;
        s.lanIp = "192.168.43.1";
        s.usbIp = "192.168.42.1";
        s.wanIp = "10.128.44.9";
        s.tailscaleConnected = true;
        s.tailscaleIp = "100.64.0.42";
        s.dohEnabled = true;
        s.dohPort = 5354;
        s.activeSlot = "a";
        s.version = "1.0.0";
        s.uptimeS = 5040;
        s.freeRamMb = 848;
        s.webConsoleUrl = "http://192.168.43.1:9090";

        String telRaw = readUtf8(new File(sseDir, "telemetry-and-heartbeat.txt"));
        SseParser.applySseStreamText(telRaw, s);
        String esimRaw = readUtf8(new File(sseDir, "esim-download-progress.txt"));
        SseParser.applySseStreamText(esimRaw, s);
        assertTrue(s.linkState == LcdState.LINK_LIVE, "expected LIVE after SSE fixtures");
        assertTrue("TestCarrier 5G".equals(s.carrierName), "expected carrier from fixture");
        assertTrue(s.thermals.size() >= 3, "expected thermal zones from Power fixture");
        return s;
    }

    private static BufferedImage renderAndCheck(
            String name, LcdState state, File goldenDir, File outDir, boolean updateGolden) throws Exception {
        JvmSurface surf = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(surf, state);
        BufferedImage img = surf.getImage();
        assertTrue(img.getWidth() == 240 && img.getHeight() == 320, "expected 240x320 image for " + name);

        ImageIO.write(img, "PNG", new File(outDir, name));

        File goldenFile = new File(goldenDir, name);
        if (updateGolden) {
            ImageIO.write(img, "PNG", goldenFile);
            return img;
        }
        assertTrue(goldenFile.isFile(), "missing golden PNG: " + goldenFile.getAbsolutePath());
        assertImagesMatch(name, ImageIO.read(goldenFile), img);
        return img;
    }

    private static void assertImagesMatch(String name, BufferedImage expected, BufferedImage actual) {
        assertTrue(expected.getWidth() == actual.getWidth() && expected.getHeight() == actual.getHeight(),
                name + " dimension mismatch");
        int w = expected.getWidth();
        int h = expected.getHeight();
        int diffPixels = 0;
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                int e = expected.getRGB(x, y);
                int a = actual.getRGB(x, y);
                if (e != a) {
                    int dr = Math.abs(((e >> 16) & 0xFF) - ((a >> 16) & 0xFF));
                    int dg = Math.abs(((e >> 8) & 0xFF) - ((a >> 8) & 0xFF));
                    int db = Math.abs((e & 0xFF) - (a & 0xFF));
                    if (dr > 12 || dg > 12 || db > 12) {
                        diffPixels++;
                    }
                }
            }
        }
        assertTrue(diffPixels <= 120, name + " differed from golden by " + diffPixels + " pixels");
    }

    private static void testSpecialQrEscaping() throws Exception {
        String payload = QrMatrix.formatWifiPayload("Cafe;Net:5G", "p@ss\\;1234", true);
        assertTrue("WIFI:T:WPA;S:Cafe\\;Net\\:5G;P:p@ss\\\\\\;1234;H:true;;".equals(payload),
                "unexpected Wi-Fi QR escaping: " + payload);
        LcdState st = new LcdState();
        st.pageIndex = 1;
        st.wifiSsid = "Cafe;Net:5G";
        st.wifiPassphrase = "p@ss\\;1234";
        st.wifiHidden = true;
        st.linkState = LcdState.LINK_LIVE;
        JvmSurface surf = new JvmSurface(240, 320);
        LcdRenderer.render(surf, st);
        assertQrEquals(surf.getImage(), payload);
    }

    private static void testOtpStoreAndKeyStateMachine() {
        LcdClient.OtpStore otpStore = LcdTestSupport.memoryOtpStore();
        assertTrue(otpStore.isEnabled(), "default OTP overlay must be enabled");
        otpStore.setEnabled(false);
        assertTrue(!otpStore.isEnabled(), "OtpStore setEnabled(false) failed");

        // Verify LcdSettings updates lcdStealth, otpOverlayEnabled, brightness, and screenTimeoutS cleanly.
        LcdState stealthCheck = new LcdState();
        SseParser.applyLcdSettingsJson("{\"otp_overlay_enabled\":true,\"stealth\":false,\"brightness\":102,\"screen_timeout_s\":60}", stealthCheck);
        assertTrue(stealthCheck.otpOverlayEnabled && !stealthCheck.lcdStealth
                        && stealthCheck.brightness == 102 && stealthCheck.screenTimeoutS == 60,
                "LcdSettings should update otpOverlayEnabled=true, lcdStealth=false, brightness=102, screenTimeoutS=60");
        SseParser.applyLcdSettingsJson("{\"otp_overlay_enabled\":false,\"stealth\":true,\"brightness\":80,\"screen_timeout_s\":30}", stealthCheck);
        assertTrue(!stealthCheck.otpOverlayEnabled && stealthCheck.lcdStealth
                        && stealthCheck.brightness == 80 && stealthCheck.screenTimeoutS == 30,
                "LcdSettings should update otpOverlayEnabled=false, lcdStealth=true, brightness=80, screenTimeoutS=30");

        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        RecordingActions actions = new RecordingActions();
        KeyStateMachine km = new KeyStateMachine(s, actions);

        // Wake on release when !interactive
        km.onCustomKey(24, "down", false, 100);
        km.onCustomKey(24, "up", false, 200);
        assertTrue(actions.wakes == 1, "expected wakeDisplay on !interactive 24 up");

        // Short press 25 (LA7-5G sole control button) cycles pages 0->1->2->3->4, Page 5 cursors, then wraps to 0
        for (int p = 0; p < 4; p++) {
            km.onCustomKey(25, "down", true, 1000 + p * 300);
            km.onCustomKey(25, "up", true, 1100 + p * 300);
            assertTrue(s.pageIndex == p + 1, "expected page " + (p + 1));
        }
        km.onCustomKey(25, "down", true, 3000);
        km.onCustomKey(25, "up", true, 3100);
        assertTrue(s.pageIndex == 4 && s.page5Cursor == LcdState.OPS_REBOOT, "expected cursor 1 (reboot) on page 5");

        // Advance through remaining Page 5 rows, wrap cleanly back to Page 1, then step back to Page 5 cursor 0 via key 24
        km.onCustomKey(25, "down", true, 3200);
        km.onCustomKey(25, "up", true, 3250);
        assertTrue(s.pageIndex == 4 && s.page5Cursor == LcdState.OPS_NEXT_PAGE, "expected cursor 2 (next page) on page 5");
        km.onCustomKey(25, "down", true, 3300);
        km.onCustomKey(25, "up", true, 3350);
        assertTrue(s.pageIndex == 0 && s.page5Cursor == LcdState.OPS_MODEM_RESET, "expected Page 5 wrap to Page 1");
        km.onCustomKey(24, "down", true, 3500);
        km.onCustomKey(24, "up", true, 3550);
        assertTrue(s.pageIndex == 4 && s.page5Cursor == LcdState.OPS_MODEM_RESET, "expected Vol+ from Page 1 to Page 5 cursor 0");

        // Hold 1.5s arms 2s countdown, then short press aborts
        km.onCustomKey(24, "down", true, 4000);
        km.tick(4750);
        assertTrue(s.holdActive && s.holdProgress >= 0.45f, "expected ~50% hold progress");
        km.onCustomKey(24, "up", true, 5600);
        assertTrue(s.armedAction == LcdState.ARMED_MODEM_RESET, "expected armed modem reset");
        km.onCustomKey(25, "down", true, 6200);
        km.onCustomKey(25, "up", true, 6250);
        assertTrue(s.armedAction == LcdState.ARMED_NONE && actions.modemResets == 0, "expected abort before 2s");

        // Arm again and let 2s elapse
        km.onCustomKey(24, "down", true, 7000);
        km.onCustomKey(24, "up", true, 8600);
        km.tick(10700);
        assertTrue(actions.modemResets == 1, "expected modem reset after 2s countdown");

        // OTP overlay early dismiss and 15s auto-dismiss
        s.otpOverlayActive = true;
        s.otpRemainingS = 15;
        km.onCustomKey(25, "down", true, 11000);
        km.onCustomKey(25, "up", true, 11100);
        assertTrue(!s.otpOverlayActive, "expected early OTP dismiss on short press");
    }

    private static String readUtf8(File f) throws Exception {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static final class RecordingActions implements KeyStateMachine.Actions {
        int wakes = 0;
        int modemResets = 0;

        @Override public void wakeDisplay() { wakes++; }
        @Override public void refreshTelemetry() {}
        @Override public void toggleSmartCharging(boolean nextEnableSc) {}
        @Override public void setDeskChargePreset(String deskPreset) {}
        @Override public void setTopUpEnabled(boolean enabled) {}
        @Override public void cycleThermalProfile(String nextProfile) {}
        @Override public void toggleTailscale(boolean nextEnable) {}
        @Override public void executeModemReset() { modemResets++; }
        @Override public void executeReboot() {}
        @Override public void retryConnect() {}
        @Override public void startSignalFinder(int durationS) {}
        @Override public void stopSignalFinder() {}
    }
}
