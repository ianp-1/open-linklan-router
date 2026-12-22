package com.openlinklan.lcd;

import com.sun.net.httpserver.HttpServer;

import javax.imageio.ImageIO;
import java.awt.image.BufferedImage;
import java.io.BufferedReader;
import java.io.File;
import java.io.OutputStream;
import java.io.StringReader;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;

/**
 * JVM unit tests for hardware controls remapping: ControlsState/ControlsEvent JSON parsing,
 * KeyStateMachine control commands, stock double-tap back, expanded Page 5 ops,
 * LcdClient loopback REST/SSE wiring, and 240x320 two-button footer/Page 5 rendering.
 */
final class LcdControlsTests {
    private LcdControlsTests() {}

    static void runAll(File fixturesDir, File outDir) throws Exception {
        testControlsFixturesParsing(fixturesDir);
        testControlCommandsAndExpandedPage5();
        testStockOneButtonDoubleTapBack();
        testLoopbackControlsClientAndSseDelivery(fixturesDir);
        testTwoButtonRenderingAndNoOverflow(outDir);
    }

    private static void testControlsFixturesParsing(File fixturesDir) throws Exception {
        String controlsRaw = readUtf8(new File(fixturesDir, "controls.json"));
        LcdState s = new LcdState();
        SseParser.applyControlsJson(controlsRaw, s);
        assertTrue("two_button_nav".equals(s.controlsPreset), "expected preset two_button_nav, got " + s.controlsPreset);
        assertTrue(s.controlsTwoButton, "expected controlsTwoButton=true from controls.json");
        assertTrue(s.controlsDoubleTapMs == 320, "expected controlsDoubleTapMs=320, got " + s.controlsDoubleTapMs);
        assertTrue(s.controlsGrabActive, "expected controlsGrabActive=true from controls.json");
        assertTrue(!s.stockDoubleTapBack, "expected stockDoubleTapBack=false when two-button active");

        LcdState copied = s.copy();
        assertTrue("two_button_nav".equals(copied.controlsPreset)
                        && copied.controlsTwoButton
                        && copied.controlsDoubleTapMs == 320
                        && copied.controlsGrabActive,
                "LcdState.copy() must preserve controls fields");

        String stockJson = "{\"preset\":\"stock\",\"intercept_power_button\":false,"
                + "\"bindings\":{\"side_double\":\"nav_prev\"},"
                + "\"timing\":{\"double_tap_ms\":280},"
                + "\"runtime\":{\"grab_active\":false}}";
        s.page5Cursor = 3;
        SseParser.applyControlsJson(stockJson, s);
        assertTrue("stock".equals(s.controlsPreset) && !s.controlsTwoButton, "expected stock mode");
        assertTrue(s.controlsDoubleTapMs == 280, "expected double_tap_ms=280");
        assertTrue(s.stockDoubleTapBack, "expected stockDoubleTapBack=true when stock & !grab_active & side_double=nav_prev");
        assertTrue(s.page5Cursor == LcdState.OPS_MODEM_RESET, "page5Cursor must clamp when returning to stock 3-op mode");

        String fieldJson = "{\"preset\":\"field_shortcuts\",\"intercept_power_button\":true,"
                + "\"timing\":{\"double_tap_ms\":300},\"runtime\":{\"grab_active\":true}}";
        SseParser.applyControlsJson(fieldJson, s);
        assertTrue("field_shortcuts".equals(s.controlsPreset) && s.controlsTwoButton,
                "expected field_shortcuts preset to parse cleanly");

        String sseRaw = readUtf8(new File(fixturesDir, "sse/sms-otp-and-ota.txt"));
        final List<LcdControlsSupport.ControlsEventData> events = new ArrayList<>();
        try (BufferedReader br = new BufferedReader(new StringReader(sseRaw))) {
            SseParser.parseStream(br, true, new SseParser.FrameHandler() {
                @Override public boolean shouldContinue() { return true; }
                @Override public void onComment() {}
                @Override public void onFrame(String id, String event, String data) {
                    LcdControlsSupport.ControlsEventData ev = SseParser.parseControlsEvent(event, data);
                    if (ev != null) {
                        events.add(ev);
                    }
                }
            });
        }
        assertTrue(events.size() == 1, "expected 1 ControlsEvent in sms-otp-and-ota.txt, got " + events.size());
        LcdControlsSupport.ControlsEventData ev = events.get(0);
        assertTrue("lcd_command".equals(ev.kind), "unexpected ControlsEvent kind: " + ev.kind);
        assertTrue("confirm".equals(ev.command), "unexpected ControlsEvent command: " + ev.command);
        assertTrue("chord_short".equals(ev.trigger), "unexpected ControlsEvent trigger: " + ev.trigger);
        assertTrue("confirm".equals(ev.action), "unexpected ControlsEvent action: " + ev.action);
        assertTrue("OK".equals(ev.feedback), "unexpected ControlsEvent feedback: " + ev.feedback);
        assertTrue("two_button_nav".equals(ev.preset) && ev.interceptPowerButton,
                "unexpected ControlsEvent preset/interceptPower");
    }

    private static void testControlCommandsAndExpandedPage5() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        s.simSlot = 1;
        RecordingControlActions actions = new RecordingControlActions();
        KeyStateMachine km = new KeyStateMachine(s, actions);

        // nav_next across pages 0 -> 1 -> 2 -> 3 -> 4 in two-button mode
        for (int p = 1; p <= 4; p++) {
            km.onControlCommand("lcd_command", "nav_next", null, "two_button_nav", true, p * 500L);
            assertTrue(s.pageIndex == p && s.controlsTwoButton, "expected page " + p);
        }
        assertTrue(s.page5Cursor == 0 && s.page5OpAt(s.page5Cursor) == LcdState.OPS_MODEM_RESET,
                "expected Page 5 row 0 = OPS_MODEM_RESET");

        // Expanded Page 5 Quick Ops: 0 (Modem Reset) -> 1 (Clear RF) -> 2 (Switch SIM) -> 3 (Reboot) -> Page 1
        km.onControlCommand("lcd_command", "nav_next", null, "two_button_nav", true, 3000L);
        assertTrue(s.pageIndex == LcdState.PAGE_SYSTEM && s.page5OpAt(s.page5Cursor) == LcdState.OPS_CLEAR_RF,
                "expected Page 5 row 1 = OPS_CLEAR_RF");
        km.onControlCommand("lcd_command", "confirm", "OK", "two_button_nav", true, 3200L);
        assertTrue(actions.clearRfCount == 1 && "RF LOCKS CLEARED".equals(s.actionFeedback),
                "expected clearRfLocks action + feedback");

        km.onControlCommand("lcd_command", "nav_next", null, "two_button_nav", true, 3500L);
        assertTrue(s.page5OpAt(s.page5Cursor) == LcdState.OPS_SWITCH_SIM, "expected Page 5 row 2 = OPS_SWITCH_SIM");
        km.onControlCommand("lcd_command", "confirm", null, "two_button_nav", true, 3700L);
        assertTrue(actions.simSlots.size() == 1 && actions.simSlots.get(0) == 0 && "SIM -> S1".equals(s.actionFeedback),
                "expected switchSimSlot(0) when current simSlot=1");
        s.simSlot = 0;
        km.onControlCommand("lcd_command", "confirm", null, "two_button_nav", true, 3900L);
        assertTrue(actions.simSlots.size() == 2 && actions.simSlots.get(1) == 1 && "SIM -> eSIM".equals(s.actionFeedback),
                "expected switchSimSlot(1) when current simSlot=0");

        km.onControlCommand("lcd_command", "nav_next", null, "two_button_nav", true, 4100L);
        assertTrue(s.page5OpAt(s.page5Cursor) == LcdState.OPS_REBOOT, "expected Page 5 row 3 = OPS_REBOOT");

        // Confirm on Reboot arms 2s countdown; second confirm is safe no-op; nav_prev aborts!
        km.onControlCommand("lcd_command", "confirm", null, "two_button_nav", true, 4300L);
        assertTrue(s.armedAction == LcdState.ARMED_REBOOT && actions.reboots == 0, "expected armed reboot");
        km.onControlCommand("lcd_command", "confirm", null, "two_button_nav", true, 4500L);
        assertTrue(s.armedAction == LcdState.ARMED_REBOOT && actions.reboots == 0, "second confirm must not bypass countdown");
        km.onControlCommand("lcd_command", "nav_prev", null, "two_button_nav", true, 4700L);
        assertTrue(s.armedAction == LcdState.ARMED_NONE && actions.reboots == 0 && "ABORTED".equals(s.actionFeedback),
                "nav_prev while armed must abort safely");

        // Step forward past row 3 to Page 1, then nav_prev back to Page 5, then nav_prev to Page 4
        km.onControlCommand("lcd_command", "nav_next", null, "two_button_nav", true, 5000L);
        assertTrue(s.pageIndex == LcdState.PAGE_SIGNAL, "expected Page 5 end -> Page 1");
        km.onControlCommand("lcd_command", "nav_prev", null, "two_button_nav", true, 5200L);
        assertTrue(s.pageIndex == LcdState.PAGE_SYSTEM && s.page5Cursor == 0, "expected nav_prev -> Page 5 row 0");
        km.onControlCommand("lcd_command", "nav_prev", null, "two_button_nav", true, 5400L);
        assertTrue(s.pageIndex == LcdState.PAGE_NETWORK, "expected nav_prev -> Page 4");

        // cycle_wifi_qr from Page 4 jumps to Page 2 and cycles QR mode
        km.onControlCommand("lcd_command", "cycle_wifi_qr", "WIFI QR", "two_button_nav", true, 6000L);
        assertTrue(s.pageIndex == 1 && s.wifiQrMode == LcdState.WIFI_MODE_WEB_QR && "WIFI QR".equals(s.actionFeedback),
                "expected cycle_wifi_qr -> Page 2 Web QR");
        km.onControlCommand("lcd_command", "cycle_wifi_qr", null, "two_button_nav", true, 6200L);
        assertTrue(s.pageIndex == 1 && s.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL && s.pskRevealRemainingS == 15,
                "expected cycle_wifi_qr -> PSK reveal");

        // toggle_signal_finder from Page 2 starts & stops Signal-Finder
        km.onControlCommand("lcd_command", "toggle_signal_finder", null, "two_button_nav", true, 7000L);
        assertTrue(s.signalFinder.active && actions.sfStarts == 1, "expected toggle_signal_finder ON");
        km.onControlCommand("lcd_command", "toggle_signal_finder", null, "two_button_nav", true, 7500L);
        assertTrue(!s.signalFinder.active && actions.sfStops == 1, "expected toggle_signal_finder OFF");

        // nav_home stops active Signal-Finder and jumps to Page 0
        km.onControlCommand("lcd_command", "toggle_signal_finder", null, "two_button_nav", true, 8000L);
        assertTrue(s.signalFinder.active, "expected finder active before nav_home");
        km.onControlCommand("lcd_command", "nav_home", null, "two_button_nav", true, 8200L);
        assertTrue(s.pageIndex == LcdState.PAGE_SIGNAL && !s.signalFinder.active && actions.sfStops == 2,
                "nav_home must stop Signal-Finder and jump to Page 0");

        // M36: screen_sleep (and onScreenOff) cancels armed action and hides PSK
        s.pageIndex = LcdState.PAGE_SYSTEM;
        s.page5Cursor = 3; // OPS_REBOOT in two-button mode
        km.onControlCommand("lcd_command", "confirm", null, "two_button_nav", true, 8500L);
        assertTrue(s.armedAction == LcdState.ARMED_REBOOT && s.armedCountdownS == 2,
                "expected armed reboot before screen_sleep");
        s.pageIndex = 1;
        s.wifiQrMode = LcdState.WIFI_MODE_PSK_REVEAL;
        s.pskRevealRemainingS = 10;
        km.onControlCommand("lcd_command", "screen_sleep", null, "two_button_nav", true, 9000L);
        assertTrue(s.armedAction == LcdState.ARMED_NONE && s.armedCountdownS == 0,
                "screen_sleep must cancel armed action");
        assertTrue(s.wifiQrMode == LcdState.WIFI_MODE_JOIN_QR && s.pskRevealRemainingS == 0,
                "screen_sleep must hide PSK reveal");
        km.tick(11500L);
        assertTrue(actions.reboots == 0, "cancelled armed action must never fire after screen_sleep");

        // M35 & M37: exact 1500ms hold threshold and exact armed countdown firing boundary
        LcdState bState = new LcdState();
        bState.linkState = LcdState.LINK_LIVE;
        bState.pageIndex = LcdState.PAGE_SYSTEM;
        bState.page5Cursor = LcdState.OPS_REBOOT;
        RecordingControlActions bAct = new RecordingControlActions();
        KeyStateMachine bKm = new KeyStateMachine(bState, bAct);
        // 1499ms hold is a short press (advances cursor/page, does not arm reboot)
        bKm.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 1000L);
        bKm.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 1000L + KeyStateMachine.HOLD_THRESHOLD_MS - 1L);
        assertTrue(bState.armedAction == LcdState.ARMED_NONE && bState.page5Cursor == LcdState.OPS_NEXT_PAGE,
                "1499ms press must be treated as short press, not hold");
        // Exact 1500ms hold on OPS_REBOOT arms countdown
        bState.pageIndex = LcdState.PAGE_SYSTEM;
        bState.page5Cursor = LcdState.OPS_REBOOT;
        bKm.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 5000L);
        bKm.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 5000L + KeyStateMachine.HOLD_THRESHOLD_MS);
        assertTrue(bState.armedAction == LcdState.ARMED_REBOOT && bState.armedCountdownS == 2,
                "exact 1500ms press must fire hold action and arm reboot");
        // Tick 1ms before armedFireAtMs (6500 + 2000 = 8500): must stay armed with 1s remaining
        bKm.tick(8499L);
        assertTrue(bState.armedAction == LcdState.ARMED_REBOOT && bState.armedCountdownS == 1 && bAct.reboots == 0,
                "tick 1ms before deadline must keep armedAction active");
        // Tick at exact armedFireAtMs (rem == 0L): must fire immediately
        assertTrue(bKm.tick(8500L) && bState.armedAction == LcdState.ARMED_NONE
                        && bState.armedCountdownS == 0 && bAct.reboots == 1,
                "tick at exact armedFireAtMs (rem == 0) must fire executeReboot");
        // Direct onScreenOff() cancels armed action cleanly
        bKm.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 10000L);
        bKm.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 10000L + KeyStateMachine.HOLD_THRESHOLD_MS);
        assertTrue(bState.armedAction == LcdState.ARMED_REBOOT, "expected armed reboot before direct onScreenOff");
        bKm.onScreenOff();
        assertTrue(bState.armedAction == LcdState.ARMED_NONE && bState.armedCountdownS == 0,
                "direct onScreenOff() must clear armedAction");
        bKm.tick(15000L);
        assertTrue(bAct.reboots == 1, "direct onScreenOff() must prevent subsequent reboot execution");

        // feedback toast event displays and auto-clears after 2500ms
        km.onControlCommand("feedback", null, "TAILSCALE ON", "two_button_nav", true, 10000L);
        assertTrue("TAILSCALE ON".equals(s.actionFeedback), "expected feedback toast");
        km.tick(12499L);
        assertTrue("TAILSCALE ON".equals(s.actionFeedback), "toast must remain visible before 2500ms");
        assertTrue(km.tick(12500L) && s.actionFeedback.isEmpty(), "toast must clear at 2500ms");

        // config_updated back to stock clamps cursor and disables two-button mode
        s.pageIndex = LcdState.PAGE_SYSTEM;
        s.page5Cursor = 3;
        km.onControlCommand("config_updated", null, "STOCK MODE", "stock", false, 13000L);
        assertTrue("stock".equals(s.controlsPreset) && !s.controlsTwoButton && s.page5Cursor == 0,
                "config_updated to stock must reset two-button flag and clamp cursor");
    }

    private static void testStockOneButtonDoubleTapBack() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        s.controlsTwoButton = false;
        s.stockDoubleTapBack = true;
        s.controlsDoubleTapMs = 320;
        s.pageIndex = 2;

        RecordingControlActions actions = new RecordingControlActions();
        KeyStateMachine km = new KeyStateMachine(s, actions);

        // Single tap defers until double_tap_ms elapses, then advances forward (2 -> 3)
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 1000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 1080L);
        assertTrue(s.pageIndex == 2, "single tap must wait for double_tap_ms before advancing");
        assertTrue(!km.tick(1399L) && s.pageIndex == 2, "must not advance before 320ms");
        assertTrue(km.tick(1400L) && s.pageIndex == 3, "single tap must advance forward after 320ms");

        // Double tap within 320ms navigates BACKWARD (3 -> 2)
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 2000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 2070L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 2240L);
        km.tick(2400L);
        assertTrue(s.pageIndex == 3, "must not fire first tap while second tap is depressed");
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 2420L);
        assertTrue(s.pageIndex == 2, "double tap must step backward from page 3 to page 2");
        assertTrue(!km.tick(3000L) && s.pageIndex == 2, "no lingering pending single tap after double tap");

        // onScreenOff clears pending single tap cleanly
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 4000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 4060L);
        km.onScreenOff();
        assertTrue(!km.tick(4500L) && s.pageIndex == 2, "screen off must cancel pending single tap");
    }

    private static void testLoopbackControlsClientAndSseDelivery(File fixturesDir) throws Exception {
        final String controlsJson = readUtf8(new File(fixturesDir, "controls.json"));
        final String ssePayload = readUtf8(new File(fixturesDir, "sse/sms-otp-and-ota.txt"));
        final List<String> calls = Collections.synchronizedList(new ArrayList<String>());

        HttpServer srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = srv.getAddress().getPort();
        srv.createContext("/api/", ex -> {
            String path = ex.getRequestURI().getPath();
            String method = ex.getRequestMethod();
            calls.add(method + " " + path);
            if ("/api/events".equals(path)) {
                byte[] body = (ssePayload + "\n").getBytes(StandardCharsets.UTF_8);
                ex.getResponseHeaders().set("Content-Type", "text/event-stream");
                ex.sendResponseHeaders(200, body.length);
                try (OutputStream os = ex.getResponseBody()) {
                    os.write(body);
                }
                return;
            }
            String resp;
            if ("/api/controls".equals(path)) {
                resp = controlsJson;
            } else if ("/api/modem/sim-slot".equals(path)) {
                resp = "{\"slot\":0,\"active_slot_label\":\"physical_sim_0\","
                        + "\"physical_sim_present\":true,\"euicc_present\":true,\"telephony_sub_id\":1}";
            } else if ("/api/modem/bands/reset".equals(path) || "/api/modem/cell-lock".equals(path)) {
                resp = "{\"ok\":true}";
            } else if ("/api/modem/rf-diagnostics".equals(path)) {
                resp = "{\"rf_score\":84,\"primary_band\":\"n77\"}";
            } else if ("/api/settings/observability".equals(path)) {
                resp = "{\"enabled\":false}";
            } else {
                resp = "{}";
            }
            byte[] bytes = resp.getBytes(StandardCharsets.UTF_8);
            ex.getResponseHeaders().set("Content-Type", "application/json");
            ex.sendResponseHeaders(200, bytes.length);
            try (OutputStream os = ex.getResponseBody()) {
                os.write(bytes);
            }
        });
        srv.start();
        try {
            File tmpDir = Files.createTempDirectory("lcd-controls-test-").toFile();
            LcdState state = new LcdState();
            state.simSlot = 1;
            CountDownLatch controlsLatch = new CountDownLatch(1);
            AtomicReference<String> gotCommand = new AtomicReference<>();
            AtomicReference<String> gotFeedback = new AtomicReference<>();

            LcdClient.Listener listener = new LcdClient.Listener() {
                @Override public void onStateUpdated() {}
                @Override public void onControlsEvent(
                        String kind, String command, String feedback, String preset, boolean interceptPower) {
                    gotCommand.set(command);
                    gotFeedback.set(feedback);
                    controlsLatch.countDown();
                }
            };
            LcdClient client = new LcdClient(
                    state, LcdTestSupport.memoryOtpStore(), listener, "http://127.0.0.1:" + port, tmpDir);
            client.refreshAllSync();
            assertTrue("two_button_nav".equals(state.controlsPreset) && state.controlsTwoButton,
                    "refreshAllSync must seed controls state from GET /api/controls");

            assertTrue(client.clearRfLocksSync(), "clearRfLocksSync must succeed");
            assertTrue(calls.contains("POST /api/modem/bands/reset") && calls.contains("DELETE /api/modem/cell-lock"),
                    "clearRfLocksSync must call POST /api/modem/bands/reset and DELETE /api/modem/cell-lock: " + calls);

            assertTrue(client.putSimSlotSync(0) && state.simSlot == 0,
                    "putSimSlotSync(0) must update state.simSlot to 0");
            assertTrue(calls.contains("PUT /api/modem/sim-slot"), "expected PUT /api/modem/sim-slot");

            client.startSse();
            assertTrue(controlsLatch.await(5, TimeUnit.SECONDS), "expected ControlsEvent over SSE stream");
            client.stopSse();
            assertTrue("confirm".equals(gotCommand.get()) && "OK".equals(gotFeedback.get()),
                    "unexpected ControlsEvent callback payload: cmd=" + gotCommand.get() + " fb=" + gotFeedback.get());
        } finally {
            srv.stop(0);
        }
    }

    private static void testTwoButtonRenderingAndNoOverflow(File outDir) throws Exception {
        LcdState stock = new LcdState();
        stock.linkState = LcdState.LINK_LIVE;
        stock.carrierName = "TestCarrier 5G";
        stock.primaryBand = "n77";
        stock.rsrp = -88.0;
        stock.sinr = 16.5;
        stock.simSlot = 1;
        stock.version = "1.0.0";
        stock.uptimeS = 5040;
        stock.freeRamMb = 848;

        for (int p = 0; p < LcdState.PAGE_COUNT; p++) {
            LcdState stStock = stock.copy();
            stStock.pageIndex = p;
            stStock.controlsTwoButton = false;

            LcdState stTwo = stock.copy();
            stTwo.pageIndex = p;
            stTwo.controlsPreset = "two_button_nav";
            stTwo.controlsTwoButton = true;
            if (p == LcdState.PAGE_SYSTEM) {
                stTwo.page5Cursor = 1; // OPS_CLEAR_RF selected
            }

            BufferedImage imgStock = render(stStock);
            BufferedImage imgTwo = render(stTwo);
            assertTrue(footerDiffPixels(imgStock, imgTwo) > 15,
                    "expected two-button footer hint to visibly differ from stock on page " + p);
            if (p == LcdState.PAGE_SIGNAL) {
                ImageIO.write(imgTwo, "PNG", new File(outDir, "controls-page1-two-button.png"));
            } else if (p == LcdState.PAGE_SYSTEM) {
                ImageIO.write(imgTwo, "PNG", new File(outDir, "controls-page5-expanded.png"));
            }
        }

        // Verify feedback toast rendering & long toast truncation do not crash or overflow
        LcdState toast = stock.copy();
        toast.controlsTwoButton = true;
        toast.actionFeedback = "RF LOCKS CLEARED";
        BufferedImage toastImg = render(toast);
        ImageIO.write(toastImg, "PNG", new File(outDir, "controls-feedback-toast.png"));

        LcdState longToast = stock.copy();
        longToast.controlsTwoButton = true;
        longToast.actionFeedback = "VERY LONG REMOTE CONTROLS FEEDBACK MESSAGE THAT MUST TRUNCATE";
        BufferedImage longToastImg = render(longToast);
        assertTrue(longToastImg.getWidth() == 240 && longToastImg.getHeight() == 320, "invalid toast dimensions");

        // Verify Signal-Finder renders cleanly in two-button mode
        LcdState sf = stock.copy();
        sf.controlsTwoButton = true;
        sf.signalFinder.start(120, -88.0, 16.5);
        BufferedImage sfImg = render(sf);
        ImageIO.write(sfImg, "PNG", new File(outDir, "controls-signal-finder-two-button.png"));

        // Verify accurate Smart Charging pill (CAP: OFF vs 80% CAP vs TOP-UP) and contextual footers
        LcdState capOff = stock.copy();
        capOff.enableSc = false;
        capOff.topUpActive = false;
        List<String> capOffTexts = renderTexts(capOff);
        assertTrue(capOffTexts.contains("CAP: OFF") && !capOffTexts.contains("100% CHG"),
                "expected CAP: OFF pill when smart charging disabled, got " + capOffTexts);

        LcdState capOn = stock.copy();
        capOn.enableSc = true;
        capOn.scTuisoc = 80;
        assertTrue(renderTexts(capOn).contains("80% CAP"), "expected 80% CAP pill when enabled");

        LcdState capTopUp = stock.copy();
        capTopUp.topUpActive = true;
        assertTrue(renderTexts(capTopUp).contains("TOP-UP"), "expected TOP-UP pill when top-up active");

        LcdState offTwo = stock.copy();
        offTwo.linkState = LcdState.LINK_OFFLINE;
        offTwo.controlsTwoButton = true;
        List<String> offTwoTexts = renderTexts(offTwo);
        assertTrue(offTwoTexts.contains("BOTH: OK TO RETRY :9090") && offTwoTexts.contains("BOTH: RETRY :9090"),
                "expected two-button offline CTA and footer, got " + offTwoTexts);

        LcdState otpTwo = stock.copy();
        otpTwo.controlsTwoButton = true;
        otpTwo.otpOverlayEnabled = true;
        otpTwo.otpOverlayActive = true;
        otpTwo.otpCode = "482910";
        otpTwo.otpRemainingS = 12;
        List<String> otpTwoTexts = renderTexts(otpTwo);
        assertTrue(otpTwoTexts.contains("UP/DN: DISMISS OTP") && otpTwoTexts.contains("PRESS UP/DN TO DISMISS"),
                "expected two-button OTP dismiss prompts, got " + otpTwoTexts);
    }

    private static List<String> renderTexts(LcdState s) {
        final List<String> texts = new ArrayList<>();
        final JvmSurface back = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new PixelSurface() {
            @Override public void clear(int argb) { back.clear(argb); }
            @Override public void fillRect(int x, int y, int w, int h, int argb) { back.fillRect(x, y, w, h, argb); }
            @Override public void fillRoundRect(int x, int y, int w, int h, int r, int argb) { back.fillRoundRect(x, y, w, h, r, argb); }
            @Override public void strokeRect(int x, int y, int w, int h, int sw, int argb) { back.strokeRect(x, y, w, h, sw, argb); }
            @Override public void drawLine(int x1, int y1, int x2, int y2, int sw, int argb) { back.drawLine(x1, y1, x2, y2, sw, argb); }
            @Override public int measureText(String t, int px, boolean b, boolean m) { return back.measureText(t, px, b, m); }
            @Override public void drawText(String t, int x, int y, int px, int argb, boolean b, boolean m, int align) {
                texts.add(t);
                back.drawText(t, x, y, px, argb, b, m, align);
            }
        }, s);
        return texts;
    }

    private static BufferedImage render(LcdState s) {
        JvmSurface surf = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(surf, s);
        BufferedImage img = surf.getImage();
        assertTrue(img.getWidth() == LcdRenderer.WIDTH && img.getHeight() == LcdRenderer.HEIGHT,
                "expected 240x320 render");
        return img;
    }

    private static int footerDiffPixels(BufferedImage a, BufferedImage b) {
        int diff = 0;
        for (int y = LcdRenderer.FOOTER_Y; y < LcdRenderer.HEIGHT; y++) {
            for (int x = 0; x < LcdRenderer.WIDTH; x++) {
                if (a.getRGB(x, y) != b.getRGB(x, y)) {
                    diff++;
                }
            }
        }
        return diff;
    }

    private static String readUtf8(File f) throws Exception {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static final class RecordingControlActions implements KeyStateMachine.Actions {
        int clearRfCount = 0;
        int reboots = 0;
        int sfStarts = 0;
        int sfStops = 0;
        final List<Integer> simSlots = new ArrayList<>();

        @Override public void wakeDisplay() {}
        @Override public void refreshTelemetry() {}
        @Override public void toggleSmartCharging(boolean nextEnableSc) {}
        @Override public void setDeskChargePreset(String deskPreset) {}
        @Override public void setTopUpEnabled(boolean enabled) {}
        @Override public void cycleThermalProfile(String nextProfile) {}
        @Override public void toggleTailscale(boolean nextEnable) {}
        @Override public void executeModemReset() {}
        @Override public void executeReboot() { reboots++; }
        @Override public void retryConnect() {}
        @Override public void startSignalFinder(int durationS) { sfStarts++; }
        @Override public void stopSignalFinder() { sfStops++; }
        @Override public void clearRfLocks() { clearRfCount++; }
        @Override public void switchSimSlot(int nextSlot) { simSlots.add(nextSlot); }
    }
}
