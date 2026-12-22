package com.openlinklan.lcd;

import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.ServerSocket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/**
 * HTTP, JSON, /_sim/state, and /_sim/scenario helpers for LcdLiveSimRunner (Java 8 compatible).
 */
final class SimHttpHelper {
    private SimHttpHelper() {}

    static String httpGet(String urlStr, String bearerToken) throws IOException {
        return httpRequest("GET", urlStr, bearerToken, null);
    }

    static String httpPostJson(String urlStr, String bearerToken, String jsonBody) throws IOException {
        return httpRequest("POST", urlStr, bearerToken, jsonBody);
    }

    static String httpRequest(String method, String urlStr, String bearerToken, String jsonBody) throws IOException {
        HttpURLConnection conn = null;
        try {
            conn = (HttpURLConnection) new URL(urlStr).openConnection();
            conn.setRequestMethod(method);
            conn.setConnectTimeout(4000);
            conn.setReadTimeout(8000);
            if (bearerToken != null && !bearerToken.isEmpty()) {
                conn.setRequestProperty("Authorization", "Bearer " + bearerToken);
            }
            if (jsonBody != null) {
                byte[] bytes = jsonBody.getBytes(StandardCharsets.UTF_8);
                conn.setDoOutput(true);
                conn.setRequestProperty("Content-Type", "application/json");
                try (OutputStream os = conn.getOutputStream()) {
                    os.write(bytes);
                }
            }
            int code = conn.getResponseCode();
            InputStream is = (code >= 200 && code < 300) ? conn.getInputStream() : conn.getErrorStream();
            String body = readStream(is);
            if (code < 200 || code >= 300) {
                throw new IOException(method + " " + urlStr + " returned HTTP " + code + ": " + body);
            }
            return body;
        } finally {
            if (conn != null) {
                conn.disconnect();
            }
        }
    }

    static JSONObject getSimState(String controlUrl) throws IOException {
        String raw = httpGet(controlUrl + "/_sim/state", null);
        JSONObject m = SseParser.parseObject(raw);
        if (m == null) {
            throw new IllegalStateException("Invalid /_sim/state JSON: " + raw);
        }
        return m;
    }

    static void postScenario(String controlUrl, String jsonBody) throws IOException {
        String raw = httpPostJson(controlUrl + "/_sim/scenario", null, jsonBody);
        JSONObject m = SseParser.parseObject(raw);
        if (m == null || !SseParser.boolVal(m, "ok", false)) {
            throw new IllegalStateException("Scenario failed (" + jsonBody + "): " + raw);
        }
    }

    static boolean readSimSmartCharging(JSONObject simState) {
        JSONObject sysfs = simState.optJSONObject("sysfs");
        if (sysfs == null) {
            throw new IllegalStateException("Missing sysfs in /_sim/state");
        }
        Object val = sysfs.opt("enable_sc");
        if (val instanceof Boolean) {
            return (Boolean) val;
        }
        if (val instanceof Number) {
            return ((Number) val).intValue() != 0;
        }
        if (val instanceof String) {
            String s = ((String) val).trim();
            return "1".equals(s) || "true".equalsIgnoreCase(s);
        }
        throw new IllegalStateException("Missing sysfs.enable_sc in /_sim/state");
    }

    static boolean matchesSimTailscale(JSONObject simState, boolean expectedRunning) {
        JSONObject shims = simState.optJSONObject("shims");
        if (shims == null || !shims.has("tailscale")) {
            return false;
        }
        Object ts = shims.opt("tailscale");
        if (ts instanceof Boolean) {
            return ((Boolean) ts) == expectedRunning;
        }
        if (ts instanceof String) {
            String s = ((String) ts).toLowerCase();
            boolean isUp = s.contains("running") || "up".equals(s) || "true".equals(s);
            return isUp == expectedRunning;
        }
        JSONObject tsObj = shims.optJSONObject("tailscale");
        if (tsObj != null) {
            if (tsObj.has("running")) {
                return SseParser.boolVal(tsObj, "running", !expectedRunning) == expectedRunning;
            }
            if (tsObj.has("up")) {
                return SseParser.boolVal(tsObj, "up", !expectedRunning) == expectedRunning;
            }
            if (tsObj.has("enabled")) {
                return SseParser.boolVal(tsObj, "enabled", !expectedRunning) == expectedRunning;
            }
            if (tsObj.has("state")) {
                String st = SseParser.str(tsObj, "state", "");
                return ("running".equalsIgnoreCase(st) || "up".equalsIgnoreCase(st)) == expectedRunning;
            }
        }
        return false;
    }

    static int findUnusedLoopbackPort() throws IOException {
        try (ServerSocket ss = new ServerSocket(0)) {
            return ss.getLocalPort();
        }
    }

    static String readUtf8IfExists(File file) throws IOException {
        if (!file.isFile()) {
            return "";
        }
        return new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8).trim();
    }

    static void deleteRecursive(File f) {
        if (f == null || !f.exists()) {
            return;
        }
        File[] children = f.listFiles();
        if (children != null) {
            for (File c : children) {
                deleteRecursive(c);
            }
        }
        f.delete();
    }

    private static String readStream(InputStream is) throws IOException {
        if (is == null) {
            return "";
        }
        byte[] buf = new byte[4096];
        StringBuilder sb = new StringBuilder();
        int n;
        while ((n = is.read(buf)) > 0) {
            sb.append(new String(buf, 0, n, StandardCharsets.UTF_8));
        }
        return sb.toString();
    }
}
