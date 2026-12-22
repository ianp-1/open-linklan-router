package com.openlinklan.lcd;

import com.sun.net.httpserver.HttpServer;
import org.json.JSONObject;

import javax.imageio.ImageIO;
import java.awt.image.BufferedImage;
import java.io.File;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;

/**
 * JVM tests for Wave 1 Autonomous RF Telemetry parsing, Page 1 RF HUD badges,
 * Signal-Finder state transitions, peak-hold/ring-buffer math, 120s auto-timeout,
 * and loopback HTTP calls (/api/modem/rf-diagnostics, /api/modem/signal-finder, /api/modem/rf-auto/preset).
 */
final class LcdRfSignalFinderTests {
    private LcdRfSignalFinderTests() {}

    static void runAll(File fixturesDir, File outDir) throws Exception {
        testAdditiveStatusAndSseParsing();
        testRfDiagnosticsAndAutoFixtures(fixturesDir);
        testSignalFinderPeakHoldAndRingBuffer();
        testKeyStateMachineSignalFinderTransitionsAndTimeout();
        testLoopbackRfAndSignalFinderHttpEndpoints(outDir);
        testPage1RfHudAndSignalFinderRendering(outDir);
    }

    private static void testAdditiveStatusAndSseParsing() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;

        // Status JSON additive fields
        SseParser.applyStatusJson("{\"rf_score\":84,\"ca_bandwidth_mhz\":160.0,"
                + "\"rf_auto_state\":\"monitoring\",\"endc_deactivated\":false}", s);
        assertTrue(s.rfScore == 84, "expected rfScore=84, got " + s.rfScore);
        assertTrue(Math.abs(s.caBandwidthMhz - 160.0) < 0.01, "expected caBandwidthMhz=160.0");
        assertTrue("monitoring".equals(s.rfAutoState), "expected rfAutoState=monitoring, got " + s.rfAutoState);
        assertTrue(!s.endcDeactivated, "expected endcDeactivated=false");

        // Omitted fields must preserve existing values; unknown rf_auto_state must preserve
        SseParser.applyStatusJson("{\"version\":\"1.0.2\",\"rf_auto_state\":\"unknown_mode\"}", s);
        assertTrue(s.rfScore == 84 && Math.abs(s.caBandwidthMhz - 160.0) < 0.01
                        && "monitoring".equals(s.rfAutoState),
                "omitted/unknown RF fields in status JSON must preserve existing state");

        // endc_deactivated=true activates throttle indicator; rf_score clamps to [0..100]
        SseParser.applyStatusJson("{\"rf_score\":135,\"endc_deactivated\":true,\"rf_auto_state\":\"healing\"}", s);
        assertTrue(s.rfScore == 100, "rf_score must clamp to 100");
        assertTrue(s.endcDeactivated && s.isRfThrottled(), "endc_deactivated must mark RF throttled");
        assertTrue("healing".equals(s.rfAutoState), "expected rfAutoState=healing");

        // SSE Telemetry additive fields + automatic Signal-Finder sample capture
        s.signalFinder.start(120, -92.0, 8.0);
        SseParser.applySseFrame("50", "Telemetry",
                "{\"type\":\"Telemetry\",\"data\":{\"rsrp\":-85.5,\"sinr\":16.5,\"signal_quality\":\"strong\","
                        + "\"rf_score\":91,\"ca_bandwidth_mhz\":100.0,\"lte_rsrp\":-89.0,\"nr_rsrp\":-85.5}}", s);
        assertTrue(s.rfScore == 91, "SSE rf_score mismatch: " + s.rfScore);
        assertTrue(Math.abs(s.caBandwidthMhz - 100.0) < 0.01, "SSE ca_bandwidth_mhz mismatch");
        assertTrue(Math.abs(s.lteRsrp - (-89.0)) < 0.01, "SSE lte_rsrp mismatch");
        assertTrue(Math.abs(s.nrRsrp - (-85.5)) < 0.01, "SSE nr_rsrp mismatch");
        assertTrue(s.signalFinder.getHistoryCount() == 2,
                "active Signal-Finder must capture SSE telemetry samples, got " + s.signalFinder.getHistoryCount());
        assertTrue(Math.abs(s.signalFinder.peakRsrp - (-85.5)) < 0.01, "peakRsrp must update from SSE");
        assertTrue(Math.abs(s.signalFinder.peakSinr - 16.5) < 0.01, "peakSinr must update from SSE");
    }

    private static void testRfDiagnosticsAndAutoFixtures(File fixturesDir) throws Exception {
        File diagFile = new File(fixturesDir, "modem-rf-diagnostics.json");
        File autoFile = new File(fixturesDir, "modem-rf-auto.json");
        assertTrue(diagFile.isFile(), "missing modem-rf-diagnostics.json fixture");
        assertTrue(autoFile.isFile(), "missing modem-rf-auto.json fixture");

        LcdState s = new LcdState();
        SseParser.applyRfDiagnosticsJson(readUtf8(diagFile), s);
        assertTrue("5G NSA".equals(s.networkMode), "diag network_mode mismatch: " + s.networkMode);
        assertTrue("B28".equals(s.primaryBand), "diag primary_band mismatch: " + s.primaryBand);
        assertTrue("B28 + n78".equals(s.caSummary), "diag ca_summary mismatch: " + s.caSummary);
        assertTrue(s.servingPci == 101 && s.servingArfcn == 300,
                "diag PCI/ARFCN mismatch: pci=" + s.servingPci + " arfcn=" + s.servingArfcn);
        assertTrue(s.rfScore == 56, "diag rf_score mismatch: " + s.rfScore);
        assertTrue(Math.abs(s.caBandwidthMhz - 30.0) < 0.01, "diag ca_bandwidth_mhz mismatch");
        assertTrue(Math.abs(s.lteRsrp - (-86.0)) < 0.01, "diag lte_anchor.rsrp mismatch");
        assertTrue(Math.abs(s.nrRsrp - (-99.5)) < 0.01, "diag nr_leg.rsrp mismatch");
        assertTrue(!s.thermalThrottleActive && !s.endcDeactivated && !s.isRfThrottled(),
                "fixture thermal_throttle should be inactive");

        // Verify thermal throttle flags toggle thermalThrottleActive on and off
        SseParser.applyRfDiagnosticsJson(
                "{\"thermal_throttle\":{\"tx_backoff_lte_db\":3,\"tx_backoff_nr_db\":0,"
                        + "\"ca_throttled\":false,\"scg_off\":false,\"cooler_level_lte\":0,"
                        + "\"cooler_level_nr\":0,\"pa_throttled\":false}}", s);
        assertTrue(s.thermalThrottleActive && s.isRfThrottled(), "tx_backoff_lte_db>0 must activate throttle");

        SseParser.applyRfDiagnosticsJson(
                "{\"thermal_throttle\":{\"tx_backoff_lte_db\":0,\"tx_backoff_nr_db\":0,"
                        + "\"ca_throttled\":false,\"scg_off\":false,\"cooler_level_lte\":0,"
                        + "\"cooler_level_nr\":0,\"pa_throttled\":true}}", s);
        assertTrue(s.thermalThrottleActive && s.isRfThrottled(), "pa_throttled must activate throttle");

        SseParser.applyRfDiagnosticsJson(
                "{\"thermal_throttle\":{\"tx_backoff_lte_db\":0,\"tx_backoff_nr_db\":0,"
                        + "\"ca_throttled\":false,\"scg_off\":false,\"cooler_level_lte\":0,"
                        + "\"cooler_level_nr\":0,\"pa_throttled\":false}}", s);
        assertTrue(!s.thermalThrottleActive && !s.isRfThrottled(), "cleared thermal_throttle must reset flag");

        // Verify modem-rf-auto.json fixture parsing
        SseParser.applyRfAutoJson(readUtf8(autoFile), s);
        assertTrue("monitoring".equals(s.rfAutoState), "rf-auto state mismatch: " + s.rfAutoState);
        assertTrue("auto".equals(s.rfAutoPreset), "rf-auto preset mismatch: " + s.rfAutoPreset);
    }

    private static void testSignalFinderPeakHoldAndRingBuffer() {
        SignalFinderState sf = new SignalFinderState();
        sf.start(240, -96.0, 6.0);
        assertTrue(sf.active && sf.remainingS == 120, "duration must clamp to 120s max");
        assertTrue(sf.hasSamples && sf.getHistoryCount() == 1, "start must seed initial sample");
        assertTrue(Math.abs(sf.startRsrp - (-96.0)) < 0.01 && Math.abs(sf.peakRsrp - (-96.0)) < 0.01,
                "initial start/peak mismatch");

        // Invalid samples (NaN, >= 0 dBm) must be ignored
        sf.recordSample(Double.NaN, 10.0);
        sf.recordSample(0.0, 10.0);
        sf.recordSample(-80.0, Double.NaN);
        assertTrue(sf.getHistoryCount() == 1, "invalid samples must be ignored");

        // Rising to peak then falling back verifies peak watermark + start delta + gap from peak
        sf.recordSample(-88.0, 14.5);
        sf.recordSample(-82.5, 21.0);
        sf.recordSample(-86.0, 17.0);
        assertTrue(Math.abs(sf.peakRsrp - (-82.5)) < 0.01, "peakRsrp mismatch: " + sf.peakRsrp);
        assertTrue(Math.abs(sf.peakSinr - 21.0) < 0.01, "peakSinr mismatch: " + sf.peakSinr);
        assertTrue(Math.abs(sf.getRsrpDeltaFromStart() - 10.0) < 0.01,
                "expected +10.0 dB RSRP delta from start, got " + sf.getRsrpDeltaFromStart());
        assertTrue(Math.abs(sf.getSinrDeltaFromStart() - 11.0) < 0.01,
                "expected +11.0 dB SINR delta from start, got " + sf.getSinrDeltaFromStart());
        assertTrue(Math.abs(sf.getRsrpGapFromPeak() - (-3.5)) < 0.01,
                "expected -3.5 dB gap from peak, got " + sf.getRsrpGapFromPeak());
        assertTrue(!sf.isAtPeak(), "should not be at peak when 3.5 dB below");

        // Ring buffer wraparound (> HISTORY_CAPACITY samples) keeps oldest-to-newest ordering
        for (int i = 0; i < SignalFinderState.HISTORY_CAPACITY + 10; i++) {
            sf.recordSample(-110.0 + (i % 20), 5.0 + (i % 10));
        }
        assertTrue(sf.getHistoryCount() == SignalFinderState.HISTORY_CAPACITY,
                "history count must cap at " + SignalFinderState.HISTORY_CAPACITY);
        assertTrue(Math.abs(sf.getRsrpAt(sf.getHistoryCount() - 1) - sf.currentRsrp) < 0.01,
                "last logical entry must match currentRsrp");

        // Deep copy isolation
        SignalFinderState clone = sf.copy();
        sf.recordSample(-79.0, 24.0);
        assertTrue(Math.abs(clone.peakRsrp - (-82.5)) < 0.01 && Math.abs(sf.peakRsrp - (-79.0)) < 0.01,
                "SignalFinderState.copy() must isolate mutations");

        // Reset peak re-baselines start and peak to current reading
        sf.resetPeak(120, -100.0, 0.0);
        assertTrue(sf.getHistoryCount() == 1 && Math.abs(sf.startRsrp - (-79.0)) < 0.01
                        && Math.abs(sf.peakRsrp - (-79.0)) < 0.01 && sf.isAtPeak(),
                "resetPeak must re-baseline to current sample");

        // Countdown timeout math
        assertTrue(!sf.tickElapsedSeconds(119), "119s must not time out yet");
        assertTrue(sf.active && sf.remainingS == 1, "expected 1s remaining");
        assertTrue(sf.tickElapsedSeconds(1), "120th second must trigger timeout");
        assertTrue(!sf.active && sf.remainingS == 0, "timeout must deactivate Signal-Finder");
    }

    private static void testKeyStateMachineSignalFinderTransitionsAndTimeout() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        s.pageIndex = 0;
        s.rsrp = -91.0;
        s.sinr = 11.0;
        RecordingSfActions actions = new RecordingSfActions();
        KeyStateMachine km = new KeyStateMachine(s, actions);

        // Hold 1.5s on Page 1 enters Signal-Finder with 120s duration
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 1000L);
        km.tick(1800L);
        assertTrue(s.holdActive && s.holdProgress >= 0.5f, "expected hold progress");
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 2600L);
        assertTrue(s.signalFinder.active && s.signalFinder.remainingS == 120,
                "hold on Page 1 must activate Signal-Finder for 120s");
        assertTrue(actions.starts.size() == 1 && actions.starts.get(0) == 120,
                "expected startSignalFinder(120) action");

        // Record a better sample, then hold again to reset peak + re-arm 120s
        s.rsrp = -83.0;
        s.sinr = 19.0;
        s.signalFinder.recordSample(s.rsrp, s.sinr);
        km.tick(32_600L);
        assertTrue(s.signalFinder.active && s.signalFinder.remainingS == 90,
                "expected 90s remaining after 30s tick, got " + s.signalFinder.remainingS);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 33_000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 34_600L);
        assertTrue(s.signalFinder.active && s.signalFinder.remainingS == 120
                        && Math.abs(s.signalFinder.startRsrp - (-83.0)) < 0.01,
                "hold in Signal-Finder must reset peak and re-arm 120s");
        assertTrue(actions.starts.size() == 2, "expected second startSignalFinder(120) on peak reset");

        // Short press exits Signal-Finder cleanly back to Page 1 and notifies backend
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 36_000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 36_100L);
        assertTrue(!s.signalFinder.active && s.pageIndex == 0,
                "short press in Signal-Finder must exit back to Page 1");
        assertTrue(actions.stops == 1, "expected stopSignalFinder() on manual exit");

        // Re-enter and verify 120s auto-timeout calls stopSignalFinder()
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 40_000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 41_600L);
        assertTrue(s.signalFinder.active, "expected Signal-Finder re-entered");
        km.tick(101_600L);
        assertTrue(s.signalFinder.active && s.signalFinder.remainingS == 60, "expected 60s remaining");
        km.tick(161_600L);
        assertTrue(!s.signalFinder.active && s.signalFinder.remainingS == 0,
                "expected auto-exit after 120s");
        assertTrue(actions.stops == 2, "expected stopSignalFinder() on 120s timeout");

        // Re-enter and verify screen-off immediately stops Signal-Finder
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 170_000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 171_600L);
        assertTrue(s.signalFinder.active, "expected Signal-Finder active before screen-off");
        km.onScreenOff();
        assertTrue(!s.signalFinder.active && actions.stops == 3,
                "screen-off must stop Signal-Finder and notify backend");

        // Diagnostics slow-refresh throttle policy
        assertTrue(!LcdState.shouldRefreshSignalFinderDiag(false, 10_000L, 0L, false),
                "inactive Signal-Finder must not trigger diag refresh");
        assertTrue(LcdState.shouldRefreshSignalFinderDiag(true, 100L, 0L, false),
                "first active tick must allow diag refresh");
        assertTrue(!LcdState.shouldRefreshSignalFinderDiag(true, 4099L, 100L, true),
                "diag refresh under 4000ms must be throttled");
        assertTrue(LcdState.shouldRefreshSignalFinderDiag(true, 4100L, 100L, true),
                "diag refresh at 4000ms must be allowed");
    }

    private static void testLoopbackRfAndSignalFinderHttpEndpoints(File outDir) throws Exception {
        final List<String> requests = Collections.synchronizedList(new ArrayList<String>());
        final List<String> bodies = Collections.synchronizedList(new ArrayList<String>());
        HttpServer srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = srv.getAddress().getPort();
        srv.createContext("/api/", ex -> {
            String path = ex.getRequestURI().getPath();
            String body = LcdRegressionTests.readStreamUtf8(ex.getRequestBody());
            if ("/api/telemetry/ingest".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
                return;
            }
            requests.add(ex.getRequestMethod() + " " + path);
            bodies.add(body);
            if ("/api/modem/rf-diagnostics".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"network_mode\":\"5G SA\",\"primary_band\":\"n77\",\"ca_summary\":\"n77 + n41\","
                                + "\"serving_pci\":214,\"serving_arfcn\":650000,\"ca_bandwidth_mhz\":140.0,"
                                + "\"endc_deactivated\":false,\"rf_score\":88,"
                                + "\"lte_anchor\":{\"rsrp\":-90.0},\"nr_leg\":{\"rsrp\":-81.5},"
                                + "\"thermal_throttle\":{\"tx_backoff_lte_db\":0,\"tx_backoff_nr_db\":2,"
                                + "\"ca_throttled\":false,\"scg_off\":false,\"cooler_level_lte\":0,"
                                + "\"cooler_level_nr\":1,\"pa_throttled\":false}}");
            } else if ("/api/modem/signal-finder".equals(path)) {
                JSONObject req = new JSONObject(body);
                boolean en = req.optBoolean("enabled", false);
                int dur = req.optInt("duration_s", 120);
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"active\":" + en + ",\"expires_s\":" + (en ? dur : 0) + ",\"cadence_hz\":" + (en ? 2 : 1) + "}");
            } else if ("/api/modem/rf-auto/preset".equals(path)) {
                JSONObject req = new JSONObject(body);
                String preset = req.optString("preset", "auto");
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"config\":{\"enabled\":true,\"mode\":\"" + preset + "\"},"
                                + "\"status\":{\"state\":\"monitoring\",\"active_preset\":\"" + preset + "\"}}");
            } else if ("/api/telemetry/ingest".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
            } else {
                LcdRegressionTests.writeJson(ex, 200, "{}");
            }
        });
        srv.start();

        try {
            File dir = new File(outDir, ".rf-http-test");
            dir.mkdirs();
            Files.write(new File(dir, "lcd.token").toPath(), "lcd-rf-tok".getBytes(StandardCharsets.UTF_8));
            LcdState st = new LcdState();
            st.signalFinder.start(120, -88.0, 12.0);
            LcdClient client = new LcdClient(st, LcdTestSupport.memoryOtpStore(), () -> {},
                    "http://127.0.0.1:" + port, dir);

            assertTrue(client.postSignalFinderSync(true, 120), "POST signal-finder enable failed");
            assertTrue(st.signalFinder.active && st.signalFinder.remainingS == 120 && st.signalFinder.cadenceHz == 2,
                    "Signal-Finder server sync mismatch");
            assertTrue(st.servingPci == 214 && st.rfScore == 88 && st.thermalThrottleActive,
                    "Signal-Finder enable must follow up with GET /api/modem/rf-diagnostics");

            assertTrue(client.postSignalFinderSync(false, 0), "POST signal-finder disable failed");
            assertTrue(!st.signalFinder.active && st.signalFinder.remainingS == 0,
                    "Signal-Finder disable must clear active state");

            assertTrue(client.postRfAutoPresetSync("5g_midband"), "POST rf-auto preset failed");
            assertTrue("monitoring".equals(st.rfAutoState) && "5g_midband".equals(st.rfAutoPreset),
                    "POST rf-auto preset must update state/preset");
            assertTrue(!client.postRfAutoPresetSync("bogus_mode"), "invalid preset must be rejected locally");

            assertTrue(requests.contains("POST /api/modem/signal-finder"), "missing signal-finder POST");
            assertTrue(requests.contains("GET /api/modem/rf-diagnostics"), "missing rf-diagnostics GET");
            assertTrue(requests.contains("POST /api/modem/rf-auto/preset"), "missing rf-auto preset POST");
            boolean sawEnablePayload = false;
            boolean sawDisablePayload = false;
            boolean sawPresetPayload = false;
            synchronized (bodies) {
                for (String b : bodies) {
                    if (b.contains("\"enabled\":true") && b.contains("\"duration_s\":120")) sawEnablePayload = true;
                    if ("{\"enabled\":false}".equals(b)) sawDisablePayload = true;
                    if ("{\"preset\":\"5g_midband\"}".equals(b)) sawPresetPayload = true;
                }
            }
            assertTrue(sawEnablePayload && sawDisablePayload && sawPresetPayload,
                    "missing expected JSON request payloads: " + bodies);
        } finally {
            srv.stop(0);
        }
    }

    private static void testPage1RfHudAndSignalFinderRendering(File outDir) throws Exception {
        LcdState p1 = new LcdState();
        p1.linkState = LcdState.LINK_LIVE;
        p1.pageIndex = 0;
        p1.carrierName = "TestCarrier 5G";
        p1.networkMode = "5G NSA";
        p1.primaryBand = "n78";
        p1.caSummary = "B28 + n78";
        p1.signalQuality = "good";
        p1.rsrp = -86.0;
        p1.sinr = 12.5;
        p1.dlMbps = 185.2;
        p1.ulMbps = 41.0;
        p1.rfScore = 76;
        p1.caBandwidthMhz = 100.0;
        p1.rfAutoState = "monitoring";
        p1.thermalThrottleActive = true;
        p1.tailscaleConnected = true;
        p1.dohEnabled = true;
        p1.enableSc = true;
        p1.batteryPct = 80;
        p1.wifiClients = 2;

        List<String> p1Texts = new ArrayList<>();
        JvmSurface p1Back = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new TextCapturingSurface(p1Back, p1Texts), p1);
        assertTrue(p1Texts.contains("RF 76"), "Page 1 must render compact RF score, got " + p1Texts);
        assertTrue(p1Texts.contains("100 MHz"), "Page 1 must render CA MHz, got " + p1Texts);
        assertTrue(p1Texts.contains("AUTO"), "Page 1 must render AUTO pill, got " + p1Texts);
        assertTrue(p1Texts.contains("THROTTLE"), "Page 1 must render THROTTLE badge, got " + p1Texts);
        BufferedImage p1Img = p1Back.getImage();
        ImageIO.write(p1Img, "PNG", new File(outDir, "check-page1-rf-hud.png"));

        // Signal-Finder active screen assertions
        LcdState sfState = p1.copy();
        sfState.thermalThrottleActive = false;
        sfState.servingPci = 101;
        sfState.caBandwidthMhz = 160.0;
        sfState.signalFinder.start(120, -94.0, 8.0);
        double[] samples = {-93.0, -91.5, -89.0, -86.5, -84.0, -81.5, -82.5, -83.5, -82.0};
        double[] sinrs = {9.5, 11.0, 13.0, 15.5, 18.0, 21.5, 20.0, 18.5, 19.5};
        for (int i = 0; i < samples.length; i++) {
            sfState.signalFinder.recordSample(samples[i], sinrs[i]);
        }
        sfState.signalFinder.remainingS = 98;

        List<String> sfTexts = new ArrayList<>();
        JvmSurface sfBack = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new TextCapturingSurface(sfBack, sfTexts), sfState);
        assertTrue(sfTexts.contains("SIGNAL FINDER"), "missing SIGNAL FINDER title: " + sfTexts);
        assertTrue(sfTexts.contains("98s"), "missing 98s countdown: " + sfTexts);
        assertTrue(sfTexts.contains("-82.0"), "missing giant RSRP numeral: " + sfTexts);
        assertTrue(sfTexts.contains("+19.5"), "missing giant SINR numeral: " + sfTexts);
        assertTrue(sfTexts.contains("PK"), "missing PEAK watermark marker: " + sfTexts);
        assertTrue(sfTexts.contains("101"), "missing serving PCI: " + sfTexts);
        assertTrue(sfTexts.contains("160 MHz"), "missing CA MHz: " + sfTexts);
        assertTrue(sfTexts.contains("AT PEAK!"), "expected AT PEAK! badge within 0.5 dB: " + sfTexts);
        BufferedImage sfImg = sfBack.getImage();
        ImageIO.write(sfImg, "PNG", new File(outDir, "check-signal-finder.png"));
    }

    private static String readUtf8(File f) throws Exception {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static final class RecordingSfActions implements KeyStateMachine.Actions {
        final List<Integer> starts = new ArrayList<>();
        int stops = 0;

        @Override public void wakeDisplay() {}
        @Override public void refreshTelemetry() {}
        @Override public void toggleSmartCharging(boolean nextEnableSc) {}
        @Override public void setDeskChargePreset(String deskPreset) {}
        @Override public void setTopUpEnabled(boolean enabled) {}
        @Override public void cycleThermalProfile(String nextProfile) {}
        @Override public void toggleTailscale(boolean nextEnable) {}
        @Override public void executeModemReset() {}
        @Override public void executeReboot() {}
        @Override public void retryConnect() {}
        @Override public void startSignalFinder(int durationS) { starts.add(durationS); }
        @Override public void stopSignalFinder() { stops++; }
    }

    private static final class TextCapturingSurface implements PixelSurface {
        private final PixelSurface delegate;
        private final List<String> texts;

        TextCapturingSurface(PixelSurface delegate, List<String> texts) {
            this.delegate = delegate;
            this.texts = texts;
        }

        @Override public void clear(int argb) { delegate.clear(argb); }
        @Override public void fillRect(int x, int y, int w, int h, int argb) { delegate.fillRect(x, y, w, h, argb); }
        @Override public void fillRoundRect(int x, int y, int w, int h, int r, int argb) { delegate.fillRoundRect(x, y, w, h, r, argb); }
        @Override public void strokeRect(int x, int y, int w, int h, int sw, int argb) { delegate.strokeRect(x, y, w, h, sw, argb); }
        @Override public void drawLine(int x1, int y1, int x2, int y2, int sw, int argb) { delegate.drawLine(x1, y1, x2, y2, sw, argb); }
        @Override public int measureText(String text, int px, boolean bold, boolean mono) { return delegate.measureText(text, px, bold, mono); }

        @Override
        public void drawText(String text, int x, int y, int px, int argb, boolean bold, boolean mono, int align) {
            texts.add(text);
            delegate.drawText(text, x, y, px, argb, bold, mono, align);
        }
    }
}
