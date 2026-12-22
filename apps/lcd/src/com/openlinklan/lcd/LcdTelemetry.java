package com.openlinklan.lcd;

import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.Map;
import java.util.concurrent.ThreadLocalRandom;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Bounded, redacted, recursion-free OTel batch exporter for the front LCD app.
 * No background timer thread: flushes only on threshold, sync/action completion, or screen-off.
 */
final class LcdTelemetry {
    static final int MODE_ENABLED = 0;
    static final int MODE_DISABLED = 1;
    static final int MAX_SPANS = 60;
    static final int MAX_LOGS = 80;
    static final int FLUSH_THRESHOLD = 12;
    static final int MAX_BODY_CHARS = 2048;
    private static final long RATE_WINDOW_MS = 10_000L;
    private static final int RATE_MAX_LOGS = 30;
    private static final int MAX_EXTRA_FLUSH_PASSES = 4;
    static final String DEFAULT_APP_VERSION = "unknown";
    private static final String INGEST_PATH = "/api/telemetry/ingest";
    private static final char[] HEX = "0123456789abcdef".toCharArray();

    interface Clock { long nowMs(); }
    interface TokenProvider { String getToken(); }

    static final class TraceContext {
        final String traceId;
        final String spanId;
        final String traceparent;

        TraceContext(String traceId, String spanId, String traceparent) {
            this.traceId = traceId;
            this.spanId = spanId;
            this.traceparent = traceparent;
        }
    }

    private final String baseUrl;
    private final TokenProvider tokenProvider;
    private final String appVersion;
    final String sessionId = "lcd-" + randomHex12();
    Clock clock = System::currentTimeMillis;
    private final Object lock = new Object();
    private final ArrayDeque<String> spans = new ArrayDeque<>(MAX_SPANS);
    private final ArrayDeque<String> logs = new ArrayDeque<>(MAX_LOGS);
    private final AtomicBoolean flushing = new AtomicBoolean(false);
    private final AtomicBoolean flushPending = new AtomicBoolean(false);
    private long rateWindowStartMs = 0L;
    private int rateCount = 0;
    private int rateDropped = 0;
    private volatile int mode = MODE_ENABLED;

    LcdTelemetry(String baseUrl, TokenProvider tokenProvider) {
        this(baseUrl, tokenProvider, DEFAULT_APP_VERSION);
    }

    LcdTelemetry(String baseUrl, TokenProvider tokenProvider, String appVersion) {
        this.baseUrl = baseUrl;
        this.tokenProvider = tokenProvider;
        this.appVersion = (appVersion != null && !appVersion.trim().isEmpty())
                ? appVersion.trim() : DEFAULT_APP_VERSION;
    }

    boolean isEnabled() { return mode == MODE_ENABLED; }

    int pendingCount() {
        synchronized (lock) { return spans.size() + logs.size(); }
    }

    TraceContext newTraceContext() {
        ThreadLocalRandom rng = ThreadLocalRandom.current();
        long hi = rng.nextLong();
        long lo = rng.nextLong();
        if ((hi | lo) == 0L) lo = 1L;
        long sp = rng.nextLong();
        if (sp == 0L) sp = 1L;
        char[] buf = new char[55];
        buf[0] = '0'; buf[1] = '0'; buf[2] = '-';
        putHexLong(buf, 3, hi);
        putHexLong(buf, 19, lo);
        buf[35] = '-';
        putHexLong(buf, 36, sp);
        buf[52] = '-'; buf[53] = '0'; buf[54] = '1';
        return new TraceContext(new String(buf, 3, 32), new String(buf, 36, 16), new String(buf));
    }

    void recordApiSpan(
            TraceContext ctx, String method, String path, int status,
            long startNs, long endNs, String err) {
        if (mode != MODE_ENABLED || ctx == null || path == null || path.startsWith(INGEST_PATH)) {
            return;
        }
        String safeMethod = (method == null || method.isEmpty()) ? "GET" : method;
        String safePath = sanitize(path);
        long safeEndNs = endNs < startNs ? startNs : endNs;
        long durationMs = (safeEndNs - startNs) / 1_000_000L;
        boolean failed = (status == 0 || status >= 500 || (err != null && !err.isEmpty()));
        String safeErr = (err != null && !err.isEmpty()) ? sanitize(err) : null;

        StringBuilder span = new StringBuilder(240);
        span.append("{\"trace_id\":\"").append(ctx.traceId)
            .append("\",\"span_id\":\"").append(ctx.spanId)
            .append("\",\"parent_span_id\":null,\"name\":\"");
        appendEscaped(span, safeMethod);
        span.append(' ');
        appendEscaped(span, safePath);
        span.append("\",\"kind\":\"client\",\"start_unix_ns\":").append(startNs)
            .append(",\"end_unix_ns\":").append(safeEndNs)
            .append(",\"status_code\":\"").append(failed ? "error" : "ok").append('"');
        if (safeErr != null) {
            span.append(",\"status_message\":");
            appendQuoted(span, safeErr);
        }
        span.append(",\"attributes\":{\"http.request.method\":");
        appendQuoted(span, safeMethod);
        span.append(",\"url.path\":");
        appendQuoted(span, safePath);
        span.append(",\"http.response.status_code\":\"").append(status)
            .append("\",\"http.duration_ms\":\"").append(durationMs).append("\"}}");

        String logJson = null;
        if (failed || status >= 400 || !"GET".equals(safeMethod)) {
            String severity = failed ? "error" : (status >= 400 ? "warn" : "info");
            String body = safeMethod + " " + safePath + " -> " + status + " (" + durationMs + "ms)"
                    + (safeErr != null ? ": " + safeErr : "");
            logJson = buildLogJson(severity, body, null, null, null,
                    safeMethod, safePath, status, durationMs, ctx.traceId, ctx.spanId);
        }

        boolean shouldFlush;
        synchronized (lock) {
            if (mode != MODE_ENABLED) return;
            pushBounded(spans, span.toString(), MAX_SPANS);
            if (logJson != null && allowLogLocked(clock.nowMs(), false)) {
                pushBounded(logs, logJson, MAX_LOGS);
            }
            shouldFlush = (spans.size() + logs.size()) >= FLUSH_THRESHOLD;
        }
        if (shouldFlush) flushAsync();
    }

    void recordLog(String severity, String body, Map<String, String> attrs, String traceId, String spanId) {
        if (mode != MODE_ENABLED) return;
        boolean isCrash = attrs != null && "crash".equals(attrs.get("log.source"));
        enqueueLog(buildLogJson(severity, body, attrs, null, null, null, null, -1, -1L, traceId, spanId), isCrash);
    }

    void recordLog(String severity, String body, String attrKey, String attrVal, String traceId, String spanId) {
        if (mode != MODE_ENABLED) return;
        boolean isCrash = "log.source".equals(attrKey) && "crash".equals(attrVal);
        enqueueLog(buildLogJson(severity, body, null, attrKey, attrVal, null, null, -1, -1L, traceId, spanId), isCrash);
    }

    private void enqueueLog(String logJson, boolean isCrash) {
        boolean shouldFlush;
        synchronized (lock) {
            if (mode != MODE_ENABLED || !allowLogLocked(clock.nowMs(), isCrash)) return;
            pushBounded(logs, logJson, MAX_LOGS);
            shouldFlush = (spans.size() + logs.size()) >= FLUSH_THRESHOLD;
        }
        if (shouldFlush) flushAsync();
    }

    void syncEnabledFromObservabilityJson(String json) {
        if (json == null || json.isEmpty()) return;
        try {
            JsonScan sc = new JsonScan(json);
            sc.openObj();
            while (sc.nextScalar()) if (sc.key("enabled") && sc.isBool()) setEnabled(sc.boolVal);
            sc.expectEof();
        } catch (Throwable ignored) {}
    }

    void flushAsync() {
        if (mode != MODE_ENABLED || pendingCount() == 0) return;
        if (!flushing.compareAndSet(false, true)) {
            flushPending.set(true);
            if (!flushing.get() && mode == MODE_ENABLED && pendingCount() > 0 && flushing.compareAndSet(false, true)) {
                flushPending.set(false);
                startFlushThread();
            }
            return;
        }
        flushPending.set(false);
        startFlushThread();
    }

    private void startFlushThread() {
        Thread t = new Thread(() -> runFlushLoop(), "linklan-lcd-otel");
        t.setDaemon(true);
        try {
            t.start();
        } catch (Throwable ignored) {
            flushing.set(false);
        }
    }

    void flushSync() {
        if (mode != MODE_ENABLED || !flushing.compareAndSet(false, true)) return;
        flushPending.set(false);
        runFlushLoop();
    }

    private void runFlushLoop() {
        int extraPasses = 0;
        boolean lastOk = false;
        try {
            while (true) {
                lastOk = flushOneBatch();
                if (!lastOk || extraPasses >= MAX_EXTRA_FLUSH_PASSES || mode != MODE_ENABLED || pendingCount() == 0) {
                    break;
                }
                if (!flushPending.getAndSet(false)) break;
                extraPasses++;
            }
        } finally {
            flushing.set(false);
            if (lastOk && flushPending.getAndSet(false) && mode == MODE_ENABLED
                    && pendingCount() > 0 && flushing.compareAndSet(false, true)) {
                startFlushThread();
            } else if (!lastOk) {
                flushPending.set(false);
            }
        }
    }

    private boolean flushOneBatch() {
        HttpURLConnection conn = null;
        try {
            String payload;
            synchronized (lock) {
                if (mode != MODE_ENABLED) return true;
                flushDroppedSummaryLocked(clock.nowMs());
                if (spans.isEmpty() && logs.isEmpty()) return true;
                payload = drainPayloadLocked();
            }
            byte[] bytes = payload.getBytes(StandardCharsets.UTF_8);
            conn = (HttpURLConnection) new URL(baseUrl + INGEST_PATH).openConnection();
            conn.setRequestMethod("POST");
            conn.setConnectTimeout(1000);
            conn.setReadTimeout(1500);
            conn.setDoOutput(true);
            conn.setRequestProperty("Content-Type", "application/json");
            String token = (tokenProvider != null) ? tokenProvider.getToken() : "";
            if (token != null && !token.isEmpty()) {
                conn.setRequestProperty("Authorization", "Bearer " + token);
            }
            try (OutputStream os = conn.getOutputStream()) {
                os.write(bytes);
            }
            int code = conn.getResponseCode();
            InputStream is = (code == 200) ? conn.getInputStream() : conn.getErrorStream();
            if (code == 200 && is != null) {
                syncEnabledFromObservabilityJson(readUtf8(is));
            } else if (is != null) {
                try { is.close(); } catch (Throwable ignored) {}
            }
            return code >= 200 && code < 300;
        } catch (Throwable ignored) {
            return false;
        } finally {
            if (conn != null) {
                try { conn.disconnect(); } catch (Throwable ignored) {}
            }
        }
    }

    private void setEnabled(boolean enabled) {
        synchronized (lock) {
            mode = enabled ? MODE_ENABLED : MODE_DISABLED;
            if (!enabled) {
                spans.clear();
                logs.clear();
                rateWindowStartMs = 0L;
                rateCount = 0;
                rateDropped = 0;
            }
        }
    }

    private boolean allowLogLocked(long nowMs, boolean bypass) {
        if (bypass) return true;
        if (rateWindowStartMs == 0L || nowMs - rateWindowStartMs >= RATE_WINDOW_MS || nowMs < rateWindowStartMs) {
            flushDroppedSummaryLocked(nowMs);
            rateWindowStartMs = nowMs;
            rateCount = 0;
        }
        if (rateCount >= RATE_MAX_LOGS) {
            rateDropped++;
            return false;
        }
        rateCount++;
        return true;
    }

    private void flushDroppedSummaryLocked(long nowMs) {
        if (rateDropped > 0 && (nowMs - rateWindowStartMs >= RATE_WINDOW_MS || nowMs < rateWindowStartMs)) {
            int dropped = rateDropped;
            rateDropped = 0;
            rateWindowStartMs = nowMs;
            rateCount = 0;
            String msg = "LCD log rate limit exceeded (dropped " + dropped + " logs in "
                    + (RATE_WINDOW_MS / 1000L) + "s)";
            pushBounded(logs, buildLogJson("warn", msg, null, "category", "telemetry",
                    null, null, -1, -1L, null, null), MAX_LOGS);
        }
    }

    private String drainPayloadLocked() {
        StringBuilder sb = new StringBuilder(512);
        sb.append("{\"source\":\"lcd\",\"app_version\":");
        appendQuoted(sb, appVersion);
        sb.append(",\"spans\":[");
        appendJoined(sb, spans);
        sb.append("],\"logs\":[");
        appendJoined(sb, logs);
        sb.append("]}");
        return sb.toString();
    }

    private static void appendJoined(StringBuilder sb, ArrayDeque<String> deque) {
        boolean first = true;
        while (!deque.isEmpty()) {
            if (!first) sb.append(',');
            first = false;
            sb.append(deque.pollFirst());
        }
    }

    private static void pushBounded(ArrayDeque<String> deque, String item, int max) {
        while (deque.size() >= max) deque.pollFirst();
        deque.addLast(item);
    }

    private String buildLogJson(
            String severity, String body, Map<String, String> attrs,
            String attrKey, String attrVal,
            String method, String path, int status, long durationMs,
            String traceId, String spanId) {
        StringBuilder sb = new StringBuilder(192);
        sb.append("{\"timestamp_unix_ns\":").append(System.currentTimeMillis() * 1_000_000L)
          .append(",\"severity\":\"").append(normalizeSeverity(severity))
          .append("\",\"body\":");
        appendQuoted(sb, sanitize(body));
        if (traceId != null && !traceId.isEmpty()) {
            sb.append(",\"trace_id\":");
            appendQuoted(sb, traceId);
        }
        if (spanId != null && !spanId.isEmpty()) {
            sb.append(",\"span_id\":");
            appendQuoted(sb, spanId);
        }
        sb.append(",\"attributes\":{\"session.id\":\"").append(sessionId).append('"');
        if (method != null) {
            appendAttr(sb, "http.request.method", method);
            appendAttr(sb, "url.path", path);
            sb.append(",\"http.response.status_code\":\"").append(status)
              .append("\",\"http.duration_ms\":\"").append(durationMs).append('"');
        }
        if (attrKey != null && attrVal != null && !"session.id".equals(attrKey)) {
            appendAttr(sb, attrKey, sanitize(attrVal));
        }
        if (attrs != null) {
            for (Map.Entry<String, String> e : attrs.entrySet()) {
                if (e.getKey() != null && e.getValue() != null && !"session.id".equals(e.getKey())) {
                    appendAttr(sb, e.getKey(), sanitize(e.getValue()));
                }
            }
        }
        sb.append("}}");
        return sb.toString();
    }

    private static void appendAttr(StringBuilder sb, String key, String val) {
        sb.append(',');
        appendQuoted(sb, key);
        sb.append(':');
        appendQuoted(sb, val);
    }

    private static String normalizeSeverity(String severity) {
        if (severity == null) return "info";
        String norm = JsonScan.normalizeEnum(severity, null,
                "error", "warn", "info", "debug", "warning", "trace", "fatal", "critical");
        if (norm == null) return "info";
        if ("warning".equals(norm)) return "warn";
        if ("trace".equals(norm)) return "debug";
        if ("fatal".equals(norm) || "critical".equals(norm)) return "error";
        return norm;
    }

    static String sanitize(String input) {
        if (input == null || input.isEmpty()) return "";
        String redacted = redact(input);
        return (redacted.length() > MAX_BODY_CHARS) ? redacted.substring(0, MAX_BODY_CHARS) : redacted;
    }

    static String redact(String input) {
        if (input == null || input.isEmpty()) return "";
        int len = input.length();
        StringBuilder out = null;
        int copyFrom = 0;
        int i = 0;
        while (i < len) {
            String matched = matchRedactPrefix(input, i, len);
            if (matched == null) {
                i++;
                continue;
            }
            if (out == null) out = new StringBuilder(len);
            if (i > copyFrom) out.append(input, copyFrom, i);
            int pLen = matched.length();
            if ("llk_".equals(matched) || "tskey-".equals(matched) || "lpa:1$".equals(matched)) {
                out.append("[REDACTED]");
                i = advanceToken(input, i + pLen, len);
            } else {
                out.append(input, i, i + pLen);
                i += pLen;
                int wsStart = i;
                while (i < len && (input.charAt(i) == ' ' || input.charAt(i) == '\t')) i++;
                if (i > wsStart) out.append(input, wsStart, i);
                if ("authorization:".equals(matched) && i + 7 <= len && input.regionMatches(true, i, "bearer ", 0, 7)) {
                    out.append(input, i, i + 7);
                    i += 7;
                    wsStart = i;
                    while (i < len && (input.charAt(i) == ' ' || input.charAt(i) == '\t')) i++;
                    if (i > wsStart) out.append(input, wsStart, i);
                }
                out.append("[REDACTED]");
                i = advanceToken(input, i, len);
            }
            copyFrom = i;
        }
        if (out == null) return input;
        if (copyFrom < len) out.append(input, copyFrom, len);
        return out.toString();
    }

    private static String matchRedactPrefix(String s, int i, int len) {
        int rem = len - i;
        if (rem < 4) return null;
        int c0 = s.charAt(i) | 0x20;
        int c1 = s.charAt(i + 1) | 0x20;
        switch (c0) {
            case 'a': return (c1 == 'u' && rem >= 14 && s.regionMatches(true, i, "authorization:", 0, 14)) ? "authorization:" : null;
            case 'b': return (c1 == 'e' && rem >= 7 && s.regionMatches(true, i, "bearer ", 0, 7)) ? "bearer " : null;
            case 'c': return (c1 == 'o' && rem >= 7 && s.regionMatches(true, i, "cookie=", 0, 7)) ? "cookie=" : null;
            case 'e': return (c1 == 'i' && s.regionMatches(true, i, "eid=", 0, 4)) ? "eid=" : null;
            case 'i':
                if (c1 == 'm' && rem >= 5) {
                    if (s.regionMatches(true, i, "imsi=", 0, 5)) return "imsi=";
                    if (s.regionMatches(true, i, "imei=", 0, 5)) return "imei=";
                } else if (c1 == 'c' && rem >= 6 && s.regionMatches(true, i, "iccid=", 0, 6)) return "iccid=";
                return null;
            case 'l':
                if (c1 == 'l' && s.regionMatches(true, i, "llk_", 0, 4)) return "llk_";
                if (c1 == 'p' && rem >= 6 && s.regionMatches(true, i, "lpa:1$", 0, 6)) return "lpa:1$";
                if (c1 == 'i' && rem >= 16 && s.regionMatches(true, i, "linklan_session=", 0, 16)) return "linklan_session=";
                return null;
            case 'm': return (c1 == 's' && rem >= 7 && s.regionMatches(true, i, "msisdn=", 0, 7)) ? "msisdn=" : null;
            case 'p':
                if (c1 == 'a') {
                    if (rem >= 11 && s.regionMatches(true, i, "passphrase=", 0, 11)) return "passphrase=";
                    if (rem >= 9 && s.regionMatches(true, i, "password=", 0, 9)) return "password=";
                } else if (c1 == 'r' && rem >= 15 && s.regionMatches(true, i, "pre_shared_key=", 0, 15)) return "pre_shared_key=";
                else if (c1 == 's' && s.regionMatches(true, i, "psk=", 0, 4)) return "psk=";
                return null;
            case 's':
                if (c1 == 'e') {
                    if (rem >= 8 && s.regionMatches(true, i, "session=", 0, 8)) return "session=";
                    if (rem >= 7 && s.regionMatches(true, i, "secret=", 0, 7)) return "secret=";
                }
                return null;
            case 't':
                if (c1 == 'o' && rem >= 6 && s.regionMatches(true, i, "token=", 0, 6)) return "token=";
                if (c1 == 's' && rem >= 6 && s.regionMatches(true, i, "tskey-", 0, 6)) return "tskey-";
                return null;
            case 'w': return (c1 == 'p' && rem >= 15 && s.regionMatches(true, i, "wpa_passphrase=", 0, 15)) ? "wpa_passphrase=" : null;
            default: return null;
        }
    }

    private static int advanceToken(String s, int i, int len) {
        while (i < len) {
            char c = s.charAt(i);
            if (c <= ' ' || c == ',' || c == ';' || c == '&'
                    || c == '"' || c == '\'' || c == '}' || c == ']' || c == ')'
                    || Character.isWhitespace(c)) {
                break;
            }
            i++;
        }
        return i;
    }

    private static String randomHex12() {
        long v = ThreadLocalRandom.current().nextLong() & 0xFFFFFFFFFFFFL;
        if (v == 0L) v = 1L;
        char[] out = new char[12];
        for (int i = 11; i >= 0; i--) {
            out[i] = HEX[(int) (v & 0xFL)];
            v >>>= 4;
        }
        return new String(out);
    }

    private static void putHexLong(char[] out, int off, long v) {
        for (int i = 15; i >= 0; i--) {
            out[off + i] = HEX[(int) (v & 0xFL)];
            v >>>= 4;
        }
    }

    private static String readUtf8(InputStream is) {
        try {
            byte[] buf = new byte[1024];
            StringBuilder sb = new StringBuilder();
            int n;
            while ((n = is.read(buf)) > 0 && sb.length() < 4096) {
                sb.append(new String(buf, 0, n, StandardCharsets.UTF_8));
            }
            return sb.toString();
        } catch (Throwable ignored) {
            return "";
        } finally {
            try { is.close(); } catch (Throwable ignored) {}
        }
    }

    private static void appendQuoted(StringBuilder sb, String s) {
        sb.append('"');
        if (s != null) appendEscaped(sb, s);
        sb.append('"');
    }

    private static void appendEscaped(StringBuilder sb, String s) {
        int len = s.length();
        int start = 0;
        for (int i = 0; i < len; i++) {
            char c = s.charAt(i);
            if (c >= 0x20 && c != '"' && c != '\\') continue;
            if (i > start) sb.append(s, start, i);
            switch (c) {
                case '"': sb.append("\\\""); break;
                case '\\': sb.append("\\\\"); break;
                case '\b': sb.append("\\b"); break;
                case '\f': sb.append("\\f"); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
                default:
                    sb.append("\\u00").append(HEX[(c >>> 4) & 0x0F]).append(HEX[c & 0x0F]);
                    break;
            }
            start = i + 1;
        }
        if (start < len) sb.append(s, start, len);
    }
}
