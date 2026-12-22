package com.openlinklan.bootstub;

import android.content.Intent;
import android.util.Log;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.Proxy;
import java.net.URL;
import java.nio.charset.StandardCharsets;

final class ReplyBridge {
    private static final String LOOPBACK_PREFIX = "http://127.0.0.1:";
    private static final String REPLY_SUFFIX = "/_internal/boot-stub/reply";
    private static final String DELIVERY_SUFFIX = "/_internal/boot-stub/delivery";
    private static final int TIMEOUT_MS = 1500;
    private static final int MAX_REQUEST_ID_LEN = 128;

    interface JsonSupplier {
        Object get() throws Exception;
    }

    private ReplyBridge() {}

    static void writeJsonReply(String outFile, String errLabel, JsonSupplier supplier) {
        if (outFile == null || outFile.isEmpty()) return;
        try {
            writeAtomicFile(new File(outFile), supplier.get().toString());
        } catch (Throwable t) {
            Log.e(ControlReceiver.TAG, errLabel + ": " + t.getClass().getSimpleName());
        }
    }

    static void writeJsonReply(Intent intent, String errLabel, JsonSupplier supplier) {
        if (intent == null) return;
        String outFile = intent.getStringExtra("out_file");
        String requestId = intent.getStringExtra("request_id");
        String replyUrl = intent.getStringExtra("reply_url");
        boolean hasCallback = requestId != null && !requestId.isEmpty() && replyUrl != null && !replyUrl.isEmpty();
        boolean hasOutFile = outFile != null && !outFile.isEmpty();
        if (!hasCallback && !hasOutFile) return;
        String payload;
        try {
            payload = supplier.get().toString();
        } catch (Throwable t) {
            Log.e(ControlReceiver.TAG, errLabel + ": " + t.getClass().getSimpleName());
            return;
        }
        if (hasCallback && postCallbackReply(replyUrl, requestId, payload)) return;
        if (hasOutFile) {
            try {
                writeAtomicFile(new File(outFile), payload);
            } catch (Throwable t) {
                Log.e(ControlReceiver.TAG, errLabel + ": " + t.getClass().getSimpleName());
            }
        }
    }

    static boolean isValidReplyUrl(String url) { return matchesLoopbackUrl(url, REPLY_SUFFIX); }
    static boolean isValidDeliveryUrl(String url) { return matchesLoopbackUrl(url, DELIVERY_SUFFIX); }

    private static boolean matchesLoopbackUrl(String url, String suffix) {
        if (url == null || !url.startsWith(LOOPBACK_PREFIX) || !url.endsWith(suffix)) return false;
        int start = LOOPBACK_PREFIX.length();
        int end = url.length() - suffix.length();
        int len = end - start;
        if (len < 1 || len > 5 || url.charAt(start) == '0') return false;
        int port = 0;
        for (int i = start; i < end; i++) {
            char c = url.charAt(i);
            if (c < '0' || c > '9') return false;
            port = port * 10 + (c - '0');
        }
        return port >= 1 && port <= 65535;
    }

    private static boolean isValidRequestId(String reqId) {
        if (reqId == null || reqId.isEmpty() || reqId.length() > MAX_REQUEST_ID_LEN) return false;
        for (int i = 0; i < reqId.length(); i++) {
            char c = reqId.charAt(i);
            if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || c == '-' || c == '_' || c == '.')) {
                return false;
            }
        }
        return true;
    }

    static int postLoopbackJson(String urlStr, String token, String requestId, String payload, int timeoutMs) throws Exception {
        HttpURLConnection conn = null;
        try {
            byte[] body = payload.getBytes(StandardCharsets.UTF_8);
            conn = (HttpURLConnection) new URL(urlStr).openConnection(Proxy.NO_PROXY);
            conn.setInstanceFollowRedirects(false);
            conn.setRequestMethod("POST");
            conn.setConnectTimeout(timeoutMs);
            conn.setReadTimeout(timeoutMs);
            conn.setUseCaches(false);
            conn.setDoOutput(true);
            conn.setFixedLengthStreamingMode(body.length);
            conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
            if (token != null && !token.isEmpty()) conn.setRequestProperty("Authorization", "Bearer " + token);
            if (requestId != null && !requestId.isEmpty()) conn.setRequestProperty("X-Request-Id", requestId);
            try (OutputStream os = conn.getOutputStream()) { os.write(body); }
            int code = conn.getResponseCode();
            try (InputStream is = code < 400 ? conn.getInputStream() : conn.getErrorStream()) {
                // close response stream cleanly
            } catch (Throwable ignored) {}
            return code;
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    private static boolean postCallbackReply(String replyUrl, String requestId, String payload) {
        if (!isValidReplyUrl(replyUrl) || !isValidRequestId(requestId)) return false;
        String token = SmsReceiver.readToken();
        if (token == null || token.isEmpty()) return false;
        try {
            int code = postLoopbackJson(replyUrl, token, requestId, payload, TIMEOUT_MS);
            return code >= 200 && code < 300;
        } catch (Throwable ignored) {
            return false;
        }
    }

    static void writeAtomicFile(File dest, String content) throws Exception {
        File parent = dest.getParentFile();
        if (parent != null) parent.mkdirs();
        File tmp = File.createTempFile("." + dest.getName() + ".", ".tmp", parent);
        try {
            try (FileOutputStream fos = new FileOutputStream(tmp)) {
                fos.write(content.getBytes(StandardCharsets.UTF_8));
                fos.getFD().sync();
            }
            try { android.system.Os.chmod(tmp.getAbsolutePath(), 0660); } catch (Throwable ignored) {}
            if (!tmp.renameTo(dest)) throw new IOException("rename failed: " + tmp + " -> " + dest);
        } catch (Throwable t) {
            tmp.delete();
            throw t;
        }
    }
}
