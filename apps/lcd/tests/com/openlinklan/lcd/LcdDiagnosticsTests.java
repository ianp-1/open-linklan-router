package com.openlinklan.lcd;

import com.sun.net.httpserver.HttpServer;
import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.atomic.AtomicLong;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;
import static com.openlinklan.lcd.LcdTestSupport.waitUntil;

/**
 * JVM tests for LcdCrashReporter, expanded LcdTelemetry redaction and rate limiting,
 * and LcdClient auth/error-body/parse/SSE diagnostic logging.
 */
final class LcdDiagnosticsTests {
    private LcdDiagnosticsTests() {}

    static void runAll(File outDir) throws Exception {
        testCrashReporterAndRateLimiter(outDir);
        testClientErrorBodyAuthAndParseLogs(outDir);
    }

    private static void testCrashReporterAndRateLimiter(File outDir) throws Exception {
        String expanded = "psk=p1 pre_shared_key=p2 wpa_passphrase=p3 imsi=001019 msisdn=1555019 "
                + "cookie=ck9 session=ss9 linklan_session=ls9 tskey-auth-k999 LPA:1$smdp.test$ACT99";
        String red = LcdTelemetry.redact(expanded);
        for (String bad : new String[]{
            "p1", "p2", "p3", "001019", "1555019", "ck9", "ss9", "ls9",
            "tskey-", "k999", "LPA:1$", "ACT99"
        }) {
            assertTrue(!red.contains(bad), "expanded redaction leaked: " + bad + " in " + red);
        }
        assertTrue(red.contains("[REDACTED]"), "expected [REDACTED] in expanded redaction");
        assertTrue("session.id=lcd-abc123def456".equals(LcdTelemetry.redact("session.id=lcd-abc123def456")),
                "session.id must not be redacted by session= rule");

        RuntimeException ex = new RuntimeException(
                "boom tskey-crashKey psk=crashPsk " + LcdRegressionTests.repeat("z", 2000));
        StackTraceElement[] frames = new StackTraceElement[12];
        for (int i = 0; i < frames.length; i++) {
            frames[i] = new StackTraceElement("com.openlinklan.lcd.F", "m" + i, "F.java", i + 1);
        }
        ex.setStackTrace(frames);
        String summary = LcdCrashReporter.formatCrash(new Thread("lcd-crash-t"), ex);
        assertTrue(summary.contains("lcd-crash-t") && summary.contains("RuntimeException"),
                "missing crash header: " + summary);
        assertTrue(summary.contains("m7") && !summary.contains("m8"), "expected top 8 frames only");
        assertTrue(!summary.contains("crashKey") && !summary.contains("crashPsk"),
                "crash summary leaked secret");
        assertTrue(summary.length() <= LcdCrashReporter.MAX_CRASH_CHARS,
                "crash summary exceeded cap: " + summary.length());

        final List<JSONObject> logs = Collections.synchronizedList(new ArrayList<JSONObject>());
        HttpServer srv = startIngestCollector(logs, null);
        try {
            File dir = new File(outDir, ".crash-test");
            dir.mkdirs();
            Files.write(new File(dir, "lcd.token").toPath(), "tok".getBytes(StandardCharsets.UTF_8));
            LcdClient client = new LcdClient(new LcdState(), LcdTestSupport.memoryOtpStore(), () -> {},
                    "http://127.0.0.1:" + srv.getAddress().getPort(), dir);
            final AtomicLong fakeMs = new AtomicLong(1_000_000L);
            client.telemetry.clock = fakeMs::get;
            for (int i = 0; i < 35; i++) {
                client.recordLog("debug", "burst-" + i, "spam");
            }
            final String[] saved = new String[1];
            LcdCrashReporter.CrashStore store = new LcdCrashReporter.CrashStore() {
                @Override public String load() { return saved[0]; }
                @Override public void save(String s) { saved[0] = s; }
                @Override public void clear() { saved[0] = null; }
            };
            LcdCrashReporter.recordAndPersist(store, client.telemetry, new Thread("boom-t"), ex);
            assertTrue(saved[0] != null && saved[0].contains("boom-t"), "crash not persisted synchronously");
            waitUntil("burst+crash flush", 3000L, () -> LcdRegressionTests.countLiveThreads("linklan-lcd-otel") == 0);
            client.telemetry.flushSync();
            fakeMs.addAndGet(10_000L);
            client.recordLog("info", "after-rollover", "test");
            client.telemetry.flushSync();

            int burstCount = 0;
            int crashCount = 0;
            int dropWarnCount = 0;
            boolean sawAfter = false;
            synchronized (logs) {
                for (JSONObject l : logs) {
                    String b = l.optString("body", "");
                    if (b.startsWith("burst-")) burstCount++;
                    if ("crash".equals(l.getJSONObject("attributes").optString("log.source", ""))) crashCount++;
                    if ("warn".equals(l.optString("severity", "")) && b.contains("dropped 5 logs in 10s")) dropWarnCount++;
                    if ("after-rollover".equals(b)) sawAfter = true;
                }
            }
            assertTrue(burstCount == 30 && crashCount == 1 && dropWarnCount == 1 && sawAfter,
                    "rate limit mismatch burst=" + burstCount + " crash=" + crashCount
                            + " warn=" + dropWarnCount + " after=" + sawAfter);

            logs.clear();
            LcdCrashReporter.shipPendingCrash(store, client.telemetry);
            assertTrue(saved[0] == null, "shipPendingCrash must clear CrashStore");
            client.telemetry.flushSync();
            synchronized (logs) {
                assertTrue(logs.size() == 1
                        && "crash".equals(logs.get(0).getJSONObject("attributes").optString("log.source", ""))
                        && logs.get(0).optString("body", "").contains("Previous crash:"),
                        "expected shipped crash log");
            }
            logs.clear();
            LcdCrashReporter.shipPendingCrash(store, client.telemetry);
            client.telemetry.flushSync();
            assertTrue(logs.isEmpty(), "empty CrashStore must emit nothing");
        } finally {
            srv.stop(0);
        }
    }

    private static void testClientErrorBodyAuthAndParseLogs(File outDir) throws Exception {
        final List<JSONObject> logs = Collections.synchronizedList(new ArrayList<JSONObject>());
        final List<JSONObject> spans = Collections.synchronizedList(new ArrayList<JSONObject>());
        HttpServer srv = startIngestCollector(logs, spans);
        srv.createContext("/api/wifi/softap",
                ex -> LcdRegressionTests.writeJson(ex, 400, "{\"code\":\"bad_req\",\"message\":\"bad tskey-leak999\"}"));
        srv.createContext("/api/power/charging", ex -> LcdRegressionTests.writeJson(ex, 200, "{not-json"));
        srv.createContext("/api/power/thermals", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/services/doh", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/events", ex -> {
            byte[] sse = "id: notnum\nevent: Telemetry\ndata: {broken\n\n".getBytes(StandardCharsets.UTF_8);
            ex.getResponseHeaders().set("Content-Type", "text/event-stream");
            ex.sendResponseHeaders(200, sse.length);
            try (OutputStream os = ex.getResponseBody()) {
                os.write(sse);
            }
        });
        srv.createContext("/api/status", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/wan", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/health", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/lcd/settings", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/modem/rf-diagnostics", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/power/thermal-governor", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/esim/auto-policy", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/traffic", ex -> LcdRegressionTests.writeJson(ex, 200, "{}"));
        srv.createContext("/api/settings/observability", ex -> LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true}"));
        LcdClient client = null;
        try {
            File emptyDir = new File(outDir, ".err-test-empty");
            emptyDir.mkdirs();
            client = new LcdClient(new LcdState(), LcdTestSupport.memoryOtpStore(), () -> {},
                    "http://127.0.0.1:" + srv.getAddress().getPort(), emptyDir);
            client.refreshAllSync();
            client.startSse();
            waitUntil("sse parse and backoff logs", 4000L, () -> hasLog(logs, "sse", "reconnect backoff"));
            client.stopSse();
            waitUntil("sse and otel drain", 3000L,
                    () -> LcdRegressionTests.countLiveThreads("linklan-lcd-sse") == 0
                            && LcdRegressionTests.countLiveThreads("linklan-lcd-otel") == 0);
            client.telemetry.flushSync();

            int authWarns = 0;
            boolean sawSoftApErr = false;
            boolean sawParseWarn = false;
            boolean sawSseIdWarn = false;
            boolean sawSseJsonWarn = false;
            boolean sawBackoff = false;
            synchronized (logs) {
                for (JSONObject l : logs) {
                    String sev = l.optString("severity", "");
                    String body = l.optString("body", "");
                    String cat = l.getJSONObject("attributes").optString("category", "");
                    if ("auth".equals(cat) && "warn".equals(sev) && body.contains("lcd.token")) authWarns++;
                    if (body.contains("/api/wifi/softap") && body.contains("HTTP 400") && body.contains("bad_req")
                            && body.contains("[REDACTED]") && !body.contains("leak999")) sawSoftApErr = true;
                    if ("parse".equals(cat) && "warn".equals(sev) && body.contains("/api/power/charging")) sawParseWarn = true;
                    if ("sse".equals(cat) && "warn".equals(sev) && body.contains("invalid id")) sawSseIdWarn = true;
                    if ("sse".equals(cat) && "warn".equals(sev) && body.contains("JSON parse error")) sawSseJsonWarn = true;
                    if ("sse".equals(cat) && body.contains("2000ms")) sawBackoff = true;
                }
            }
            assertTrue(authWarns == 1, "expected exactly 1 missing token warn, got " + authWarns);
            assertTrue(sawSoftApErr && sawParseWarn && sawSseIdWarn && sawSseJsonWarn && sawBackoff,
                    "missing client log softap=" + sawSoftApErr + " parse=" + sawParseWarn
                            + " sseId=" + sawSseIdWarn + " sseJson=" + sawSseJsonWarn + " backoff=" + sawBackoff);
            boolean spanOk = false;
            synchronized (spans) {
                for (JSONObject sp : spans) {
                    if ("GET /api/wifi/softap".equals(sp.optString("name", ""))) {
                        String sm = sp.optString("status_message", "");
                        spanOk = sm.contains("bad_req") && sm.contains("[REDACTED]") && !sm.contains("leak999");
                    }
                }
            }
            assertTrue(spanOk, "expected redacted 400 error body on /api/wifi/softap span");
        } finally {
            if (client != null) {
                client.stopSse();
            }
            srv.stop(0);
        }
    }

    private static HttpServer startIngestCollector(List<JSONObject> logs, List<JSONObject> spans) throws IOException {
        HttpServer srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        srv.createContext("/api/telemetry/ingest", ex -> {
            JSONObject obj = new JSONObject(LcdRegressionTests.readStreamUtf8(ex.getRequestBody()));
            JSONArray la = obj.optJSONArray("logs");
            if (la != null && logs != null) {
                for (int i = 0; i < la.length(); i++) {
                    logs.add(la.getJSONObject(i));
                }
            }
            JSONArray sa = obj.optJSONArray("spans");
            if (sa != null && spans != null) {
                for (int i = 0; i < sa.length(); i++) {
                    spans.add(sa.getJSONObject(i));
                }
            }
            LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
        });
        srv.start();
        return srv;
    }

    private static boolean hasLog(List<JSONObject> logs, String category, String needle) {
        synchronized (logs) {
            for (JSONObject l : logs) {
                if (category.equals(l.getJSONObject("attributes").optString("category", ""))
                        && l.optString("body", "").contains(needle)) {
                    return true;
                }
            }
        }
        return false;
    }
}
