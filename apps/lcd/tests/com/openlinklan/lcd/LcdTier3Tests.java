package com.openlinklan.lcd;

import com.sun.net.httpserver.HttpServer;

import javax.imageio.ImageIO;
import java.io.File;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;

/**
 * JVM tests for Wave 3 Cellular Quota bar, Auto-SIM status,
 * WAN quality/VPN surfacing on Page 4, 5-page navigation,
 * and loopback HTTP client calls.
 */
final class LcdTier3Tests {
    private LcdTier3Tests() {}

    static void runAll(File fixturesDir, File outDir) throws Exception {
        testTier3ParsingAndStateHelpers(fixturesDir);
        testFivePageNavAndPreservedHolds();
        testLoopbackTier3HttpClient(outDir);
        testTier3HudRendering(outDir);
    }

    private static void testTier3ParsingAndStateHelpers(File fixturesDir) throws Exception {
        File autoSimFixture = new File(fixturesDir, "esim-auto-policy.json");
        File trafficFixture = new File(fixturesDir, "traffic.json");
        assertTrue(autoSimFixture.isFile(), "missing esim-auto-policy.json fixture");
        assertTrue(trafficFixture.isFile(), "missing traffic.json fixture");

        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;

        // Auto-SIM policy fixture + switch stats
        SseParser.applyAutoSimPolicyJson(readUtf8(autoSimFixture), s);
        assertTrue(s.autoSimEnabled && s.autoSimActiveSlot == 1 && s.autoSimSwitches1h == 0
                        && s.autoSimMaxSwitches1h == 2 && s.autoSimLastSwitchReason == null
                        && !s.autoSimPausedByEsimLock,
                "esim-auto-policy.json parse mismatch");

        SseParser.applyAutoSimPolicyJson("{\"config\":{\"enabled\":true,\"max_switches_per_hour\":2},"
                + "\"status\":{\"active_slot\":0,\"switches_last_hour\":1,\"dwell_remaining_s\":900,"
                + "\"last_switch_reason\":\"dead_wan\",\"paused_by_esim_lock\":true}}", s);
        assertTrue(s.autoSimEnabled && s.autoSimActiveSlot == 0 && s.autoSimSwitches1h == 1
                        && s.autoSimDwellRemainingS == 900L && "dead_wan".equals(s.autoSimLastSwitchReason)
                        && s.autoSimPausedByEsimLock,
                "Auto-SIM status update mismatch");

        // Traffic quota fixture (bytes -> MB)
        SseParser.applyTrafficJson(readUtf8(trafficFixture), s);
        assertTrue(s.hasCellularQuotaLimit(), "traffic.json must set cellular quota limits");
        assertTrue(Math.abs(s.dailyUsedMb - 2060.0) < 1.0 && Math.abs(s.dailyLimitMb - 10240.0) < 1.0,
                "daily quota MB mismatch: used=" + s.dailyUsedMb + " limit=" + s.dailyLimitMb);
        assertTrue(Math.abs(s.monthlyUsedMb - 33280.0) < 1.0 && Math.abs(s.monthlyLimitMb - 102400.0) < 1.0,
                "monthly quota MB mismatch: used=" + s.monthlyUsedMb + " limit=" + s.monthlyLimitMb);
        assertTrue(!s.isDailyQuotaPrimary(), "monthly 32.5% should be primary over daily 20.1%");
        assertTrue(Math.abs(s.getQuotaUsageRatio() - 0.325) < 0.01, "expected ~32.5% quota ratio");

        // Direct MB payload + cap_enforced_active + null limit clearing
        SseParser.applyTrafficJson("{\"cellular_quota\":{\"monthly_used_mb\":98000.0,\"monthly_limit_mb\":100000.0,"
                + "\"daily_used_mb\":9600.0,\"daily_limit_mb\":10000.0,\"cap_enforced_active\":true}}", s);
        assertTrue(s.capEnforcedActive && Math.abs(s.monthlyUsedMb - 98000.0) < 0.1
                        && Math.abs(s.monthlyLimitMb - 100000.0) < 0.1,
                "direct MB quota fields + cap_enforced_active mismatch");

        // WAN quality additive fields + WireGuard active_vpn_count
        SseParser.applyWanJson("{\"active_wan\":\"cellular\",\"failover_active\":false,"
                + "\"sources\":{\"cellular\":{\"probe_rtt_ms\":48,\"rolling_rtt_ms\":340,"
                + "\"probe_loss_pct\":18.5,\"quality_degraded\":true}}}", s);
        assertTrue(s.wanRollingRttMs == 340 && s.wanProbeRttMs == 48
                        && Math.abs(s.wanProbeLossPct - 18.5) < 0.01 && s.wanQualityDegraded
                        && s.getDisplayWanRttMs() == 340,
                "WAN quality fields mismatch");

        SseParser.applyStatusJson("{\"active_vpn_count\":1,\"tailscale_connected\":false}", s);
        assertTrue(s.activeVpnCount == 1 && s.wireguardConnected && !s.tailscaleConnected,
                "active_vpn_count=1 must enable wireguardConnected");

        // LcdState.copy() preserves Wave 3 fields
        LcdState copy = s.copy();
        assertTrue(copy.autoSimEnabled && copy.capEnforcedActive
                        && copy.wanQualityDegraded && copy.wanRollingRttMs == 340 && copy.wireguardConnected,
                "LcdState.copy() must preserve Wave 3 fields");

        // View refresh throttle policy
        assertTrue(!LcdState.shouldRefreshTier3View(LcdState.PAGE_POWER, 10_000L, 0L, false),
                "Power page must not trigger Tier 3 refresh");
        assertTrue(LcdState.shouldRefreshTier3View(LcdState.PAGE_NETWORK, 100L, 0L, false),
                "First Page 4 tick must allow refresh");
        assertTrue(!LcdState.shouldRefreshTier3View(LcdState.PAGE_NETWORK, 5099L, 100L, true),
                "Page 4 refresh under 5000ms must throttle");
        assertTrue(LcdState.shouldRefreshTier3View(LcdState.PAGE_NETWORK, 5100L, 100L, true),
                "Page 4 refresh at 5000ms must allow refresh");
        assertTrue(!LcdState.shouldRefreshTier3View(LcdState.PAGE_SIGNAL, 15099L, 100L, true),
                "Page 1 Tier 3 refresh under 15000ms must throttle");
        assertTrue(LcdState.shouldRefreshTier3View(LcdState.PAGE_SIGNAL, 15100L, 100L, true),
                "Page 1 Tier 3 refresh at 15000ms must allow refresh");
    }

    private static void testFivePageNavAndPreservedHolds() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;

        RecordingTier3Actions actions = new RecordingTier3Actions();
        KeyStateMachine km = new KeyStateMachine(s, actions);

        // Step across all 5 pages via Vol- (including Page 5 cursors 0->1->2 -> wrap to Page 1)
        for (int expectedPage = 1; expectedPage <= 4; expectedPage++) {
            shortPress(km, KeyStateMachine.KEY_VOL_DN, expectedPage * 300L);
            assertTrue(s.pageIndex == expectedPage, "expected page " + expectedPage + ", got " + s.pageIndex);
        }
        shortPress(km, KeyStateMachine.KEY_VOL_DN, 1500L);
        assertTrue(s.pageIndex == LcdState.PAGE_SYSTEM && s.page5Cursor == LcdState.OPS_REBOOT,
                "expected Page 5 cursor REBOOT");
        shortPress(km, KeyStateMachine.KEY_VOL_DN, 1800L);
        assertTrue(s.pageIndex == LcdState.PAGE_SYSTEM && s.page5Cursor == LcdState.OPS_NEXT_PAGE,
                "expected Page 5 cursor NEXT_PAGE");
        shortPress(km, KeyStateMachine.KEY_VOL_DN, 2100L);
        assertTrue(s.pageIndex == LcdState.PAGE_SIGNAL && s.page5Cursor == LcdState.OPS_MODEM_RESET,
                "expected Page 5 cursor end to wrap to Page 1");

        // Vol+ from Page 1 wraps back to Page 5 cursor 0; Vol+ from Page 5 cursor 0 goes to Page 4
        long t = 3000L;
        shortPress(km, KeyStateMachine.KEY_VOL_UP, t);
        assertTrue(s.pageIndex == LcdState.PAGE_SYSTEM && s.page5Cursor == LcdState.OPS_MODEM_RESET,
                "expected Vol+ from Page 1 to wrap to Page 5 cursor 0");
        shortPress(km, KeyStateMachine.KEY_VOL_UP, t + 300L);
        assertTrue(s.pageIndex == LcdState.PAGE_NETWORK,
                "expected Vol+ from Page 5 cursor 0 to step to Page 4");

        // Holding OPS_NEXT_PAGE on Page 5 wraps cleanly to Page 1
        s.pageIndex = LcdState.PAGE_SYSTEM;
        s.page5Cursor = LcdState.OPS_NEXT_PAGE;
        longPress(km, t + 1000L);
        assertTrue(s.pageIndex == LcdState.PAGE_SIGNAL && s.page5Cursor == LcdState.OPS_MODEM_RESET,
                "Page 5 OPS_NEXT_PAGE hold must wrap to Page 1");

        // Existing Page 1..5 holds remain preserved
        s.pageIndex = 0;
        longPress(km, t + 4000L);
        assertTrue(s.signalFinder.active && actions.signalFinderStarts == 1, "Page 1 Signal-Finder hold broken");
        shortPress(km, KeyStateMachine.KEY_VOL_DN, t + 6000L);
        assertTrue(!s.signalFinder.active, "Signal-Finder exit broken");

        s.pageIndex = 3;
        longPress(km, t + 7000L);
        assertTrue(actions.tailscaleToggles == 1, "Page 4 Tailscale hold broken");
    }

    private static void testLoopbackTier3HttpClient(File outDir) throws Exception {
        final List<String> requests = Collections.synchronizedList(new ArrayList<String>());
        final List<String> authHeaders = Collections.synchronizedList(new ArrayList<String>());
        final AtomicBoolean trafficForbidden = new AtomicBoolean(false);

        HttpServer srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = srv.getAddress().getPort();
        srv.createContext("/api/", ex -> {
            String path = ex.getRequestURI().getPath();
            String method = ex.getRequestMethod();
            if ("/api/telemetry/ingest".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
                return;
            }
            String auth = ex.getRequestHeaders().getFirst("Authorization");
            requests.add(method + " " + path);
            authHeaders.add(auth == null ? "" : auth);

            if ("/api/esim/auto-policy".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"config\":{\"enabled\":true,\"max_switches_per_hour\":2},"
                                + "\"status\":{\"active_slot\":1,\"switches_last_hour\":1,"
                                + "\"dwell_remaining_s\":600,\"last_switch_reason\":\"poor_rf\","
                                + "\"paused_by_esim_lock\":false}}");
            } else if ("/api/traffic".equals(path)) {
                if (trafficForbidden.get()) {
                    LcdRegressionTests.writeJson(ex, 403, "{\"error\":\"forbidden\"}");
                } else {
                    LcdRegressionTests.writeJson(ex, 200,
                            "{\"cellular_quota\":{\"monthly_used_bytes\":53687091200,"
                                    + "\"monthly_limit_bytes\":107374182400,"
                                    + "\"daily_used_bytes\":2147483648,"
                                    + "\"daily_limit_bytes\":10737418240,"
                                    + "\"cap_enforced_active\":false}}");
                }
            } else if ("/api/wan".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"active_wan\":\"cellular\",\"failover_active\":false,"
                                + "\"sources\":{\"cellular\":{\"probe_rtt_ms\":42,\"rolling_rtt_ms\":185,"
                                + "\"probe_loss_pct\":2.5,\"quality_degraded\":false}}}");
            } else if ("/api/status".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"version\":\"1.3.1\",\"active_slot\":\"a\",\"active_vpn_count\":1,"
                                + "\"tailscale_connected\":true,\"lan_ip\":\"192.168.43.1\"}");
            } else {
                LcdRegressionTests.writeJson(ex, 200, "{}");
            }
        });
        srv.start();

        try {
            File dir = new File(outDir, ".tier3-http-test");
            dir.mkdirs();
            Files.write(new File(dir, "lcd.token").toPath(), "lcd-tier3-tok".getBytes(StandardCharsets.UTF_8));
            LcdState st = new LcdState();
            LcdClient client = new LcdClient(st, LcdTestSupport.memoryOtpStore(), () -> {},
                    "http://127.0.0.1:" + port, dir);

            client.refreshAllSync();
            assertTrue(requests.contains("GET /api/esim/auto-policy"), "refreshAllSync must fetch auto-policy");
            assertTrue(requests.contains("GET /api/traffic"), "refreshAllSync must fetch traffic");
            assertTrue(st.autoSimEnabled && st.autoSimActiveSlot == 1 && st.autoSimSwitches1h == 1
                            && "poor_rf".equals(st.autoSimLastSwitchReason),
                    "refreshAllSync must hydrate auto-policy");
            assertTrue(Math.abs(st.monthlyUsedMb - 51200.0) < 1.0 && Math.abs(st.monthlyLimitMb - 102400.0) < 1.0,
                    "refreshAllSync must hydrate cellular quota");
            assertTrue(st.wanRollingRttMs == 185 && !st.wanQualityDegraded && st.wireguardConnected,
                    "refreshAllSync must hydrate WAN RTT and VPN count");
            assertTrue(authHeaders.contains("Bearer lcd-tier3-tok"), "requests must send Bearer lcd.token");

            // Graceful 403 on /api/traffic must not break fetchTier3TelemetrySync
            trafficForbidden.set(true);
            assertTrue(client.fetchTier3TelemetrySync(), "fetchTier3TelemetrySync must still succeed on 403 traffic");
            assertTrue(st.autoSimEnabled && st.wanRollingRttMs == 185,
                    "403 traffic must preserve other hydrated Tier 3 state");
        } finally {
            srv.stop(0);
        }
    }

    private static void testTier3HudRendering(File outDir) throws Exception {
        // Page 1: Quota strip (amber near cap) + AUTO-SIM + TS/DoH pills
        LcdState p1 = baseLiveState();
        p1.pageIndex = LcdState.PAGE_SIGNAL;
        p1.autoSimEnabled = true;
        p1.monthlyUsedMb = 82.0 * 1024.0;
        p1.monthlyLimitMb = 100.0 * 1024.0;
        p1.capEnforcedActive = false;

        List<String> p1Texts = new ArrayList<>();
        JvmSurface p1Surf = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new TextCapturingSurface(p1Surf, p1Texts), p1);
        assertTrue(p1Texts.contains("AUTO-SIM"), "Page 1 missing AUTO-SIM badge: " + p1Texts);
        assertTrue(p1Texts.contains("TS: ON") && p1Texts.contains("DoH: ON"),
                "Page 1 missing TS/DoH pills: " + p1Texts);
        assertTrue(p1Texts.contains("DATA 82.0/100G") && p1Texts.contains("82%"),
                "Page 1 missing cellular quota strip: " + p1Texts);
        ImageIO.write(p1Surf.getImage(), "PNG", new File(outDir, "check-page1-tier3.png"));

        // Page 1: Cap enforced active + WireGuard-only pill
        LcdState p1Cap = p1.copy();
        p1Cap.capEnforcedActive = true;
        p1Cap.tailscaleConnected = false;
        p1Cap.wireguardConnected = true;
        List<String> p1CapTexts = new ArrayList<>();
        LcdRenderer.render(new TextCapturingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT), p1CapTexts), p1Cap);
        assertTrue(p1CapTexts.contains("CAP!") && p1CapTexts.contains("WG: ON"),
                "Page 1 cap enforced must show CAP! and WG: ON: " + p1CapTexts);

        // Page 4: Network with rolling_rtt_ms + DEGRADED + WireGuard + Tailscale (no SCENE row)
        LcdState p4 = p1.copy();
        p4.pageIndex = LcdState.PAGE_NETWORK;
        p4.wanRollingRttMs = 340;
        p4.wanQualityDegraded = true;
        p4.tailscaleConnected = true;
        p4.wireguardConnected = true;
        List<String> p4Texts = new ArrayList<>();
        JvmSurface p4Surf = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new TextCapturingSurface(p4Surf, p4Texts), p4);
        assertTrue(p4Texts.contains("340ms") && p4Texts.contains("DEGRADED"),
                "Page 4 missing WAN quality badges: " + p4Texts);
        assertTrue(p4Texts.contains("TS + WG"), "Page 4 missing combined VPN status: " + p4Texts);
        assertTrue(!p4Texts.contains("SCENE"), "Page 4 must not render legacy SCENE row: " + p4Texts);
        assertTrue(p4Texts.contains("NEXT | HOLD: TAILSCALE"), "Page 4 footer hint must stay Tailscale: " + p4Texts);
        ImageIO.write(p4Surf.getImage(), "PNG", new File(outDir, "check-page4-tier3.png"));
    }

    private static LcdState baseLiveState() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        s.carrierName = "TestCarrier 5G";
        s.networkMode = "5G NR SA";
        s.caSummary = "n78 100 MHz + n41 60 MHz";
        s.primaryBand = "n78";
        s.signalQuality = "strong";
        s.rsrp = -84.0;
        s.sinr = 18.5;
        s.dlMbps = 148.4;
        s.ulMbps = 32.1;
        s.simSlot = 1;
        s.batteryPct = 80;
        s.enableSc = true;
        s.scTuisoc = 80;
        s.wifiClients = 1;
        s.usbClients = 1;
        s.clientsTotal = 2;
        s.wanIp = "10.128.44.9";
        s.tailscaleConnected = true;
        s.tailscaleIp = "100.64.0.42";
        s.dohEnabled = true;
        return s;
    }

    private static void shortPress(KeyStateMachine km, int key, long downMs) {
        km.onCustomKey(key, "down", true, downMs);
        km.onCustomKey(key, "up", true, downMs + 80L);
    }

    private static void longPress(KeyStateMachine km, long downMs) {
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, downMs);
        km.tick(downMs + 800L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, downMs + 1600L);
    }

    private static String readUtf8(File f) throws Exception {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static final class RecordingTier3Actions implements KeyStateMachine.Actions {
        int signalFinderStarts = 0;
        int tailscaleToggles = 0;

        @Override public void wakeDisplay() {}
        @Override public void refreshTelemetry() {}
        @Override public void toggleSmartCharging(boolean nextEnableSc) {}
        @Override public void setDeskChargePreset(String deskPreset) {}
        @Override public void setTopUpEnabled(boolean enabled) {}
        @Override public void cycleThermalProfile(String nextProfile) {}
        @Override public void toggleTailscale(boolean nextEnable) { tailscaleToggles++; }
        @Override public void executeModemReset() {}
        @Override public void executeReboot() {}
        @Override public void retryConnect() {}
        @Override public void startSignalFinder(int durationS) { signalFinderStarts++; }
        @Override public void stopSignalFinder() {}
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
