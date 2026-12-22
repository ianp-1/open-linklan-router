package com.openlinklan.lcd;

import org.json.JSONArray;
import org.json.JSONObject;

import javax.imageio.ImageIO;
import java.awt.image.BufferedImage;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;
import static com.openlinklan.lcd.LcdTestSupport.decodeQr;

/**
 * Live LCD E2E runner driving real LcdClient (SSE + REST + lcd.token), OtpStore,
 * KeyStateMachine, LcdRenderer, and zxing QR verification against live apps/api + sim-la7.
 */
public final class LcdLiveSimRunner {
    private static final long TIMEOUT_MS = 15000L;

    private final String agentUrl;
    private final String controlUrl;
    private final File dataDir;
    private final File outDir;
    private final String lcdToken;
    private final String stubToken;

    private final LcdState state = new LcdState();
    private final Object syncLock = new Object();
    private final LcdClient.OtpStore otpStore = LcdTestSupport.memoryOtpStore();
    private final LcdClient client;
    private final KeyStateMachine keyMachine;
    private final List<String> screenshots = new ArrayList<>();
    private long simNowMs = 1000L;

    private LcdLiveSimRunner(String agentUrl, String controlUrl, File dataDir, File outDir) throws Exception {
        this.agentUrl = stripTrailingSlash(agentUrl);
        this.controlUrl = stripTrailingSlash(controlUrl);
        this.dataDir = dataDir;
        this.outDir = outDir;
        this.outDir.mkdirs();

        this.lcdToken = SimHttpHelper.readUtf8IfExists(new File(dataDir, "lcd.token"));
        assertTrue(!this.lcdToken.isEmpty(), "Missing or empty lcd.token in " + dataDir.getAbsolutePath());
        this.stubToken = SimHttpHelper.readUtf8IfExists(new File(dataDir, "stub.token"));

        LcdClient.Listener listener = () -> {
            synchronized (syncLock) {
                syncLock.notifyAll();
            }
        };
        this.client = new LcdClient(state, otpStore, listener, this.agentUrl, this.dataDir);
        this.keyMachine = new KeyStateMachine(state, new LiveActions(this.client));
    }

    public static void main(String[] args) throws Exception {
        String url = null, controlUrl = null, dataDir = null, outDir = null;
        for (int i = 0; i < args.length; i++) {
            if ("--url".equals(args[i]) && i + 1 < args.length) url = args[++i];
            else if ("--control-url".equals(args[i]) && i + 1 < args.length) controlUrl = args[++i];
            else if ("--data-dir".equals(args[i]) && i + 1 < args.length) dataDir = args[++i];
            else if ("--out".equals(args[i]) && i + 1 < args.length) outDir = args[++i];
        }
        if (url == null || controlUrl == null || dataDir == null || outDir == null) {
            throw new IllegalArgumentException(
                    "usage: LcdLiveSimRunner --url <agent_url> --control-url <sim_ctrl_url> --data-dir <data_dir> --out <out_dir>");
        }
        new LcdLiveSimRunner(url, controlUrl, new File(dataDir), new File(outDir)).run();
    }

    private void run() throws Exception {
        try {
            client.startSse();
            client.refreshAllAsync();
            waitUntil("live SSE hydration", TIMEOUT_MS, () ->
                    state.linkState == LcdState.LINK_LIVE
                            && !state.thermals.isEmpty()
                            && state.wifiSsid != null && !state.wifiSsid.isEmpty()
                            && state.webConsoleUrl != null && !state.webConsoleUrl.isEmpty());

            // Page 1: Signal
            assertTrue(state.pageIndex == 0, "Expected initial page 0");
            renderPng("page1-signal.png", state);

            // Page 2: Wi-Fi QR, Web QR, PSK Reveal + zxing payload assertions
            shortPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.pageIndex == 1 && state.wifiQrMode == LcdState.WIFI_MODE_JOIN_QR, "Expected Page 2 Join QR");
            verifyLiveWifiQr(renderPng("page2-wifi-qr.png", state));

            longPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.wifiQrMode == LcdState.WIFI_MODE_WEB_QR, "Expected Page 2 Web QR");
            verifyLiveWebQr(renderPng("page2-web-qr.png", state));

            longPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL, "Expected Page 2 PSK Reveal");
            renderPng("page2-psk-reveal.png", state);

            longPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.wifiQrMode == LcdState.WIFI_MODE_JOIN_QR, "Expected Page 2 wrap to Join QR");

            // Page 3: Power & Smart Charging mutation
            shortPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.pageIndex == 2, "Expected Page 3 Power");
            renderPng("page3-power.png", state);
            boolean scToggled = verifySmartChargingToggle();

            // Page 4: Network & Tailscale mutation
            shortPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.pageIndex == 3, "Expected Page 4 Network");
            renderPng("page4-network.png", state);
            boolean tsToggled = verifyTailscaleToggle();

            // Page 5: System quick ops + Vol+/Vol- check
            shortPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.pageIndex == 4 && state.page5Cursor == LcdState.OPS_MODEM_RESET, "Expected Page 5 cursor 0");
            renderPng("page5-system.png", state);

            shortPress(KeyStateMachine.KEY_VOL_UP);
            assertTrue(state.pageIndex == 3, "Expected Vol+ to step back to Page 4");
            shortPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.pageIndex == 4, "Expected Vol- to return to Page 5");

            // Cycle Page 5 cursors and wrap cleanly back to Page 1
            for (int i = 0; i < LcdState.OPS_COUNT; i++) {
                shortPress(KeyStateMachine.KEY_VOL_DN);
            }
            assertTrue(state.pageIndex == 0, "Expected wrap from Page 5 to Page 1");

            // SMS OTP injection + live SmsReceived SSE
            String otpCode = "482910";
            triggerAndVerifyOtp(otpCode);

            // Thermal spike + restore
            shortPress(KeyStateMachine.KEY_VOL_DN);
            shortPress(KeyStateMachine.KEY_VOL_DN);
            assertTrue(state.pageIndex == 2, "Expected Page 3 for thermal spike check");
            double[] thermalStats = triggerAndVerifyThermalSpike();

            // Offline Restarting & Failsafe screens
            client.stopSse();
            verifyOfflineRenders();

            writeReport(otpCode, scToggled, tsToggled, thermalStats);
            System.out.println("PASS: LcdLiveSimRunner verified " + screenshots.size()
                    + " 240x320 PNGs, live SSE, QR decode, mutations, OTP " + otpCode
                    + ", thermal spike (" + thermalStats[1] + "C), and offline renders.");
        } finally {
            client.stopSse();
        }
    }

    private void verifyLiveWifiQr(BufferedImage wifiQr) throws Exception {
        JSONObject softap = SseParser.parseObject(SimHttpHelper.httpGet(agentUrl + "/api/wifi/softap", lcdToken));
        assertTrue(softap != null, "Invalid /api/wifi/softap response");
        String ssid = SseParser.str(softap, "ssid", "");
        String pass = SseParser.str(softap, "passphrase", "");
        boolean hidden = SseParser.boolVal(softap, "hidden", false);
        assertTrue(!ssid.isEmpty(), "Live SoftAP SSID must not be empty");
        String expected = QrMatrix.formatWifiPayload(ssid, pass, hidden);
        String decoded = decodeQr(wifiQr);
        assertTrue(expected.equals(decoded), "Wi-Fi QR mismatch: expected=" + expected + " decoded=" + decoded);
    }

    private void verifyLiveWebQr(BufferedImage webQr) throws Exception {
        JSONObject status = SseParser.parseObject(SimHttpHelper.httpGet(agentUrl + "/api/status", lcdToken));
        assertTrue(status != null, "Invalid /api/status response");
        String expectedUrl = SseParser.str(status, "web_console_url", "");
        if (expectedUrl.isEmpty()) {
            expectedUrl = LcdState.formatWebConsoleUrl(
                    SseParser.str(status, "lan_ip", ""),
                    SseParser.intVal(status, "agent_port", LcdState.DEFAULT_AGENT_PORT));
        }
        String decoded = decodeQr(webQr);
        assertTrue(expectedUrl.equals(decoded), "Web QR mismatch: expected=" + expectedUrl + " decoded=" + decoded);
    }

    private boolean verifySmartChargingToggle() throws Exception {
        final LcdState snap0 = snapshotState();
        final boolean initial = snap0.enableSc;
        final String initialPreset = snap0.getEffectiveDeskPreset();

        if (!initial) {
            // Cycle off -> desk_50 -> desk_60 -> daily_80 -> top_up -> restore off
            longPress(KeyStateMachine.KEY_VOL_DN);
            waitUntil("Desk 50% cap", TIMEOUT_MS, () -> state.enableSc && state.scTuisoc == 50);
            assertTrue(SimHttpHelper.readSimSmartCharging(SimHttpHelper.getSimState(controlUrl)),
                    "/_sim/state sysfs.enable_sc did not mutate to true for desk_50");
            JSONObject apiChg = SseParser.parseObject(SimHttpHelper.httpGet(agentUrl + "/api/power/charging", lcdToken));
            assertTrue(SseParser.boolVal(apiChg, "enable_sc", false) && SseParser.intVal(apiChg, "sc_tuisoc", 0) == 50,
                    "/api/power/charging did not mutate to desk_50");

            longPress(KeyStateMachine.KEY_VOL_DN);
            waitUntil("Desk 60% cap", TIMEOUT_MS, () -> state.enableSc && state.scTuisoc == 60);

            longPress(KeyStateMachine.KEY_VOL_DN);
            waitUntil("Daily 80% cap", TIMEOUT_MS, () -> state.enableSc && state.scTuisoc == 80);

            longPress(KeyStateMachine.KEY_VOL_DN);
            waitUntil("Top-Up 100%", TIMEOUT_MS, () -> !state.enableSc && state.topUpActive);
            assertTrue(!SimHttpHelper.readSimSmartCharging(SimHttpHelper.getSimState(controlUrl)),
                    "/_sim/state sysfs.enable_sc did not mutate to false during Top-Up 100%");

            assertTrue(client.putDeskPresetSync("off"), "failed to restore desk_preset=off after cycle");
            waitUntil("Smart Charging restore to false", TIMEOUT_MS, () -> !state.enableSc && !state.topUpActive);
            assertTrue(!SimHttpHelper.readSimSmartCharging(SimHttpHelper.getSimState(controlUrl)),
                    "/_sim/state sysfs.enable_sc did not restore to false");
        } else {
            // Cycle from active preset until top_up (enable_sc=false), then back to desk_50, then restore initial
            int guard = 0;
            while (snapshotState().enableSc && guard++ < 4) {
                longPress(KeyStateMachine.KEY_VOL_DN);
                Thread.sleep(200L);
            }
            waitUntil("Top-Up 100% disable smart charging", TIMEOUT_MS, () -> !state.enableSc && state.topUpActive);
            assertTrue(!SimHttpHelper.readSimSmartCharging(SimHttpHelper.getSimState(controlUrl)),
                    "/_sim/state sysfs.enable_sc did not mutate to false");
            longPress(KeyStateMachine.KEY_VOL_DN);
            waitUntil("Desk 50% restore smart charging", TIMEOUT_MS, () -> state.enableSc && state.scTuisoc == 50);
            String restorePreset = "custom".equals(initialPreset) ? "daily_80" : initialPreset;
            client.putDeskPresetSync(restorePreset);
            waitUntil("Smart Charging restore to initial", TIMEOUT_MS, () -> state.enableSc == initial);
            assertTrue(SimHttpHelper.readSimSmartCharging(SimHttpHelper.getSimState(controlUrl)) == initial,
                    "/_sim/state sysfs.enable_sc did not restore to " + initial);
        }
        return true;
    }

    private boolean verifyTailscaleToggle() throws Exception {
        final boolean initial = snapshotState().tailscaleConnected;
        final boolean target = !initial;
        longPress(KeyStateMachine.KEY_VOL_DN);
        waitUntil("Tailscale toggle to " + target, TIMEOUT_MS, () -> state.tailscaleConnected == target);
        assertTrue(SimHttpHelper.matchesSimTailscale(SimHttpHelper.getSimState(controlUrl), target),
                "/_sim/state shims.tailscale did not mutate to " + target);
        JSONObject apiStatus = SseParser.parseObject(SimHttpHelper.httpGet(agentUrl + "/api/status", lcdToken));
        assertTrue(SseParser.boolVal(apiStatus, "tailscale_connected", !target) == target,
                "/api/status tailscale_connected did not mutate to " + target);

        longPress(KeyStateMachine.KEY_VOL_DN);
        waitUntil("Tailscale restore to " + initial, TIMEOUT_MS, () -> state.tailscaleConnected == initial);
        assertTrue(SimHttpHelper.matchesSimTailscale(SimHttpHelper.getSimState(controlUrl), initial),
                "/_sim/state shims.tailscale did not restore to " + initial);
        return true;
    }

    private void triggerAndVerifyOtp(String otpCode) throws Exception {
        synchronized (syncLock) {
            state.otpOverlayActive = false;
            state.otpCode = "";
        }
        JSONObject req = new JSONObject()
                .put("action", "sms_inject")
                .put("sender", "+15550148820")
                .put("body", "Your open-linklan verification code is " + otpCode + ". Expires in 10 min.")
                .put("agent_url", agentUrl)
                .put("data_dir", dataDir.getAbsolutePath());
        if (!stubToken.isEmpty()) {
            req.put("stub_token", stubToken);
        }
        SimHttpHelper.postScenario(controlUrl, req.toString());

        waitUntil("SmsReceived OTP " + otpCode, TIMEOUT_MS,
                () -> state.otpOverlayActive && otpCode.equals(state.otpCode));
        assertTrue(otpStore.isEnabled(), "OtpStore must be enabled for OTP capture");
        renderPng("overlay-otp.png", state);
        shortPress(KeyStateMachine.KEY_VOL_DN);
        assertTrue(!snapshotState().otpOverlayActive, "Expected short press to dismiss OTP overlay");
    }

    private double[] triggerAndVerifyThermalSpike() throws Exception {
        final double baseline = snapshotState().highestTempC;
        SimHttpHelper.postScenario(controlUrl, "{\"action\":\"thermal_spike\"}");
        waitUntil("thermal_spike SSE >= 80.0C", TIMEOUT_MS,
                () -> state.highestTempC >= 80.0 && state.highestTempC > baseline);
        double spikePeak = snapshotState().highestTempC;
        renderPng("page3-power-thermal-spike.png", state);

        SimHttpHelper.postScenario(controlUrl, "{\"action\":\"thermal_normal\"}");
        waitUntil("thermal_normal SSE < 75.0C", TIMEOUT_MS, () -> state.highestTempC < 75.0);
        return new double[]{baseline, spikePeak, snapshotState().highestTempC};
    }

    private void verifyOfflineRenders() throws Exception {
        String deadUrl = "http://127.0.0.1:" + SimHttpHelper.findUnusedLoopbackPort();
        File tmpDir = new File(outDir, ".offline-tmp-data");
        File stateDir = new File(tmpDir, "state");
        stateDir.mkdirs();
        try {
            Files.write(new File(tmpDir, "lcd.token").toPath(), lcdToken.getBytes(StandardCharsets.UTF_8));
            Files.write(new File(stateDir, "trial_slot").toPath(), "b\n".getBytes(StandardCharsets.UTF_8));
            Files.write(new File(stateDir, "last_rollback_reason").toPath(),
                    "trial health timeout (60s)\n".getBytes(StandardCharsets.UTF_8));

            LcdState liveSnap = snapshotState();
            LcdState restartState = new LcdState();
            restartState.version = liveSnap.version;
            restartState.activeSlot = liveSnap.activeSlot;
            restartState.trialSecondsRemaining = 42;
            runOfflineProbe(restartState, deadUrl, tmpDir,
                    () -> restartState.linkState == LcdState.LINK_RESTARTING && restartState.trialActive);
            renderPng("offline-restarting.png", restartState);

            new File(stateDir, "trial_slot").delete();
            LcdState failsafeState = new LcdState();
            failsafeState.version = liveSnap.version;
            failsafeState.activeSlot = liveSnap.activeSlot;
            runOfflineProbe(failsafeState, deadUrl, tmpDir,
                    () -> failsafeState.linkState == LcdState.LINK_OFFLINE && failsafeState.lastRollbackReason != null);
            renderPng("offline-failsafe.png", failsafeState);
        } finally {
            SimHttpHelper.deleteRecursive(tmpDir);
        }
    }

    private void runOfflineProbe(LcdState targetState, String deadUrl, File dir, LcdTestSupport.Condition cond)
            throws Exception {
        Object lock = new Object();
        LcdClient probe = new LcdClient(targetState, otpStore, () -> {
            synchronized (lock) {
                lock.notifyAll();
            }
        }, deadUrl, dir);
        try {
            probe.startSse();
            LcdTestSupport.waitUntil(lock, targetState, "offline state transition", 6000L, cond);
        } finally {
            probe.stopSse();
        }
    }

    private void shortPress(int key) {
        synchronized (syncLock) {
            simNowMs += 50L;
            keyMachine.onCustomKey(key, "down", true, simNowMs);
            simNowMs += 80L;
            keyMachine.onCustomKey(key, "up", true, simNowMs);
            if (state.stockDoubleTapBack && key == KeyStateMachine.KEY_VOL_DN) {
                simNowMs += Math.max(0, state.controlsDoubleTapMs) + 20L;
            }
            keyMachine.tick(simNowMs);
        }
    }

    private void longPress(int key) {
        synchronized (syncLock) {
            simNowMs += 50L;
            keyMachine.onCustomKey(key, "down", true, simNowMs);
            simNowMs += 800L;
            keyMachine.tick(simNowMs);
            simNowMs += 850L;
            keyMachine.onCustomKey(key, "up", true, simNowMs);
            keyMachine.tick(simNowMs);
        }
    }

    private BufferedImage renderPng(String filename, LcdState target) throws Exception {
        LcdState snap;
        synchronized (target) {
            snap = target.copy();
        }
        JvmSurface surf = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(surf, snap);
        BufferedImage img = surf.getImage();
        assertTrue(img.getWidth() == 240 && img.getHeight() == 320, "Expected 240x320 PNG for " + filename);
        ImageIO.write(img, "PNG", new File(outDir, filename));
        screenshots.add(filename);
        return img;
    }

    private LcdState snapshotState() {
        synchronized (state) {
            return state.copy();
        }
    }

    private void waitUntil(String label, long timeoutMs, LcdTestSupport.Condition cond) throws Exception {
        LcdTestSupport.waitUntil(syncLock, state, label, timeoutMs, cond);
    }

    private void writeReport(String otp, boolean sc, boolean ts, double[] thermal) throws Exception {
        JSONObject report = new JSONObject()
                .put("ok", true)
                .put("agent_url", agentUrl)
                .put("control_url", controlUrl)
                .put("otp_captured", otp)
                .put("mutations", new JSONObject().put("smart_charging", sc).put("tailscale", ts))
                .put("thermal_c", new JSONObject()
                        .put("baseline", thermal[0])
                        .put("spike", thermal[1])
                        .put("restored", thermal[2]))
                .put("screenshots", new JSONArray(screenshots));
        Files.write(new File(outDir, "report.json").toPath(),
                (report.toString(2) + "\n").getBytes(StandardCharsets.UTF_8));
    }

    private static String stripTrailingSlash(String s) {
        String out = s;
        while (out.endsWith("/")) out = out.substring(0, out.length() - 1);
        return out;
    }

    private static final class LiveActions implements KeyStateMachine.Actions {
        private final LcdClient client;
        LiveActions(LcdClient client) { this.client = client; }
        @Override public void wakeDisplay() {}
        @Override public void refreshTelemetry() { client.refreshAllAsync(); }
        @Override public void toggleSmartCharging(boolean nextEnableSc) { client.putSmartChargingAsync(nextEnableSc); }
        @Override public void setDeskChargePreset(String deskPreset) { client.putDeskPresetAsync(deskPreset); }
        @Override public void setTopUpEnabled(boolean enabled) { client.postPowerTopUpAsync(enabled); }
        @Override public void cycleThermalProfile(String nextProfile) { client.putThermalGovernorProfileAsync(nextProfile); }
        @Override public void toggleTailscale(boolean nextEnable) { client.toggleTailscaleAsync(nextEnable); }
        @Override public void executeModemReset() { client.postModemResetAsync(); }
        @Override public void executeReboot() { client.postSystemRebootAsync(); }
        @Override public void retryConnect() { client.stopSse(); client.startSse(); }
        @Override public void startSignalFinder(int durationS) { client.postSignalFinderAsync(true, durationS); }
        @Override public void stopSignalFinder() { client.postSignalFinderAsync(false, 0); }
    }
}
