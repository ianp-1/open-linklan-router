package com.openlinklan.bootstub;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.telephony.SmsMessage;
import android.util.Log;

import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;

public final class SmsReceiver extends BroadcastReceiver {
    private static final String TAG = "LinklanSmsRx";
    private static final String TOKEN_PATH = "/data/local/linklan-agent/stub.token";
    private static final String STATE_PORT_PATH = "/data/local/linklan-agent/state/agent_port";
    private static final String IPC_PORT_PATH = "/data/local/linklan-agent/ipc/agent_port";
    private static final int DEFAULT_AGENT_PORT = 9090;
    private static final String SMS_INGEST_PATH = "/_internal/boot-stub/sms";

    private static final class SmsAccum {
        final StringBuilder body = new StringBuilder();
        boolean flash;
        int segments;
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null) return;
        String action = intent.getAction();
        if (!"android.provider.Telephony.SMS_RECEIVED".equals(action)
                && !"android.provider.Telephony.DATA_SMS_RECEIVED".equals(action)) return;
        Bundle extras = intent.getExtras();
        if (extras == null) return;
        Object[] pdus = (Object[]) extras.get("pdus");
        if (pdus == null || pdus.length == 0) return;
        String format = extras.getString("format");
        int subId = extras.getInt("subscription", extras.getInt("android.telephony.extra.SUBSCRIPTION_INDEX", -1));
        int slot = extras.getInt("slot", extras.getInt("android.telephony.extra.SLOT_INDEX", 1));

        Map<String, SmsAccum> grouped = new LinkedHashMap<>();
        long timestampMs = System.currentTimeMillis();
        for (Object pduObj : pdus) {
            if (!(pduObj instanceof byte[])) continue;
            SmsMessage msg = SmsMessage.createFromPdu((byte[]) pduObj, format);
            if (msg == null) continue;
            String addr = msg.getDisplayOriginatingAddress();
            if (addr == null || addr.isEmpty()) addr = msg.getOriginatingAddress();
            if (addr == null) addr = "unknown";
            String part = msg.getDisplayMessageBody();
            if (part == null && msg.getUserData() != null) part = new String(msg.getUserData(), StandardCharsets.UTF_8);
            SmsAccum acc = grouped.get(addr);
            if (acc == null) {
                acc = new SmsAccum();
                grouped.put(addr, acc);
            }
            if (part != null) acc.body.append(part);
            if (msg.getMessageClass() == SmsMessage.MessageClass.CLASS_0) acc.flash = true;
            acc.segments++;
            if (msg.getTimestampMillis() > 0) timestampMs = msg.getTimestampMillis();
        }
        if (grouped.isEmpty()) return;
        final PendingResult pending = goAsync();
        final long ts = timestampMs;
        new Thread(() -> forwardMessages(pending, grouped, subId, slot, ts), "linklan-sms-rx").start();
    }

    private static void forwardMessages(
            PendingResult pending, Map<String, SmsAccum> grouped, int subId, int slot, long timestampMs) {
        try {
            String token = readToken();
            String url = agentUrl(SMS_INGEST_PATH);
            for (Map.Entry<String, SmsAccum> entry : grouped.entrySet()) {
                SmsAccum acc = entry.getValue();
                String body = acc.body.toString();
                JSONObject json = new JSONObject()
                        .put("address", entry.getKey())
                        .put("body", body)
                        .put("subscription_id", subId)
                        .put("slot", slot)
                        .put("is_flash", acc.flash)
                        .put("segments", acc.segments)
                        .put("encoding", isGsm7Compatible(body) ? "gsm7" : "ucs2")
                        .put("timestamp_ms", timestampMs);
                postLocalJson(url, token, json.toString());
            }
        } catch (Throwable t) {
            Log.e(TAG, "failed to forward SMS to agent", t);
        } finally {
            pending.finish();
        }
    }

    static String agentUrl(String path) { return "http://127.0.0.1:" + readAgentPort() + path; }

    static int readAgentPort() {
        int fromState = readPortFile(STATE_PORT_PATH);
        if (fromState > 0) return fromState;
        int fromIpc = readPortFile(IPC_PORT_PATH);
        return fromIpc > 0 ? fromIpc : DEFAULT_AGENT_PORT;
    }

    private static int readPortFile(String path) {
        String line = readFirstLine(path);
        if (line.isEmpty()) return -1;
        try {
            int port = Integer.parseInt(line);
            return (port >= 1 && port <= 65535) ? port : -1;
        } catch (NumberFormatException ignored) {
            return -1;
        }
    }

    static String readToken() { return readFirstLine(TOKEN_PATH); }

    private static String readFirstLine(String path) {
        File file = new File(path);
        if (!file.isFile() || !file.canRead()) return "";
        try (BufferedReader br = new BufferedReader(
                new InputStreamReader(new FileInputStream(file), StandardCharsets.UTF_8))) {
            String line = br.readLine();
            return line == null ? "" : line.trim();
        } catch (Throwable ignored) {
            return "";
        }
    }

    static void postLocalJson(String urlStr, String token, String body) throws Exception {
        int code = ReplyBridge.postLoopbackJson(urlStr, token, null, body, 3000);
        if (code >= 400) Log.w(TAG, "agent returned HTTP " + code + " for " + urlStr);
    }

    private static boolean isGsm7Compatible(String text) {
        for (int i = 0; i < text.length(); i++) {
            if (text.charAt(i) > 0x7F) return false;
        }
        return true;
    }
}
