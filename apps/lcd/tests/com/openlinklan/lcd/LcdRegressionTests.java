package com.openlinklan.lcd;

import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import org.json.JSONArray;
import org.json.JSONObject;

import javax.imageio.ImageIO;
import java.awt.image.BufferedImage;
import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.regex.Pattern;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;
import static com.openlinklan.lcd.LcdTestSupport.waitUntil;

/**
 * JVM regression tests for LcdState defaults, free-RAM throttle policy,
 * QrMatrix caching + oversized-payload fallback, and LcdClient SSE restart generation guard.
 */
final class LcdRegressionTests {
    private LcdRegressionTests() {}

    static void runAll(File outDir) throws Exception {
        testDefaultEnableScAndCopy();
        testDynamicConsoleUrlDohPortAndDefaults();
        testWanParsingAndBadgeRendering();
        testCellularWanBadgeMatchesNetworkMode();
        testFreeRamThrottlePolicy();
        testQrCacheAndOversizedFallback(outDir);
        testSseRestartGenerationGuard(outDir);
        testLcdTelemetryTraceparentBatchAndRedaction(outDir);
        testLcdTelemetryFlushAsyncQueuesFollowUp();
        testFaultToleranceAndMutationBoundaries(outDir);
        LcdDiagnosticsTests.runAll(outDir);
    }

    private static void testDefaultEnableScAndCopy() {
        LcdState s = new LcdState();
        assertTrue(!s.enableSc, "LcdState.enableSc must default to false");
        assertTrue(!s.copy().enableSc, "LcdState.copy() must preserve enableSc=false");
        s.enableSc = true;
        s.activeWan = "ethernet";
        s.wanFailoverActive = true;
        s.captivePortalActive = true;
        s.ethernetRole = "lan_tether";
        s.wifiWanSsid = "LobbyWiFi";
        s.quietAp = true;
        s.thermals.add(new LcdState.ThermalEntry("cpu", "CPU", 50.0, "normal"));
        LcdState c = s.copy();
        assertTrue(c.enableSc, "LcdState.copy() must preserve enableSc=true");
        assertTrue("ethernet".equals(c.activeWan) && c.wanFailoverActive && c.captivePortalActive
                        && "lan_tether".equals(c.ethernetRole) && "LobbyWiFi".equals(c.wifiWanSsid) && c.quietAp,
                "LcdState.copy() must preserve all WAN fields");
        assertTrue(c.thermals.size() == 1, "LcdState.copy() must copy thermals entries");
        c.thermals.clear();
        assertTrue(s.thermals.size() == 1, "LcdState.copy() must clone thermals list");
    }

    private static void testDynamicConsoleUrlDohPortAndDefaults() {
        LcdState fresh = new LcdState();
        assertTrue(fresh.getWebConsoleUrl().isEmpty(), "fresh LcdState must not hardcode a LAN console URL");
        assertTrue(fresh.wifiSsid.isEmpty() && fresh.wifiChannel == 0 && fresh.wifiBand.isEmpty(),
                "fresh LcdState must not hardcode Wi-Fi SSID/channel/band");
        assertTrue(fresh.lanIp.isEmpty() && fresh.usbIp.isEmpty(),
                "fresh LcdState must not hardcode LAN/USB IPs");
        assertTrue(fresh.version.isEmpty() && fresh.activeSlot.isEmpty() && fresh.dohPort == 0,
                "fresh LcdState must not hardcode agent version, active slot, or DoH port");

        // Dynamic derivation from lanIp + agentPort
        fresh.lanIp = "10.99.0.1";
        assertTrue("http://10.99.0.1:9090".equals(fresh.getWebConsoleUrl()),
                "webConsoleUrl must derive from lanIp + default port, got " + fresh.getWebConsoleUrl());
        SseParser.applyStatusJson("{\"lan_ip\":\"172.16.8.1\",\"agent_port\":8443}", fresh);
        assertTrue("http://172.16.8.1:8443".equals(fresh.getWebConsoleUrl()),
                "webConsoleUrl must update from lan_ip + agent_port, got " + fresh.getWebConsoleUrl());
        SseParser.applyStatusJson("{\"lan_ip\":\"172.16.8.1\",\"web_console_url\":\"https://router.local:9443\"}", fresh);
        assertTrue("https://router.local:9443".equals(fresh.getWebConsoleUrl()),
                "explicit web_console_url must take precedence, got " + fresh.getWebConsoleUrl());

        // Offline screen renders custom apiEndpoint/apiPort set by LcdClient
        LcdState cliState = new LcdState();
        new LcdClient(cliState, LcdTestSupport.memoryOtpStore(), () -> {},
                "http://127.0.0.1:19123", new File("."), "1.1.0");
        assertTrue("127.0.0.1:19123".equals(cliState.getApiEndpoint()) && cliState.getApiPort() == 19123,
                "LcdClient must populate apiEndpoint/apiPort from baseUrl");
        assertTrue(cliState.agentPort == LcdState.DEFAULT_AGENT_PORT,
                "LcdClient loopback test port must not clobber LAN web console agentPort");
        cliState.linkState = LcdState.LINK_OFFLINE;
        RecordingSurface rsOff = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsOff, cliState);
        assertTrue(rsOff.drawnTexts.contains("127.0.0.1:19123 unreachable")
                        && rsOff.drawnTexts.contains("--  --")
                        && rsOff.drawnTexts.contains("HOLD " + KeyStateMachine.holdDurationLabel() + " TO RETRY :19123")
                        && rsOff.drawnTexts.contains("HOLD: RETRY :19123"),
                "offline screen must display live apiEndpoint/apiPort and empty slot fallback, got " + rsOff.drawnTexts);

        // DoH port parsing (IPv4 and IPv6)
        SseParser.applyDohJson("{\"enabled\":true,\"listen_addr\":\"0.0.0.0:5359\"}", fresh);
        assertTrue(fresh.dohEnabled && fresh.dohPort == 5359, "expected DoH IPv4 port 5359");
        SseParser.applyDohJson("{\"enabled\":false,\"listen_addr\":\"[::]:5360\"}", fresh);
        assertTrue(!fresh.dohEnabled && fresh.dohPort == 5360, "expected DoH IPv6 port 5360");
        fresh.linkState = LcdState.LINK_LIVE;
        fresh.pageIndex = LcdState.PAGE_NETWORK;
        RecordingSurface rsNet = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsNet, fresh);
        assertTrue(rsNet.drawnTexts.contains("DoH (:5360)"),
                "Page 4 must render dynamic DoH port, got " + rsNet.drawnTexts);

        // Page 2 empty defaults show "--" and "Wi-Fi" instead of hardcoded SSID/channel/band/URL
        LcdState emptyWifi = new LcdState();
        emptyWifi.linkState = LcdState.LINK_LIVE;
        emptyWifi.pageIndex = 1;
        emptyWifi.wifiQrMode = LcdState.WIFI_MODE_WEB_QR;
        RecordingSurface rsWifi = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsWifi, emptyWifi);
        assertTrue(rsWifi.drawnTexts.contains("NO CONSOLE URL")
                        && rsWifi.drawnTexts.contains("WAITING FOR LAN IP")
                        && rsWifi.drawnTexts.contains("Wi-Fi  CH --")
                        && !rsWifi.drawnTexts.contains("open-linklan"),
                "Page 2 unhydrated WEB_QR state must render neutral fallbacks, got " + rsWifi.drawnTexts);

        emptyWifi.wifiQrMode = LcdState.WIFI_MODE_JOIN_QR;
        RecordingSurface rsJoin = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsJoin, emptyWifi);
        assertTrue(rsJoin.drawnTexts.contains("NO WIFI SSID")
                        && rsJoin.drawnTexts.contains("WAITING FOR SOFTAP"),
                "Page 2 unhydrated JOIN_QR state must render NO WIFI SSID card, got " + rsJoin.drawnTexts);

        LcdState emptySys = new LcdState();
        emptySys.linkState = LcdState.LINK_LIVE;
        emptySys.pageIndex = LcdState.PAGE_SYSTEM;
        RecordingSurface rsSys = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsSys, emptySys);
        assertTrue(rsSys.drawnTexts.contains("SLOT --"),
                "Page 5 unhydrated activeSlot must render SLOT --, got " + rsSys.drawnTexts);
        emptySys.activeSlot = null;
        RecordingSurface rsSysNull = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsSysNull, emptySys);
        assertTrue(rsSysNull.drawnTexts.contains("SLOT --"),
                "Page 5 null activeSlot must render SLOT --, got " + rsSysNull.drawnTexts);

        // Word-boundary SA matching in compactCellularBadge / compactRat
        assertTrue("CELL".equals(LcdRenderer.compactCellularBadge("Satellite")),
                "Satellite must not match SA as 5G");
        assertTrue("5G".equals(LcdRenderer.compactCellularBadge("sa")),
                "lowercase standalone sa must match 5G");
        assertTrue("5G SA".equals(LcdRenderer.compactRat("5g sa")),
                "lowercase 5g sa must format as 5G SA");
        assertTrue("NO SVC".equals(LcdRenderer.compactRat("No Service"))
                        && "NO SVC".equals(LcdRenderer.compactRat("--")),
                "No Service and -- must format as NO SVC");
    }

    private static void testWanParsingAndBadgeRendering() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        SseParser.applySseFrame("30", "WanState",
                "{\"type\":\"WanState\",\"data\":{\"active_wan\":\"wifi\",\"failover_active\":true,"
                        + "\"ethernet_role\":\"wan\",\"captive_state\":\"detected\","
                        + "\"wifi_wan_ssid\":\"CafeNet\",\"quiet_ap\":false}}", s);
        assertTrue("wifi".equals(s.activeWan) && s.wanFailoverActive && s.captivePortalActive
                        && "CafeNet".equals(s.wifiWanSsid) && !s.quietAp,
                "WanState detected frame mismatch");

        // Unknown enums must fall back safely without throwing; assist_active keeps captive true.
        SseParser.applySseFrame("31", "WanState",
                "{\"type\":\"WanState\",\"data\":{\"active_wan\":\"satellite\",\"captive_state\":\"assist_active\","
                        + "\"ethernet_role\":\"lan_tether\",\"quiet_ap\":true}}", s);
        assertTrue("wifi".equals(s.activeWan) && s.captivePortalActive
                        && "lan_tether".equals(s.ethernetRole) && s.quietAp
                        && "CafeNet".equals(s.wifiWanSsid),
                "WanState unknown enum/assist_active handling mismatch");

        // Explicit null clears SSID; clear turns captive off.
        SseParser.applySseFrame("32", "WanState",
                "{\"type\":\"WanState\",\"data\":{\"active_wan\":\"none\",\"failover_active\":false,"
                        + "\"captive_state\":\"clear\",\"wifi_wan_ssid\":null}}", s);
        assertTrue("none".equals(s.activeWan) && !s.wanFailoverActive && !s.captivePortalActive
                        && s.wifiWanSsid == null,
                "WanState clear/null handling mismatch");

        // Additive RouterStatus fields apply when present and do not clobber when omitted.
        SseParser.applyStatusJson("{\"active_wan\":\"ethernet\",\"wan_failover_active\":true,"
                + "\"captive_portal_active\":true,\"ethernet_role\":\"wan\",\"wifi_wan_ssid\":\"Airport\"}", s);
        assertTrue("ethernet".equals(s.activeWan) && s.wanFailoverActive && s.captivePortalActive
                        && "wan".equals(s.ethernetRole) && "Airport".equals(s.wifiWanSsid),
                "applyStatusJson additive WAN fields failed");
        SseParser.applyStatusJson("{\"version\":\"1.0.1\"}", s);
        assertTrue("ethernet".equals(s.activeWan) && "Airport".equals(s.wifiWanSsid),
                "omitted WAN fields in status JSON must preserve existing state");

        // Verify badge labels rendered on Page 1 and Quiet AP on Page 4.
        LcdState renderState = new LcdState();
        renderState.linkState = LcdState.LINK_LIVE;
        renderState.pageIndex = 0;
        renderState.activeWan = "wifi";
        renderState.wanFailoverActive = true;
        renderState.captivePortalActive = true;
        renderState.wifiWanSsid = "VeryLongHotelGuestNetworkSSID_5G";
        RecordingSurface rs = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rs, renderState);
        assertTrue(rs.drawnTexts.contains("WiFi") && rs.drawnTexts.contains("FB") && rs.drawnTexts.contains("CP"),
                "Expected WiFi, FB, CP badges on Page 1, got " + rs.drawnTexts);

        renderState.activeWan = "none";
        renderState.wanFailoverActive = false;
        renderState.captivePortalActive = false;
        RecordingSurface rsNone = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsNone, renderState);
        assertTrue(rsNone.drawnTexts.contains("NO WAN"),
                "Expected NO WAN badge on Page 1, got " + rsNone.drawnTexts);

        renderState.pageIndex = 3;
        renderState.quietAp = true;
        RecordingSurface rsNet = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsNet, renderState);
        assertTrue(rsNet.drawnTexts.contains("AP Off") && rsNet.drawnTexts.contains("WAN (NONE)"),
                "Expected Quiet AP and WAN (NONE) on Page 4, got " + rsNet.drawnTexts);
    }

    private static void testCellularWanBadgeMatchesNetworkMode() {
        LcdState lte = new LcdState();
        lte.linkState = LcdState.LINK_LIVE;
        lte.pageIndex = 0;
        lte.activeWan = "cellular";
        lte.carrierName = "TestCarrier";
        lte.networkMode = "LTE";
        lte.caSummary = "B12 + B66";
        lte.primaryBand = "B12";
        RecordingSurface rsLte = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsLte, lte);
        assertTrue(!rsLte.drawnTexts.contains("5G"),
                "LTE Page 1 must not show hardcoded 5G WAN badge, got " + rsLte.drawnTexts);
        int lteCount = 0;
        for (String t : rsLte.drawnTexts) {
            if ("LTE".equals(t)) {
                lteCount++;
            }
        }
        assertTrue(lteCount >= 2,
                "LTE Page 1 must show LTE in header and cellular WAN badge, got " + rsLte.drawnTexts);

        lte.pageIndex = 3;
        RecordingSurface rsLteNet = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsLteNet, lte);
        assertTrue(rsLteNet.drawnTexts.contains("WAN (LTE)"),
                "LTE Page 4 must show WAN (LTE), got " + rsLteNet.drawnTexts);

        LcdState nrSa = lte.copy();
        nrSa.pageIndex = 0;
        nrSa.networkMode = "5G NR SA";
        nrSa.caSummary = "n78 100 MHz";
        RecordingSurface rsSa = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsSa, nrSa);
        assertTrue(rsSa.drawnTexts.contains("5G SA") && rsSa.drawnTexts.contains("5G"),
                "5G SA Page 1 must show 5G SA header and 5G badge, got " + rsSa.drawnTexts);

        LcdState nrNsa = lte.copy();
        nrNsa.pageIndex = 0;
        nrNsa.networkMode = "5G NSA";
        RecordingSurface rsNsa = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsNsa, nrNsa);
        assertTrue(rsNsa.drawnTexts.contains("5G NSA") && rsNsa.drawnTexts.contains("5G"),
                "5G NSA Page 1 must show 5G NSA header and 5G badge, got " + rsNsa.drawnTexts);

        LcdState legacy3g = lte.copy();
        legacy3g.pageIndex = 0;
        legacy3g.networkMode = "3G";
        RecordingSurface rs3g = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rs3g, legacy3g);
        assertTrue(!rs3g.drawnTexts.contains("5G"),
                "3G Page 1 must not show 5G badge, got " + rs3g.drawnTexts);

        LcdState noSvc = lte.copy();
        noSvc.pageIndex = 0;
        noSvc.networkMode = "No Service";
        RecordingSurface rsNoSvc = new RecordingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT));
        LcdRenderer.render(rsNoSvc, noSvc);
        assertTrue(rsNoSvc.drawnTexts.contains("CELL") && !rsNoSvc.drawnTexts.contains("5G"),
                "No Service cellular Page 1 must show CELL instead of 5G, got " + rsNoSvc.drawnTexts);
    }

    private static void testFreeRamThrottlePolicy() {
        for (int page = 0; page < LcdState.PAGE_COUNT; page++) {
            if (page == LcdState.PAGE_SYSTEM) {
                continue;
            }
            assertTrue(!LcdState.shouldRefreshFreeRam(page, 10000L, 0L, false),
                    "Free RAM must not refresh on page " + page);
            assertTrue(!LcdState.shouldRefreshFreeRam(page, 10000L, 0L, true),
                    "Free RAM must not refresh on page " + page + " even after interval");
        }
        assertTrue(LcdState.shouldRefreshFreeRam(LcdState.PAGE_SYSTEM, 50L, 0L, false),
                "First refresh on system page must be allowed");
        assertTrue(!LcdState.shouldRefreshFreeRam(LcdState.PAGE_SYSTEM, 100L, 50L, true),
                "50ms tick on system page must be throttled");
        assertTrue(!LcdState.shouldRefreshFreeRam(LcdState.PAGE_SYSTEM, 1049L, 50L, true),
                "999ms after refresh on system page must still be throttled");
        assertTrue(LcdState.shouldRefreshFreeRam(LcdState.PAGE_SYSTEM, 1050L, 50L, true),
                "1000ms after refresh on system page must allow refresh");
    }

    private static void testQrCacheAndOversizedFallback(File outDir) throws Exception {
        String p1 = QrMatrix.formatWifiPayload("CacheTest", "secret1234", false);
        QrMatrix m1 = QrMatrix.encode(p1);
        QrMatrix m2 = QrMatrix.encode(p1);
        assertTrue(m1 == m2, "QrMatrix.encode must return cached instance for identical payload");
        assertTrue(QrMatrix.hasCachedEntry(), "QrMatrix cache must hold last encoded entry");

        QrMatrix.clearCache();
        assertTrue(!QrMatrix.hasCachedEntry(), "QrMatrix.clearCache must release cached entry");
        QrMatrix mRebuilt = QrMatrix.encode(p1);
        assertTrue(mRebuilt != m1 && mRebuilt.size == m1.size,
                "QrMatrix.encode must lazily rebuild identical matrix after clearCache");
        for (int y = 0; y < m1.size; y++) {
            for (int x = 0; x < m1.size; x++) {
                assertTrue(mRebuilt.get(x, y) == m1.get(x, y), "rebuilt QR module mismatch at " + x + "," + y);
            }
        }

        QrMatrix m3 = QrMatrix.encode("http://192.168.43.1:9090");
        assertTrue(m3 != m1, "QrMatrix.encode must recompute for a different payload");

        // 32-byte SSID + 63-byte passphrase packed with escapable Wi-Fi QR characters (\ ; , : ")
        String longSsid = repeat(";:,\"\\;:,", 4);
        String longPass = repeat("\\;:,\"\\;", 9);
        assertTrue(longSsid.getBytes(StandardCharsets.UTF_8).length == 32, "expected 32-byte SSID");
        assertTrue(longPass.getBytes(StandardCharsets.UTF_8).length == 63, "expected 63-byte passphrase");

        String oversized = QrMatrix.formatWifiPayload(longSsid, longPass, true);
        assertTrue(oversized.getBytes(StandardCharsets.UTF_8).length > 154,
                "expected escaped Wi-Fi QR payload > 154 bytes, got " + oversized.length());

        boolean threw = false;
        try {
            QrMatrix.encode(oversized);
        } catch (IllegalArgumentException expected) {
            threw = true;
        }
        assertTrue(threw, "QrMatrix.encode must throw IllegalArgumentException for >154-byte payload");

        LcdState st = new LcdState();
        st.linkState = LcdState.LINK_LIVE;
        st.pageIndex = 1;
        st.wifiQrMode = LcdState.WIFI_MODE_JOIN_QR;
        st.wifiSsid = longSsid;
        st.wifiPassphrase = longPass;
        st.wifiHidden = true;

        JvmSurface backing = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        RecordingSurface surface = new RecordingSurface(backing);
        LcdRenderer.render(surface, st);
        assertTrue(surface.drawnTexts.contains("QR TOO LONG")
                        && surface.drawnTexts.contains("LIMIT >" + QrMatrix.MAX_BYTE_LENGTH + "B"),
                "Oversized QR payload must render QR TOO LONG fallback card, got " + surface.drawnTexts);
        BufferedImage img = backing.getImage();
        assertTrue(img.getWidth() == 240 && img.getHeight() == 320, "expected 240x320 fallback image");
        ImageIO.write(img, "PNG", new File(outDir, "page2-qr-too-long.png"));
    }

    private static void testSseRestartGenerationGuard(File outDir) throws Exception {
        final AtomicBoolean running = new AtomicBoolean(true);
        final AtomicInteger activeSse = new AtomicInteger(0);
        final AtomicInteger totalSseConnects = new AtomicInteger(0);
        final List<Socket> openSockets = new ArrayList<>();

        final ServerSocket server = new ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"));
        final int port = server.getLocalPort();
        Thread acceptThread = new Thread(() -> {
            while (running.get()) {
                try {
                    Socket sock = server.accept();
                    synchronized (openSockets) {
                        openSockets.add(sock);
                    }
                    Thread handler = new Thread(
                            () -> handleMockHttp(sock, running, activeSse, totalSseConnects), "lcd-test-http");
                    handler.setDaemon(true);
                    handler.start();
                } catch (Throwable ignored) {
                    break;
                }
            }
        }, "lcd-test-accept");
        acceptThread.setDaemon(true);
        acceptThread.start();

        File emptyDir = new File(outDir, ".sse-test-data");
        emptyDir.mkdirs();
        LcdClient client = new LcdClient(
                new LcdState(), LcdTestSupport.memoryOtpStore(), () -> {}, "http://127.0.0.1:" + port, emptyDir);
        client.sseReconnectBackoffMs = 50L;

        try {
            client.startSse();
            waitUntil("first SSE subscriber", 4000L, () -> totalSseConnects.get() >= 1 && activeSse.get() == 1);

            // Back-to-back stopSse() + startSse() must retire the old generation cleanly.
            client.stopSse();
            client.startSse();

            waitUntil("second SSE subscriber", 4000L, () -> totalSseConnects.get() >= 2 && activeSse.get() == 1);

            // A stale generation invoked while sseWanted==true must exit immediately without connecting.
            int connectsBeforeStale = totalSseConnects.get();
            client.runSseLoop(0L);
            assertTrue(totalSseConnects.get() == connectsBeforeStale,
                    "Stale SSE generation must not open a new connection");

            // Rapid restart burst must still leave only a single active subscriber.
            final int connectsBeforeBurst = totalSseConnects.get();
            for (int i = 0; i < 4; i++) {
                client.stopSse();
                client.startSse();
            }

            waitUntil("single subscriber after burst", 4000L, () ->
                    totalSseConnects.get() > connectsBeforeBurst
                            && activeSse.get() == 1
                            && countLiveThreads("linklan-lcd-sse") == 1);

            int connectsAfterBurst = totalSseConnects.get();
            // Wait well past the configured 50ms reconnect backoff so any leaked old thread would reconnect.
            Thread.sleep(160L);
            assertTrue(activeSse.get() == 1,
                    "Expected exactly 1 active SSE subscriber after restart, got " + activeSse.get());
            assertTrue(totalSseConnects.get() == connectsAfterBurst,
                    "Expected no zombie reconnects after restart burst: before="
                            + connectsAfterBurst + " after=" + totalSseConnects.get());
            assertTrue(countLiveThreads("linklan-lcd-sse") == 1,
                    "Expected 1 live linklan-lcd-sse thread, got " + countLiveThreads("linklan-lcd-sse"));

            client.stopSse();
            waitUntil("SSE teardown", 3000L,
                    () -> activeSse.get() == 0 && countLiveThreads("linklan-lcd-sse") == 0);
        } finally {
            client.stopSse();
            running.set(false);
            try { server.close(); } catch (Throwable ignored) {}
            synchronized (openSockets) {
                for (Socket s : openSockets) {
                    try { s.close(); } catch (Throwable ignored) {}
                }
            }
        }
    }

    private static void testLcdTelemetryTraceparentBatchAndRedaction(File outDir) throws Exception {
        final Pattern tpPattern = Pattern.compile("^00-[0-9a-f]{32}-[0-9a-f]{16}-01$");
        final String testToken = "lcd-unit-test-bearer";
        final List<String> seenTraceparents = Collections.synchronizedList(new ArrayList<String>());
        final List<String> ingestAuthHeaders = Collections.synchronizedList(new ArrayList<String>());
        final List<String> ingestBodies = Collections.synchronizedList(new ArrayList<String>());
        final AtomicBoolean returnDisabled = new AtomicBoolean(false);
        final AtomicBoolean obsEnabled = new AtomicBoolean(true);

        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = server.getAddress().getPort();
        server.createContext("/api/", ex -> {
            String path = ex.getRequestURI().getPath();
            String body = readStreamUtf8(ex.getRequestBody());
            if ("/api/telemetry/ingest".equals(path)) {
                String auth = ex.getRequestHeaders().getFirst("Authorization");
                ingestAuthHeaders.add(auth == null ? "" : auth);
                ingestBodies.add(body);
                String resp = returnDisabled.get()
                        ? "{\"enabled\":false,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}"
                        : "{\"enabled\":true,\"accepted_spans\":1,\"accepted_logs\":1,\"dropped\":0}";
                writeJson(ex, 200, resp);
                return;
            }
            String tp = ex.getRequestHeaders().getFirst("traceparent");
            seenTraceparents.add(tp == null ? "" : tp);
            if ("/api/settings/observability".equals(path)) {
                writeJson(ex, 200, "{\"enabled\":" + obsEnabled.get() + "}");
            } else {
                writeJson(ex, 200, "{}");
            }
        });
        server.start();

        File dataDir = new File(outDir, ".otel-test-data");
        dataDir.mkdirs();
        Files.write(new File(dataDir, "lcd.token").toPath(), testToken.getBytes(StandardCharsets.UTF_8));
        LcdState st = new LcdState();
        LcdClient client = new LcdClient(
                st, LcdTestSupport.memoryOtpStore(), () -> {}, "http://127.0.0.1:" + port, dataDir);

        try {
            client.refreshAllSync();
            waitUntil("initial telemetry batch", 4000L,
                    () -> !ingestBodies.isEmpty()
                            && client.telemetry.pendingCount() == 0
                            && countLiveThreads("linklan-lcd-otel") == 0);
            assertTrue(seenTraceparents.size() >= 6, "expected >=6 traced GET requests, got " + seenTraceparents.size());
            for (String tp : seenTraceparents) {
                assertTrue(tpPattern.matcher(tp).matches(), "invalid W3C traceparent: " + tp);
                assertTrue(!tp.contains("00000000000000000000000000000000"), "zero trace_id in " + tp);
            }
            assertTrue(("Bearer " + testToken).equals(ingestAuthHeaders.get(0)),
                    "expected Bearer auth header on ingest, got " + ingestAuthHeaders.get(0));
            String firstBatch = ingestBodies.get(0);
            JSONObject parsed = new JSONObject(firstBatch);
            assertTrue("lcd".equals(parsed.optString("source", "")), "expected source=lcd");
            assertTrue("unknown".equals(parsed.optString("app_version", "")), "expected app_version=unknown");
            JSONArray spans = parsed.optJSONArray("spans");
            assertTrue(spans != null && spans.length() > 0, "expected spans in initial batch");
            assertTrue(firstBatch.contains("/api/status"), "expected /api/status span in batch");
            assertTrue(!firstBatch.contains("/api/telemetry/ingest"), "ingest must never recurse into batch");

            // Redaction, truncation, and ingest self-exclusion.
            int beforeRedact = ingestBodies.size();
            String leaky = "token=fakeTok123 password=fakePass456 secret=fakeSec789 passphrase=fakeWifiPsk "
                    + "authorization: Bearer fakeBearerVal imei=fakeImeiVal iccid=fakeIccidVal "
                    + "eid=fakeEidVal llk_dummyKey " + repeat("x", 2200);
            client.recordLog("info", leaky, "test");
            client.telemetry.recordApiSpan(
                    client.telemetry.newTraceContext(), "POST", "/api/telemetry/ingest", 200, 1000L, 2000L, null);
            client.telemetry.flushSync();
            assertTrue(ingestBodies.size() == beforeRedact + 1, "expected redaction batch POST");
            String redactedBatch = ingestBodies.get(beforeRedact);
            String[] forbidden = {
                "fakeTok123", "fakePass456", "fakeSec789", "fakeWifiPsk",
                "fakeBearerVal", "fakeImeiVal", "fakeIccidVal", "fakeEidVal",
                "llk_dummyKey", "dummyKey", "/api/telemetry/ingest"
            };
            for (String bad : forbidden) {
                assertTrue(!redactedBatch.contains(bad), "redacted batch leaked: " + bad);
            }
            JSONObject rp = new JSONObject(redactedBatch);
            JSONArray rlogs = rp.optJSONArray("logs");
            assertTrue(rlogs != null && rlogs.length() == 1, "expected 1 redacted log");
            String rbody = rlogs.getJSONObject(0).optString("body", "");
            assertTrue(rbody.contains("[REDACTED]"), "expected [REDACTED] marker in log body");
            assertTrue(rbody.length() > 1024 && rbody.length() <= 2048,
                    "expected log body truncated to (1024..2048], got " + rbody.length());
            String sid = rlogs.getJSONObject(0).getJSONObject("attributes").optString("session.id", "");
            assertTrue(Pattern.matches("^lcd-[0-9a-f]{12}$", sid), "invalid session.id: " + sid);
            JSONArray rspans = rp.optJSONArray("spans");
            assertTrue(rspans != null && rspans.length() == 0, "expected /api/telemetry/ingest span skipped");

            // Disabled handshake clears queues and suppresses further exports.
            returnDisabled.set(true);
            int beforeDisable = ingestBodies.size();
            client.recordLog("info", "triggers disable", "test");
            client.telemetry.recordLog("warn", "queued before disable", null, null, null);
            client.telemetry.flushSync();
            assertTrue(ingestBodies.size() == beforeDisable + 1, "expected disable handshake POST");
            assertTrue(!client.telemetry.isEnabled(), "telemetry must disable on enabled=false ingest response");
            assertTrue(client.telemetry.pendingCount() == 0, "queues must clear when disabled");

            int afterDisable = ingestBodies.size();
            client.recordLog("info", "ignored while disabled", "test");
            client.telemetry.flushSync();
            assertTrue(client.telemetry.pendingCount() == 0, "disabled telemetry must not enqueue");
            assertTrue(ingestBodies.size() == afterDisable, "disabled telemetry must not POST");

            client.telemetry.syncEnabledFromObservabilityJson("{\"enabled\":true}");
            assertTrue(client.telemetry.isEnabled(), "sync enabled=true must re-enable telemetry");
            client.telemetry.syncEnabledFromObservabilityJson("{bad-json");
            assertTrue(client.telemetry.isEnabled(), "malformed observability JSON must be ignored");
        } finally {
            server.stop(0);
        }
    }

    private static void testLcdTelemetryFlushAsyncQueuesFollowUp() throws Exception {
        final List<String> bodies = Collections.synchronizedList(new ArrayList<String>());
        final CountDownLatch firstInFlight = new CountDownLatch(1);
        final CountDownLatch releaseFirst = new CountDownLatch(1);
        final AtomicInteger requestCount = new AtomicInteger(0);

        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = server.getAddress().getPort();
        server.createContext("/api/telemetry/ingest", ex -> {
            String body = readStreamUtf8(ex.getRequestBody());
            int seq = requestCount.incrementAndGet();
            if (seq == 1) {
                firstInFlight.countDown();
                try {
                    releaseFirst.await(2, TimeUnit.SECONDS);
                } catch (InterruptedException ignored) {
                }
            }
            bodies.add(body);
            writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":1,\"dropped\":0}");
        });
        server.start();

        LcdTelemetry telemetry = new LcdTelemetry("http://127.0.0.1:" + port, () -> "tok", "1.1.0");
        try {
            telemetry.recordLog("info", "first-batch-event", null, null, null);
            telemetry.flushAsync();
            assertTrue(firstInFlight.await(2, TimeUnit.SECONDS), "first flush never hit server");

            telemetry.recordLog("info", "in-flight-follow-up-event", null, null, null);
            telemetry.flushAsync();
            releaseFirst.countDown();

            waitUntil("follow-up telemetry flush", 4000L,
                    () -> bodies.size() == 2
                            && telemetry.pendingCount() == 0
                            && countLiveThreads("linklan-lcd-otel") == 0);
            assertTrue(bodies.get(0).contains("first-batch-event"), "missing first batch event");
            assertTrue(bodies.get(0).contains("\"app_version\":\"1.1.0\""),
                    "expected custom app_version=1.1.0 in telemetry batch");
            assertTrue(bodies.get(1).contains("in-flight-follow-up-event"), "follow-up event was stranded");
        } finally {
            releaseFirst.countDown();
            server.stop(0);
        }
    }

    static String readStreamUtf8(InputStream is) throws IOException {
        byte[] buf = new byte[4096];
        StringBuilder sb = new StringBuilder();
        int n;
        while ((n = is.read(buf)) > 0) {
            sb.append(new String(buf, 0, n, StandardCharsets.UTF_8));
        }
        return sb.toString();
    }

    static void writeJson(HttpExchange ex, int code, String json) throws IOException {
        byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
        ex.getResponseHeaders().set("Content-Type", "application/json");
        ex.sendResponseHeaders(code, bytes.length);
        try (OutputStream os = ex.getResponseBody()) {
            os.write(bytes);
        }
    }

    private static void handleMockHttp(
            Socket sock, AtomicBoolean running, AtomicInteger activeSse, AtomicInteger totalSseConnects) {
        try {
            sock.setSoTimeout(3000);
            BufferedReader br = new BufferedReader(new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8));
            String reqLine = br.readLine();
            if (reqLine == null) {
                return;
            }
            String line;
            while ((line = br.readLine()) != null && !line.isEmpty()) {
                // drain headers
            }
            OutputStream os = sock.getOutputStream();
            if (reqLine.startsWith("GET /api/events ")) {
                totalSseConnects.incrementAndGet();
                activeSse.incrementAndGet();
                try {
                    byte[] hdr = ("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                            + ": heartbeat\n\n").getBytes(StandardCharsets.UTF_8);
                    os.write(hdr);
                    os.flush();
                    byte[] ping = ": keepalive\n\n".getBytes(StandardCharsets.UTF_8);
                    while (running.get() && !sock.isClosed()) {
                        Thread.sleep(15L);
                        os.write(ping);
                        os.flush();
                    }
                } catch (Throwable ignored) {
                    // client disconnected
                } finally {
                    activeSse.decrementAndGet();
                }
            } else {
                byte[] resp = ("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                        + "Content-Length: 2\r\nConnection: close\r\n\r\n{}").getBytes(StandardCharsets.UTF_8);
                os.write(resp);
                os.flush();
            }
        } catch (Throwable ignored) {
        } finally {
            try { sock.close(); } catch (Throwable ignored) {}
        }
    }

    private static void testFaultToleranceAndMutationBoundaries(File outDir) throws Exception {
        // M38: SmsReceived with lcdStealth=true must suppress OTP popup; lcdStealth=false allows it
        LcdState stealth = new LcdState();
        stealth.otpOverlayEnabled = true;
        stealth.lcdStealth = true;
        String otpFrame = "{\"type\":\"SmsReceived\",\"data\":{\"otp_code\":\"739104\",\"message\":{\"address\":\"Bank\"}}}";
        SseParser.applySseFrame("501", "SmsReceived", otpFrame, stealth);
        assertTrue(!stealth.otpOverlayActive && stealth.otpRemainingS == 0 && stealth.otpCode.isEmpty(),
                "SmsReceived must not activate OTP overlay while lcdStealth=true");
        stealth.lcdStealth = false;
        SseParser.applySseFrame("502", "SmsReceived", otpFrame, stealth);
        assertTrue(stealth.otpOverlayActive && "739104".equals(stealth.otpCode) && stealth.otpRemainingS > 0,
                "SmsReceived must activate OTP overlay when lcdStealth=false");

        // FAULT-LCD-2: SseParser must cap dataBuf at 256 KiB and recover cleanly on next valid frame
        String bigLine = "data: " + repeat("A", 65536) + "\n";
        StringBuilder oversizedStream = new StringBuilder(340 * 1024);
        oversizedStream.append("event: Telemetry\n");
        for (int i = 0; i < 5; i++) oversizedStream.append(bigLine);
        oversizedStream.append("\n");
        oversizedStream.append("id: 600\nevent: Telemetry\ndata: {\"type\":\"Telemetry\",\"data\":{\"carrier_name\":\"Recovered-5G\",\"rsrp\":-82}}\n\n");
        final List<String> seenFrames = new ArrayList<>();
        try (BufferedReader br = new BufferedReader(new java.io.StringReader(oversizedStream.toString()))) {
            SseParser.parseStream(br, false, new SseParser.FrameHandler() {
                @Override public boolean shouldContinue() { return true; }
                @Override public void onComment() {}
                @Override public void onFrame(String id, String event, String data) { seenFrames.add(id + ":" + data); }
            });
        }
        assertTrue(seenFrames.size() == 1 && seenFrames.get(0).contains("Recovered-5G"),
                "parseStream must drop >256KiB frame and deliver following valid frame: " + seenFrames);
        LcdState streamTextState = new LcdState();
        SseParser.applySseStreamText(oversizedStream.toString(), streamTextState);
        assertTrue("Recovered-5G".equals(streamTextState.carrierName) && streamTextState.lastEventId == 600L,
                "applySseStreamText must drop >256KiB frame and apply subsequent valid frame");

        // FAULT-LCD-1: Chunk-split multi-byte UTF-8 across TCP packets must not corrupt characters
        final String expectedCarrier = "Caf\u00e9-5G-\u6771\u4eac";
        final byte[] bodyBytes = ("{\"carrier_name\":\"" + expectedCarrier + "\",\"version\":\"1.2.0\",\"active_slot\":\"a\"}")
                .getBytes(StandardCharsets.UTF_8);
        int cut = 1;
        for (int i = 0; i < bodyBytes.length; i++) {
            if ((bodyBytes[i] & 0x80) != 0) { cut = i + 1; break; }
        }
        final int splitIdx = cut;
        try (ServerSocket ss = new ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))) {
            final int rawPort = ss.getLocalPort();
            final AtomicBoolean running = new AtomicBoolean(true);
            Thread rawSrv = new Thread(() -> {
                while (running.get()) {
                    try (Socket s = ss.accept()) {
                        s.setSoTimeout(2000);
                        byte[] reqBuf = new byte[4096];
                        int n = s.getInputStream().read(reqBuf);
                        String req = n > 0 ? new String(reqBuf, 0, n, StandardCharsets.US_ASCII) : "";
                        OutputStream os = s.getOutputStream();
                        if (req.startsWith("GET /api/status ")) {
                            byte[] hdr = ("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: "
                                    + bodyBytes.length + "\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.US_ASCII);
                            os.write(hdr);
                            os.write(bodyBytes, 0, splitIdx);
                            os.flush();
                            Thread.sleep(30L);
                            os.write(bodyBytes, splitIdx, bodyBytes.length - splitIdx);
                            os.flush();
                        } else {
                            byte[] resp = ("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                                    .getBytes(StandardCharsets.US_ASCII);
                            os.write(resp);
                            os.flush();
                        }
                    } catch (Throwable ignored) {}
                }
            }, "lcd-utf8-split-srv");
            rawSrv.setDaemon(true);
            rawSrv.start();
            try {
                File dir = new File(outDir, ".utf8-split-test");
                dir.mkdirs();
                Files.write(new File(dir, "lcd.token").toPath(), "lcd-utf8-tok".getBytes(StandardCharsets.UTF_8));
                LcdState utfState = new LcdState();
                LcdClient utfClient = new LcdClient(utfState, LcdTestSupport.memoryOtpStore(), () -> {},
                        "http://127.0.0.1:" + rawPort, dir);
                utfClient.refreshAllSync();
                assertTrue(expectedCarrier.equals(utfState.carrierName) && !utfState.carrierName.contains("\uFFFD"),
                        "chunk-split UTF-8 corrupted carrierName: " + utfState.carrierName);
            } finally {
                running.set(false);
            }
        }

        // Concurrency: stale refreshAllSync() must not overwrite newer concurrent putDeskPresetSync()
        final CountDownLatch refreshMidway = new CountDownLatch(1);
        final CountDownLatch releaseRefresh = new CountDownLatch(1);
        HttpServer srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int racePort = srv.getAddress().getPort();
        srv.setExecutor(java.util.concurrent.Executors.newCachedThreadPool());
        srv.createContext("/api/", ex -> {
            String path = ex.getRequestURI().getPath();
            String method = ex.getRequestMethod();
            if ("/api/telemetry/ingest".equals(path)) {
                writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
            } else if ("/api/power/charging".equals(path) && "PUT".equals(method)) {
                writeJson(ex, 200, "{\"enable_sc\":true,\"sc_tuisoc\":80,\"desk_preset\":\"daily_80\",\"top_up_active\":false}");
            } else if ("/api/power/charging".equals(path)) {
                writeJson(ex, 200, "{\"enable_sc\":true,\"sc_tuisoc\":50,\"desk_preset\":\"desk_50\",\"top_up_active\":false}");
            } else if ("/api/lcd/settings".equals(path)) {
                refreshMidway.countDown();
                try { releaseRefresh.await(5, TimeUnit.SECONDS); } catch (InterruptedException ignored) {}
                writeJson(ex, 200, "{\"otp_overlay_enabled\":true,\"stealth\":false}");
            } else {
                writeJson(ex, 200, "{}");
            }
        });
        srv.start();
        try {
            File dir = new File(outDir, ".race-gen-test");
            dir.mkdirs();
            Files.write(new File(dir, "lcd.token").toPath(), "lcd-race-tok".getBytes(StandardCharsets.UTF_8));
            LcdState raceState = new LcdState();
            LcdClient raceClient = new LcdClient(raceState, LcdTestSupport.memoryOtpStore(), () -> {},
                    "http://127.0.0.1:" + racePort, dir);
            Thread refreshThread = new Thread(raceClient::refreshAllSync, "lcd-stale-refresh");
            refreshThread.start();
            assertTrue(refreshMidway.await(5, TimeUnit.SECONDS), "refreshAllSync did not reach midpoint");
            assertTrue(raceClient.putDeskPresetSync("daily_80"), "concurrent putDeskPresetSync failed");
            assertTrue("daily_80".equals(raceState.deskPreset) && raceState.scTuisoc == 80,
                    "putDeskPresetSync must apply daily_80 immediately");
            releaseRefresh.countDown();
            refreshThread.join(5000L);
            assertTrue("daily_80".equals(raceState.deskPreset) && raceState.scTuisoc == 80,
                    "stale refreshAllSync overwrote newer putDeskPresetSync: preset=" + raceState.deskPreset + " cap=" + raceState.scTuisoc);
        } finally {
            srv.stop(0);
        }
    }

    static int countLiveThreads(String name) {
        int count = 0;
        for (Thread t : Thread.getAllStackTraces().keySet()) {
            if (name.equals(t.getName()) && t.isAlive()) {
                count++;
            }
        }
        return count;
    }

    static String repeat(String unit, int times) {
        StringBuilder sb = new StringBuilder(unit.length() * times);
        for (int i = 0; i < times; i++) {
            sb.append(unit);
        }
        return sb.toString();
    }

    private static final class RecordingSurface implements PixelSurface {
        private final PixelSurface delegate;
        final List<String> drawnTexts = new ArrayList<>();

        RecordingSurface(PixelSurface delegate) {
            this.delegate = delegate;
        }

        @Override public void clear(int argb) { delegate.clear(argb); }
        @Override public void fillRect(int x, int y, int w, int h, int argb) { delegate.fillRect(x, y, w, h, argb); }
        @Override public void fillRoundRect(int x, int y, int w, int h, int r, int argb) { delegate.fillRoundRect(x, y, w, h, r, argb); }
        @Override public void strokeRect(int x, int y, int w, int h, int sw, int argb) { delegate.strokeRect(x, y, w, h, sw, argb); }
        @Override public void drawLine(int x1, int y1, int x2, int y2, int sw, int argb) { delegate.drawLine(x1, y1, x2, y2, sw, argb); }
        @Override public int measureText(String text, int px, boolean bold, boolean mono) { return delegate.measureText(text, px, bold, mono); }

        @Override
        public void drawText(String text, int x, int y, int px, int argb, boolean bold, boolean mono, int align) {
            drawnTexts.add(text);
            delegate.drawText(text, x, y, px, argb, bold, mono, align);
        }
    }
}
