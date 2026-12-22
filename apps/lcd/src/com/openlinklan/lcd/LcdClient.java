package com.openlinklan.lcd;

import android.util.Log;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Loopback-only 127.0.0.1:9090 REST + SSE client using /data/local/linklan-agent/lcd.token.
 * Never accesses /dev/socket/rild-atci or /sys directly.
 */
public final class LcdClient {
    public static final String PREF_OTP_OVERLAY_ENABLED = "otp_overlay_enabled";
    private static final String TAG = "LinklanLcdClient";
    static final String DEFAULT_BASE_URL = "http://" + LcdState.DEFAULT_AGENT_HOST + ":" + LcdState.DEFAULT_AGENT_PORT;
    static final String DEFAULT_DATA_DIR = "/data/local/linklan-agent";
    private static final int MAX_ERROR_BODY_BYTES = 512;
    private static final int MAX_RESPONSE_BODY_BYTES = 512 * 1024;
    private static final long SSE_RECONNECT_BACKOFF_MS = 2000L;
    volatile long sseReconnectBackoffMs = SSE_RECONNECT_BACKOFF_MS;

    public interface Listener {
        void onStateUpdated();
        default void onControlsEvent(
                String kind, String command, String feedback, String preset, boolean interceptPower) {}
    }

    /** Device-Encrypted preference fallback for the OTP overlay flag while :9090 is unreachable. */
    public interface OtpStore {
        boolean isEnabled();
        void setEnabled(boolean enabled);
    }

    private static final String[] POWER_PATHS = {
        "/api/power/charging", "/api/power/thermals", "/api/power/thermal-governor"
    };
    private static final int[] POWER_EPS = {
        SseParser.EP_CHARGING, SseParser.EP_THERMALS, SseParser.EP_THERMAL_GOV
    };
    private static final String[] TIER3_PATHS = {
        "/api/esim/auto-policy", "/api/traffic", "/api/wan"
    };
    private static final int[] TIER3_EPS = {
        SseParser.EP_AUTO_SIM, SseParser.EP_TRAFFIC, SseParser.EP_WAN
    };
    private static final String[] REFRESH_PATHS = {
        "/api/status", "/api/wan", "/api/health", "/api/wifi/softap",
        "/api/power/charging", "/api/power/thermals", "/api/power/thermal-governor",
        "/api/services/doh", "/api/modem/rf-diagnostics",
        "/api/esim/auto-policy", "/api/traffic", "/api/controls"
    };
    private static final int[] REFRESH_EPS = {
        SseParser.EP_STATUS, SseParser.EP_WAN, SseParser.EP_HEALTH, SseParser.EP_SOFTAP,
        SseParser.EP_CHARGING, SseParser.EP_THERMALS, SseParser.EP_THERMAL_GOV,
        SseParser.EP_DOH, SseParser.EP_RF_DIAG,
        SseParser.EP_AUTO_SIM, SseParser.EP_TRAFFIC, SseParser.EP_CONTROLS
    };

    private final LcdState state;
    private final OtpStore otpStore;
    private final Listener listener;
    private final String baseUrl;
    private final File tokenFile;
    private final File rollbackFile;
    private final File panicFile;
    private final File trialFile;
    final LcdTelemetry telemetry;

    private final AtomicLong sseGen = new AtomicLong(0L);
    private final AtomicBoolean missingTokenLogged = new AtomicBoolean(false);
    private long stateMutationGen = 0L;
    private volatile boolean sseWanted = false;
    private volatile HttpURLConnection activeSseConn = null;
    private Thread sseThread = null;
    private long cachedTokenMtime = -1L;
    private long cachedTokenLen = -1L;
    private String cachedToken = "";

    public LcdClient(LcdState state, OtpStore otpStore, Listener listener) {
        this(state, otpStore, listener, DEFAULT_BASE_URL, new File(DEFAULT_DATA_DIR), LcdTelemetry.DEFAULT_APP_VERSION);
    }

    public LcdClient(LcdState state, OtpStore otpStore, Listener listener, String baseUrl, File dataDir) {
        this(state, otpStore, listener, baseUrl, dataDir, LcdTelemetry.DEFAULT_APP_VERSION);
    }

    public LcdClient(
            LcdState state, OtpStore otpStore, Listener listener,
            String baseUrl, File dataDir, String appVersion) {
        this.state = state;
        this.otpStore = otpStore;
        this.listener = listener;
        String normalizedBase = (baseUrl == null || baseUrl.isEmpty()) ? DEFAULT_BASE_URL : baseUrl;
        while (normalizedBase.endsWith("/")) {
            normalizedBase = normalizedBase.substring(0, normalizedBase.length() - 1);
        }
        this.baseUrl = normalizedBase;
        synchronized (this.state) {
            this.state.apiPort = extractPort(this.baseUrl);
            this.state.apiEndpoint = extractEndpoint(this.baseUrl, this.state.apiPort);
        }
        File dir = (dataDir != null) ? dataDir : new File(DEFAULT_DATA_DIR);
        this.tokenFile = new File(dir, "lcd.token");
        File stateDir = new File(dir, "state");
        this.rollbackFile = new File(stateDir, "last_rollback_reason");
        this.panicFile = new File(stateDir, "last_panic.txt");
        this.trialFile = new File(stateDir, "trial_slot");
        this.telemetry = new LcdTelemetry(this.baseUrl, this::readToken, appVersion);
    }

    private static String extractEndpoint(String url, int port) {
        try {
            String host = new URL(url).getHost();
            if (host != null && !host.isEmpty()) return host + ":" + port;
        } catch (Throwable ignored) {}
        return LcdState.DEFAULT_AGENT_HOST + ":" + LcdState.DEFAULT_AGENT_PORT;
    }

    private static int extractPort(String url) {
        try {
            URL u = new URL(url);
            int port = u.getPort();
            if (port >= 1 && port <= 65535) return port;
            return "https".equalsIgnoreCase(u.getProtocol()) ? 443 : 80;
        } catch (Throwable ignored) {
            return LcdState.DEFAULT_AGENT_PORT;
        }
    }

    public void recordLog(String severity, String body, String category) {
        boolean hasCat = category != null && !category.isEmpty();
        telemetry.recordLog(severity, body, hasCat ? "category" : null, hasCat ? category : null, null, null);
    }

    public void flushTelemetryAsync() { telemetry.flushAsync(); }

    public synchronized void startSse() {
        if (sseWanted && sseThread != null && sseThread.isAlive()) return;
        long gen = sseGen.incrementAndGet();
        sseWanted = true;
        sseThread = new Thread(() -> runSseLoop(gen), "linklan-lcd-sse");
        sseThread.start();
    }

    public synchronized void stopSse() {
        sseGen.incrementAndGet();
        sseWanted = false;
        HttpURLConnection conn = activeSseConn;
        if (conn != null) {
            try { conn.disconnect(); } catch (Throwable ignored) {}
        }
        if (sseThread != null) {
            sseThread.interrupt();
            sseThread = null;
        }
        telemetry.flushAsync();
    }

    private boolean isSseCurrent(long gen) { return sseWanted && sseGen.get() == gen; }

    public void refreshAllAsync() { runAsync(this::refreshAllSync); }
    public void fetchPowerTelemetryAsync() { runAsync(this::fetchPowerTelemetrySync); }
    public void fetchRfDiagnosticsAsync() { runAsync(this::fetchRfDiagnosticsSync); }
    public void fetchTier3TelemetryAsync() { runAsync(this::fetchTier3TelemetrySync); }
    public void putDeskPresetAsync(String deskPreset) { runAsync(() -> putDeskPresetSync(deskPreset)); }
    public void postPowerTopUpAsync(boolean enabled) { runAsync(() -> postPowerTopUpSync(enabled)); }
    public void putThermalGovernorProfileAsync(String profile) { runAsync(() -> putThermalGovernorProfileSync(profile)); }
    public void cycleThermalGovernorProfileAsync() { runAsync(this::cycleThermalGovernorProfileSync); }
    public void clearRfLocksAsync() { runAsync(this::clearRfLocksSync); }
    public void putSimSlotAsync(int slot) { runAsync(() -> putSimSlotSync(slot)); }
    public void postSignalFinderAsync(boolean enabled, int durationS) { runAsync(() -> postSignalFinderSync(enabled, durationS)); }
    public void postRfAutoPresetAsync(String preset) { runAsync(() -> postRfAutoPresetSync(preset)); }
    public void postModemResetAsync() { runAsync(() -> executeAndLog("modem_reset", "POST", "/api/modem/reset", null)); }
    public void postSystemRebootAsync() { runAsync(() -> executeAndLog("reboot", "POST", "/api/system/reboot", null)); }

    public void putSmartChargingAsync(boolean enableSc) {
        runAsync(() -> mutateAndApply("smart_charging=" + enableSc,
                "PUT", "/api/power/charging", "{\"enable_sc\":" + enableSc + "}", SseParser.EP_CHARGING));
    }

    boolean putDeskPresetSync(String deskPreset) {
        String norm = normalizeDeskPresetAction(deskPreset);
        if (norm == null) { recordLog("warn", "rejected invalid desk preset: " + deskPreset, "action"); return false; }
        return mutateAndApply("desk_preset=" + norm,
                "PUT", "/api/power/charging", "{\"desk_preset\":\"" + norm + "\"}", SseParser.EP_CHARGING);
    }

    boolean postPowerTopUpSync(boolean enabled) {
        return mutateAndApply("power_top_up=" + enabled,
                "POST", "/api/power/top-up", "{\"enabled\":" + enabled + "}", SseParser.EP_CHARGING);
    }

    boolean putThermalGovernorProfileSync(String profile) {
        String norm = normalizePowerProfile(profile);
        if (norm == null) { recordLog("warn", "rejected invalid power profile: " + profile, "action"); return false; }
        return mutateAndApply("power_profile=" + norm,
                "PUT", "/api/power/thermal-governor", "{\"profile\":\"" + norm + "\"}", SseParser.EP_THERMAL_GOV);
    }

    boolean cycleThermalGovernorProfileSync() {
        String current;
        synchronized (state) { current = state.getDisplayPowerProfile(); }
        return putThermalGovernorProfileSync(nextPowerProfile(current));
    }

    boolean fetchPowerTelemetrySync() { return fetchBatch(POWER_PATHS, POWER_EPS); }
    boolean fetchTier3TelemetrySync() { return fetchBatch(TIER3_PATHS, TIER3_EPS); }

    public void toggleTailscaleAsync(boolean enable) {
        String path = enable ? "/api/services/tailscale/up" : "/api/services/tailscale/down";
        runAsync(() -> mutateAndApply("tailscale=" + enable, "POST", path, null, SseParser.EP_TAILSCALE));
    }

    boolean clearRfLocksSync() {
        String bands = executeAndLog("bands_reset", "POST", "/api/modem/bands/reset", null);
        String cell = executeAndLog("cell_lock_clear", "DELETE", "/api/modem/cell-lock", null);
        if (bands != null || cell != null) {
            synchronized (state) { stateMutationGen++; }
        }
        fetchRfDiagnosticsSync();
        return bands != null || cell != null;
    }

    boolean putSimSlotSync(int slot) {
        if (slot != 0 && slot != 1) { recordLog("warn", "rejected invalid sim slot: " + slot, "action"); return false; }
        String resp = executeAndLog("sim_slot=" + slot, "PUT", "/api/modem/sim-slot", "{\"slot\":" + slot + "}");
        if (resp == null || resp.isEmpty()) return false;
        try {
            JsonScan sc = new JsonScan(resp);
            int val = slot;
            sc.openObj();
            while (sc.nextScalar()) if (sc.key("slot")) val = sc.i(slot);
            sc.expectEof();
            synchronized (state) {
                state.simSlot = val;
                stateMutationGen++;
            }
            listener.onStateUpdated();
            return true;
        } catch (JsonScan.BadJson e) {
            recordLog("warn", "PUT /api/modem/sim-slot JSON parse error", "parse");
            return false;
        }
    }

    boolean fetchRfDiagnosticsSync() {
        final long startGen;
        synchronized (state) { startGen = stateMutationGen; }
        String resp = request("GET", "/api/modem/rf-diagnostics", null);
        if (applySingle("GET /api/modem/rf-diagnostics", resp, SseParser.EP_RF_DIAG, false, startGen)) {
            listener.onStateUpdated();
            return true;
        }
        return false;
    }

    boolean postSignalFinderSync(boolean enabled, int durationS) {
        int clamped = SignalFinderState.clampDuration(durationS);
        String body = enabled ? ("{\"enabled\":true,\"duration_s\":" + clamped + "}") : "{\"enabled\":false}";
        boolean ok = mutateAndApply("signal_finder=" + enabled,
                "POST", "/api/modem/signal-finder", body, SseParser.EP_SIGNAL_FINDER);
        if (enabled) fetchRfDiagnosticsSync();
        return ok;
    }

    boolean postRfAutoPresetSync(String preset) {
        String norm = normalizeRfPreset(preset);
        if (norm == null) { recordLog("warn", "rejected invalid rf preset: " + preset, "action"); return false; }
        return mutateAndApply("rf_preset=" + norm,
                "POST", "/api/modem/rf-auto/preset", "{\"preset\":\"" + norm + "\"}", SseParser.EP_RF_AUTO);
    }

    static String normalizeDeskPresetAction(String preset) {
        return JsonScan.normalizeEnum(preset, null, SseParser.DESK_ACTION_ENUM);
    }

    static String normalizePowerProfile(String profile) {
        return JsonScan.normalizeEnum(profile, null, SseParser.POWER_PROFILE_ENUM);
    }

    static String normalizeRfPreset(String preset) {
        return JsonScan.normalizeEnum(preset, null, SseParser.RF_PRESET_ENUM);
    }

    public static String nextPowerProfile(String current) {
        String p = current == null ? "" : current.trim().toLowerCase(Locale.US);
        if ("auto".equals(p)) return "performance";
        if ("performance".equals(p)) return "balanced";
        if ("balanced".equals(p)) return "eco";
        return "auto";
    }

    private boolean mutateAndApply(String name, String method, String path, String body, int ep) {
        String resp = executeAndLog(name, method, path, body);
        if (applySingle(method + " " + path, resp, ep, true, -1L)) {
            listener.onStateUpdated();
            return true;
        }
        return false;
    }

    private boolean applySingle(String label, String json, int ep, boolean bumpMutationGen, long expectedGen) {
        if (json == null || json.isEmpty()) return false;
        boolean ok;
        synchronized (state) {
            if (!bumpMutationGen && expectedGen >= 0L && stateMutationGen != expectedGen) return false;
            ok = SseParser.tryApplyEndpoint(ep, json, state);
            if (ok && bumpMutationGen) stateMutationGen++;
        }
        if (!ok) recordLog("warn", label + " JSON parse error", "parse");
        return ok;
    }

    private boolean fetchBatch(String[] paths, int[] eps) {
        final long startGen;
        synchronized (state) { startGen = stateMutationGen; }
        int n = paths.length;
        String[] payloads = new String[n];
        for (int i = 0; i < n; i++) payloads[i] = request("GET", paths[i], null);
        boolean anyOk = false;
        boolean[] failed = new boolean[n];
        synchronized (state) {
            if (stateMutationGen != startGen) return false;
            for (int i = 0; i < n; i++) {
                String p = payloads[i];
                if (p == null || p.isEmpty()) continue;
                if (SseParser.tryApplyEndpoint(eps[i], p, state)) anyOk = true;
                else failed[i] = true;
            }
        }
        for (int i = 0; i < n; i++) {
            if (failed[i]) recordLog("warn", "GET " + paths[i] + " JSON parse error", "parse");
        }
        if (anyOk) listener.onStateUpdated();
        return anyOk;
    }

    private String executeAndLog(String name, String method, String path, String jsonBody) {
        recordLog("info", "action start: " + name, "action");
        String resp = request(method, path, jsonBody);
        recordLog(resp != null ? "info" : "warn",
                "action " + (resp != null ? "ok" : "failed") + ": " + name, "action");
        telemetry.flushAsync();
        return resp;
    }

    void refreshAllSync() {
        final long startGen;
        synchronized (state) { startGen = stateMutationGen; }
        String obs = request("GET", "/api/settings/observability", null);
        if (obs != null && !obs.isEmpty()) telemetry.syncEnabledFromObservabilityJson(obs);
        int n = REFRESH_PATHS.length;
        String[] payloads = new String[n];
        for (int i = 0; i < n; i++) payloads[i] = request("GET", REFRESH_PATHS[i], null);
        String lcd = request("GET", "/api/lcd/settings", null);
        boolean[] failed = new boolean[n];
        boolean lcdFailed = false;
        boolean skippedStale = false;
        synchronized (state) {
            if (stateMutationGen != startGen) {
                skippedStale = true;
            } else {
                for (int i = 0; i < n; i++) {
                    String p = payloads[i];
                    if (p != null && !p.isEmpty() && !SseParser.tryApplyEndpoint(REFRESH_EPS[i], p, state)) {
                        failed[i] = true;
                    }
                }
                if (lcd != null && !lcd.isEmpty()) {
                    if (SseParser.tryApplyEndpoint(SseParser.EP_LCD, lcd, state)) otpStore.setEnabled(state.otpOverlayEnabled);
                    else lcdFailed = true;
                } else if (lcd == null) {
                    state.otpOverlayEnabled = otpStore.isEnabled();
                }
                if (payloads[0] == null && payloads[2] == null) populateOfflineFilesLocked();
            }
        }
        if (skippedStale) {
            telemetry.flushAsync();
            return;
        }
        for (int i = 0; i < n; i++) {
            if (failed[i]) recordLog("warn", "GET " + REFRESH_PATHS[i] + " JSON parse error", "parse");
        }
        if (lcdFailed) recordLog("warn", "GET /api/lcd/settings JSON parse error", "parse");
        listener.onStateUpdated();
        telemetry.flushAsync();
    }

    void runSseLoop(long gen) {
        if (!isSseCurrent(gen)) return;
        refreshAllSync();
        while (isSseCurrent(gen)) {
            HttpURLConnection conn = null;
            LcdTelemetry.TraceContext tc = telemetry.newTraceContext();
            try {
                String token = readToken();
                conn = (HttpURLConnection) new URL(baseUrl + "/api/events").openConnection();
                synchronized (this) {
                    if (!isSseCurrent(gen)) break;
                    activeSseConn = conn;
                }
                conn.setRequestMethod("GET");
                conn.setConnectTimeout(3000);
                conn.setReadTimeout(20000);
                conn.setRequestProperty("traceparent", tc.traceparent);
                if (!token.isEmpty()) conn.setRequestProperty("Authorization", "Bearer " + token);
                long lastId;
                synchronized (state) { lastId = state.lastEventId; }
                if (lastId > 0) conn.setRequestProperty("Last-Event-ID", Long.toString(lastId));
                int code = conn.getResponseCode();
                if (code != 200) throw new IllegalStateException("SSE HTTP " + code);
                telemetry.recordLog("info", "SSE connected", "category", "sse", tc.traceId, tc.spanId);
                try (BufferedReader br = new BufferedReader(
                        new InputStreamReader(conn.getInputStream(), StandardCharsets.UTF_8))) {
                    SseParser.parseStream(br, false, new SseFrameHandler(this, gen));
                }
                if (!isSseCurrent(gen)) {
                    telemetry.recordLog("debug", "SSE stopped", "category", "sse", tc.traceId, tc.spanId);
                }
            } catch (Throwable t) {
                if (!isSseCurrent(gen)) {
                    telemetry.recordLog("debug", "SSE stopped", "category", "sse", tc.traceId, tc.spanId);
                    break;
                }
                String msg = t.getMessage();
                Log.w(TAG, "SSE disconnected: " + msg);
                telemetry.recordLog("warn", "SSE disconnected: " + msg, "category", "sse", tc.traceId, tc.spanId);
                synchronized (state) { populateOfflineFilesLocked(); }
                listener.onStateUpdated();
            } finally {
                synchronized (this) { if (activeSseConn == conn) activeSseConn = null; }
                if (conn != null) { try { conn.disconnect(); } catch (Throwable ignored) {} }
            }
            if (isSseCurrent(gen)) {
                long backoffMs = sseReconnectBackoffMs;
                telemetry.recordLog("debug", "SSE reconnect backoff " + backoffMs + "ms",
                        "category", "sse", tc.traceId, tc.spanId);
                try { Thread.sleep(backoffMs); } catch (InterruptedException ignored) { break; }
                if (isSseCurrent(gen)) refreshAllSync();
            }
        }
    }

    private static final class SseFrameHandler implements SseParser.FrameHandler {
        private final LcdClient client;
        private final long gen;
        private final LcdControlsSupport.ControlsEventData[] ctrlBuf = new LcdControlsSupport.ControlsEventData[1];

        SseFrameHandler(LcdClient client, long gen) { this.client = client; this.gen = gen; }

        @Override public boolean shouldContinue() { return client.isSseCurrent(gen); }

        @Override public void onComment() {
            synchronized (client.state) {
                if (client.state.linkState == LcdState.LINK_STALE) client.state.linkState = LcdState.LINK_LIVE;
            }
        }

        @Override public void onFrame(String id, String event, String data) {
            if (id != null && !id.isEmpty() && JsonScan.parseLongTrimmed(id, Long.MIN_VALUE) == Long.MIN_VALUE) {
                client.recordLog("warn", "SSE invalid id: " + id, "sse");
            }
            ctrlBuf[0] = null;
            int res;
            try {
                synchronized (client.state) {
                    res = SseParser.dispatchSseFrame(id, event, data, client.state, ctrlBuf);
                    if (res == SseParser.SSE_CONTROLS && ctrlBuf[0] != null) {
                        LcdControlsSupport.ControlsEventData ev = ctrlBuf[0];
                        client.state.controlsPreset = ev.preset;
                        client.state.controlsTwoButton = ev.interceptPowerButton;
                        if (client.state.controlsTwoButton) client.state.stockDoubleTapBack = false;
                        LcdControlsSupport.clampPage5Cursor(client.state);
                    } else if (res == SseParser.SSE_UPDATED) {
                        client.otpStore.setEnabled(client.state.otpOverlayEnabled);
                    }
                }
            } catch (Throwable t) {
                client.recordLog("warn", "SSE frame apply error: " + t.getMessage(), "sse");
                return;
            }
            if (res == SseParser.SSE_INVALID) {
                client.recordLog("warn", "SSE frame " + (event == null ? "" : event) + " JSON parse error", "sse");
                return;
            }
            if (res == SseParser.SSE_CONTROLS && ctrlBuf[0] != null) {
                LcdControlsSupport.ControlsEventData ev = ctrlBuf[0];
                client.listener.onControlsEvent(ev.kind, ev.command, ev.feedback, ev.preset, ev.interceptPowerButton);
                client.listener.onStateUpdated();
            } else if (res == SseParser.SSE_UPDATED) {
                client.listener.onStateUpdated();
            }
        }
    }

    private void populateOfflineFilesLocked() {
        String trial = readSmallFile(trialFile);
        if (trial != null && !trial.isEmpty()) {
            state.linkState = LcdState.LINK_RESTARTING;
            state.trialActive = true;
        } else {
            state.linkState = LcdState.LINK_OFFLINE;
        }
        String rb = readSmallFile(rollbackFile);
        if (rb != null && !rb.isEmpty()) state.lastRollbackReason = rb;
        String panic = readSmallFile(panicFile);
        if (panic != null && !panic.isEmpty()) state.lastPanicSummary = panic;
        state.otpOverlayEnabled = otpStore.isEnabled();
    }

    private String request(String method, String path, String jsonBody) {
        LcdTelemetry.TraceContext tc = telemetry.newTraceContext();
        long startNs = System.currentTimeMillis() * 1_000_000L;
        int status = 0;
        String err = null;
        HttpURLConnection conn = null;
        try {
            conn = (HttpURLConnection) new URL(baseUrl + path).openConnection();
            conn.setRequestMethod(method);
            conn.setConnectTimeout(2500);
            conn.setReadTimeout("GET".equals(method) ? 4000 : 15000);
            conn.setRequestProperty("traceparent", tc.traceparent);
            String token = readToken();
            if (!token.isEmpty()) conn.setRequestProperty("Authorization", "Bearer " + token);
            if (jsonBody != null) {
                byte[] bytes = jsonBody.getBytes(StandardCharsets.UTF_8);
                conn.setDoOutput(true);
                conn.setRequestProperty("Content-Type", "application/json");
                try (OutputStream os = conn.getOutputStream()) { os.write(bytes); }
            }
            status = conn.getResponseCode();
            boolean ok = status >= 200 && status < 300;
            if (!ok) err = "HTTP " + status;
            InputStream raw = ok ? conn.getInputStream() : conn.getErrorStream();
            if (raw == null) return null;
            try (InputStream is = raw) {
                if (!ok) {
                    String errBody = LcdTelemetry.redact(readLimitedUtf8(is, MAX_ERROR_BODY_BYTES));
                    if (!errBody.isEmpty()) err = "HTTP " + status + ": " + errBody;
                    return null;
                }
                ByteArrayOutputStream baos = new ByteArrayOutputStream(512);
                byte[] buf = new byte[4096];
                int n;
                int total = 0;
                while ((n = is.read(buf)) > 0) {
                    total += n;
                    if (total > MAX_RESPONSE_BODY_BYTES) {
                        err = "response exceeds " + MAX_RESPONSE_BODY_BYTES + " B";
                        return null;
                    }
                    baos.write(buf, 0, n);
                }
                return new String(baos.toByteArray(), StandardCharsets.UTF_8);
            }
        } catch (Throwable t) {
            err = t.getClass().getSimpleName() + (t.getMessage() != null ? ": " + t.getMessage() : "");
            return null;
        } finally {
            telemetry.recordApiSpan(tc, method, path, status, startNs,
                    System.currentTimeMillis() * 1_000_000L, err);
            if (conn != null) { try { conn.disconnect(); } catch (Throwable ignored) {} }
        }
    }

    private static String readLimitedUtf8(InputStream is, int maxBytes) throws Exception {
        byte[] out = new byte[maxBytes];
        int total = 0;
        while (total < maxBytes) {
            int n = is.read(out, total, maxBytes - total);
            if (n <= 0) break;
            total += n;
        }
        return total <= 0 ? "" : new String(out, 0, total, StandardCharsets.UTF_8).replace('\r', ' ').replace('\n', ' ').trim();
    }

    synchronized String readToken() {
        if (tokenFile != null && tokenFile.isFile() && tokenFile.canRead()) {
            long mtime = tokenFile.lastModified();
            long len = tokenFile.length();
            if (mtime == cachedTokenMtime && len == cachedTokenLen && !cachedToken.isEmpty()) return cachedToken;
            String s = readSmallFile(tokenFile);
            if (s != null && !s.isEmpty()) {
                cachedTokenMtime = mtime;
                cachedTokenLen = len;
                cachedToken = s;
                return s;
            }
        }
        if (missingTokenLogged.compareAndSet(false, true)) {
            recordLog("warn", "missing or unreadable lcd.token: " + tokenFile.getPath(), "auth");
        }
        return "";
    }

    private static String readSmallFile(File f) {
        if (f == null || !f.isFile() || !f.canRead()) return null;
        try (FileInputStream fis = new FileInputStream(f)) {
            byte[] buf = new byte[2048];
            int n = fis.read(buf);
            return n <= 0 ? null : new String(buf, 0, n, StandardCharsets.UTF_8).trim();
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static void runAsync(Runnable r) {
        new Thread(r, "linklan-lcd-op").start();
    }
}
