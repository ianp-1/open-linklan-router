package com.openlinklan.bootstub;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ContentResolver;
import android.content.ContentUris;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.telephony.SmsManager;
import android.telephony.SubscriptionManager;
import android.telephony.TelephonyManager;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.Executor;

public final class ControlReceiver extends BroadcastReceiver {
    static final String TAG = "LinklanCtrl";
    private static final String DELIVERY_PATH = "/_internal/boot-stub/delivery";
    private static final Uri CARRIERS_URI = Uri.parse("content://telephony/carriers");
    private static final Uri PREFERAPN_URI = Uri.parse("content://telephony/carriers/preferapn");
    private static final Uri SMS_URI = Uri.parse("content://sms");
    private static final String ACT_SEND_SMS = "com.openlinklan.bootstub.ACTION_SEND_SMS";
    private static final String ACT_SMS_SENT = "com.openlinklan.bootstub.ACTION_SMS_SENT";
    private static final String ACT_SMS_DELIVERED = "com.openlinklan.bootstub.ACTION_SMS_DELIVERED";
    private static final String ACT_SET_SOFTAP = "com.openlinklan.bootstub.ACTION_SET_SOFTAP";
    private static final String ACT_GET_APNS = "com.openlinklan.bootstub.ACTION_GET_APNS";
    private static final String ACT_PUT_APN = "com.openlinklan.bootstub.ACTION_PUT_APN";
    private static final String ACT_DELETE_APN = "com.openlinklan.bootstub.ACTION_DELETE_APN";
    private static final String ACT_SET_SIM_SLOT = "com.openlinklan.bootstub.ACTION_SET_SIM_SLOT";
    private static final String ACT_GET_SMS = "com.openlinklan.bootstub.ACTION_GET_SMS";
    private static final String ACT_MARK_SMS_READ = "com.openlinklan.bootstub.ACTION_MARK_SMS_READ";
    private static final String ACT_DELETE_SMS = "com.openlinklan.bootstub.ACTION_DELETE_SMS";
    private static final String ACT_SET_DATA = "com.openlinklan.bootstub.ACTION_SET_DATA";
    private static final String ACT_WIFI_SCAN = "com.openlinklan.bootstub.ACTION_WIFI_SCAN";
    private static final String ACT_WIFI_CONNECT = "com.openlinklan.bootstub.ACTION_WIFI_CONNECT";
    private static final String ACT_WIFI_DISCONNECT = "com.openlinklan.bootstub.ACTION_WIFI_DISCONNECT";
    private static final String ACT_WIFI_FORGET = "com.openlinklan.bootstub.ACTION_WIFI_FORGET";
    private static final String ACT_SET_ETH_TETHER = "com.openlinklan.bootstub.ACTION_SET_ETH_TETHER";
    private static final String ACT_SET_ETH_IP_CONFIG = "com.openlinklan.bootstub.ACTION_SET_ETH_IP_CONFIG";
    private static final String ACT_GET_CONNECTIVITY = "com.openlinklan.bootstub.ACTION_GET_CONNECTIVITY";
    private static final int TETHERING_WIFI = 0;
    static final int TETHERING_ETHERNET = 5;
    private static final int WIFI_AP_STATE_DISABLED = 11;
    private static final int WIFI_AP_STATE_FAILED = 14;
    private static final String[] APN_COLS = {
        "_id", "name", "apn", "numeric", "mcc", "mnc", "protocol",
        "roaming_protocol", "type", "mtu", "carrier_enabled", "current",
        "user", "password", "authtype", "proxy", "port"
    };
    private static final String[] SMS_COLS = {
        "_id", "thread_id", "address", "body", "date", "read", "type", "sub_id", "status"
    };

    private interface ThrowingTask { void run() throws Exception; }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null || intent.getAction() == null) return;
        switch (intent.getAction()) {
            case ACT_SEND_SMS: handleSendSms(context, intent); break;
            case ACT_SMS_SENT: handleSmsReceipt(intent, false, getResultCode()); break;
            case ACT_SMS_DELIVERED: handleSmsReceipt(intent, true, getResultCode()); break;
            case ACT_SET_SOFTAP: runGoAsync("linklan-softap", "setSoftAp failed", () -> applySoftApConfig(context, intent)); break;
            case ACT_GET_APNS: runGoAsync("linklan-apns", "getApns failed", () -> ReplyBridge.writeJsonReply(intent, "getApns failed", () -> queryApnsJson(context))); break;
            case ACT_PUT_APN: runGoAsync("linklan-put-apn", "putApn failed", () -> handlePutApn(context, intent)); break;
            case ACT_DELETE_APN: runGoAsync("linklan-del-apn", "deleteApn failed", () -> handleDeleteApn(context, intent)); break;
            case ACT_SET_SIM_SLOT: runGoAsync("linklan-sim-slot", "setSimSlot failed", () -> handleSetSimSlot(context, intent)); break;
            case ACT_GET_SMS: runGoAsync("linklan-sms", "getSms failed", () -> ReplyBridge.writeJsonReply(intent, "getSms failed", () -> querySmsJson(context))); break;
            case ACT_MARK_SMS_READ: handleMarkSmsRead(context, intent); break;
            case ACT_DELETE_SMS: handleDeleteSms(context, intent); break;
            case ACT_SET_DATA: handleSetData(context, intent); break;
            case ACT_WIFI_SCAN: WanBridge.handleWifiScan(context, intent.getStringExtra("out_file")); break;
            case ACT_WIFI_CONNECT: runGoAsync("linklan-wifi-conn", "wifiConnect failed", () -> WanBridge.handleWifiConnect(context, intent)); break;
            case ACT_WIFI_DISCONNECT: WanBridge.handleWifiDisconnect(context, intent.getStringExtra("out_file")); break;
            case ACT_WIFI_FORGET: runGoAsync("linklan-wifi-forget", "wifiForget failed", () -> WanBridge.handleWifiForget(context, intent)); break;
            case ACT_SET_ETH_TETHER: runGoAsync("linklan-eth-tether", "setEthTether failed", () -> WanBridge.handleSetEthTether(context, intent)); break;
            case ACT_SET_ETH_IP_CONFIG: runGoAsync("linklan-eth-ip", "setEthIpConfig failed", () -> WanBridge.handleSetEthIpConfig(context, intent)); break;
            case ACT_GET_CONNECTIVITY: runGoAsync("linklan-conn", "getConnectivity failed", () -> ReplyBridge.writeJsonReply(intent, "getConnectivity failed", () -> WanBridge.queryConnectivityJson(context))); break;
            default: break;
        }
    }

    private void runGoAsync(String threadName, String errLabel, ThrowingTask task) {
        PendingResult pending = goAsync();
        new Thread(() -> {
            try { task.run(); }
            catch (Throwable t) { Log.e(TAG, errLabel, t); }
            finally { pending.finish(); }
        }, threadName).start();
    }

    private static void handleSendSms(Context context, Intent intent) {
        String recipient = intent.getStringExtra("recipient");
        String body = intent.getStringExtra("body");
        if (recipient == null || body == null) return;
        String msgId = intent.getStringExtra("message_id");
        int subId = intent.getIntExtra("subscription_id", -1);
        if (subId < 0 && intent.hasExtra("slot")) subId = resolveSubIdForSlot(context, intent.getIntExtra("slot", -1));
        SmsManager mgr = subId > 0 ? SmsManager.getSmsManagerForSubscriptionId(subId) : SmsManager.getDefault();
        ArrayList<String> parts = mgr.divideMessage(body);
        ArrayList<PendingIntent> sent = new ArrayList<>(parts.size());
        ArrayList<PendingIntent> deliv = new ArrayList<>(parts.size());
        String deliveryExtra = intent.getStringExtra("delivery_url");
        String deliveryUrl = ReplyBridge.isValidDeliveryUrl(deliveryExtra) ? deliveryExtra : null;
        int reqBase = msgId != null ? msgId.hashCode() : (int) System.currentTimeMillis();
        for (int i = 0; i < parts.size(); i++) {
            sent.add(makeSmsReceiptIntent(context, ACT_SMS_SENT, msgId, deliveryUrl, reqBase + i));
            deliv.add(makeSmsReceiptIntent(context, ACT_SMS_DELIVERED, msgId, deliveryUrl, reqBase + 1000 + i));
        }
        mgr.sendMultipartTextMessage(recipient, null, parts, sent, deliv);
    }

    private static PendingIntent makeSmsReceiptIntent(
            Context context, String action, String msgId, String deliveryUrl, int reqCode) {
        Intent receipt = new Intent(context, ControlReceiver.class).setAction(action).putExtra("message_id", msgId);
        if (deliveryUrl != null) receipt.putExtra("delivery_url", deliveryUrl);
        return PendingIntent.getBroadcast(context, reqCode, receipt, PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private static int resolveSubIdForSlot(Context context, int slot) {
        if (slot < 0) return -1;
        try {
            Object sm = context.getSystemService(Context.TELEPHONY_SUBSCRIPTION_SERVICE);
            if (sm == null) return -1;
            Object info = sm.getClass().getMethod("getActiveSubscriptionInfoForSimSlotIndex", int.class).invoke(sm, slot);
            if (info == null) return -1;
            Object val = info.getClass().getMethod("getSubscriptionId").invoke(info);
            return val instanceof Integer ? (Integer) val : -1;
        } catch (Throwable t) {
            Log.w(TAG, "resolveSubIdForSlot(" + slot + ") failed, falling back to default", t);
            return -1;
        }
    }

    private void handleSmsReceipt(Intent intent, boolean isDelivered, int resultCode) {
        String msgId = intent.getStringExtra("message_id");
        String extraUrl = intent.getStringExtra("delivery_url");
        String targetUrl = ReplyBridge.isValidDeliveryUrl(extraUrl) ? extraUrl : SmsReceiver.agentUrl(DELIVERY_PATH);
        String status = (resultCode == Activity.RESULT_OK) ? (isDelivered ? "delivered" : "sent") : "failed";
        runGoAsync("linklan-sms-tx", "receipt post failed", () -> {
            JSONObject json = new JSONObject()
                    .put("message_id", msgId == null ? "" : msgId)
                    .put("status", status)
                    .put("result_code", resultCode);
            SmsReceiver.postLocalJson(targetUrl, SmsReceiver.readToken(), json.toString());
        });
    }

    private static int getIntFieldOrDefault(Class<?> cls, String fieldName, int fallback) {
        try {
            return cls.getField(fieldName).getInt(null);
        } catch (Throwable t) {
            Log.w(TAG, cls.getSimpleName() + "." + fieldName + " unavailable; using fallback " + fallback, t);
            return fallback;
        }
    }

    private static void applySoftApConfig(Context context, Intent intent) throws Exception {
        WifiManager wm = (WifiManager) context.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        boolean hasConfig = intent.hasExtra("ssid");
        if (wm != null && hasConfig) {
            Class<?> softApClass = Class.forName("android.net.wifi.SoftApConfiguration");
            SoftApIntentMapper.Constants constants = new SoftApIntentMapper.Constants(
                    softApClass.getField("BAND_2GHZ").getInt(null),
                    softApClass.getField("BAND_5GHZ").getInt(null),
                    softApClass.getField("SECURITY_TYPE_OPEN").getInt(null),
                    softApClass.getField("SECURITY_TYPE_WPA2_PSK").getInt(null),
                    getIntFieldOrDefault(softApClass, "SECURITY_TYPE_WPA3_SAE_TRANSITION", 2),
                    getIntFieldOrDefault(softApClass, "SECURITY_TYPE_WPA3_SAE", 3));
            SoftApIntentMapper.Spec spec = SoftApIntentMapper.fromExtras(
                    constants,
                    intent.getStringExtra("ssid"), intent.getStringExtra("passphrase"),
                    intent.getStringExtra("security_type"), intent.getStringExtra("band"),
                    intent.getIntExtra("channel", 0), intent.getBooleanExtra("hidden", false),
                    intent.getIntExtra("max_clients", 10), intent.getIntExtra("auto_shutdown_minutes", 0),
                    intent.getStringExtra("country_code"), intent.getBooleanExtra("ap_isolate", false));

            Class<?> builderClass = Class.forName("android.net.wifi.SoftApConfiguration$Builder");
            Object b = builderClass.getConstructor().newInstance();
            SoftApIntentMapper.WarningLogger logger = msg -> Log.w(TAG, msg);
            SoftApIntentMapper.BuilderTarget target = new SoftApIntentMapper.BuilderTarget() {
                @Override public void setSsid(String v) throws Exception { builderClass.getMethod("setSsid", String.class).invoke(b, v); }
                @Override public void setBand(int v) throws Exception { builderClass.getMethod("setBand", int.class).invoke(b, v); }
                @Override public void setChannel(int ch, int cb) throws Exception { builderClass.getMethod("setChannel", int.class, int.class).invoke(b, ch, cb); }
                @Override public void setHiddenSsid(boolean v) throws Exception { builderClass.getMethod("setHiddenSsid", boolean.class).invoke(b, v); }
                @Override public void setMaxNumberOfClients(int v) throws Exception { builderClass.getMethod("setMaxNumberOfClients", int.class).invoke(b, v); }
                @Override public void setPassphrase(String p, int st) throws Exception { builderClass.getMethod("setPassphrase", String.class, int.class).invoke(b, p, st); }
                @Override public void setAutoShutdownEnabled(boolean v) throws Exception { builderClass.getMethod("setAutoShutdownEnabled", boolean.class).invoke(b, v); }
                @Override public void setShutdownTimeoutMillis(long v) throws Exception { builderClass.getMethod("setShutdownTimeoutMillis", long.class).invoke(b, v); }
                @Override public void setClientIsolationEnabled(boolean v) throws Exception {
                    for (String methodName : new String[]{"setClientIsolationEnabled", "setApIsolationEnabled"}) {
                        try { builderClass.getMethod(methodName, boolean.class).invoke(b, v); return; }
                        catch (NoSuchMethodException ignored) {}
                    }
                    throw new NoSuchMethodException("setClientIsolationEnabled");
                }
            };
            SoftApIntentMapper.applyBuilder(spec, target, logger);
            Object cfg = builderClass.getMethod("build").invoke(b);
            try { WifiManager.class.getMethod("setSoftApConfiguration", softApClass).invoke(wm, cfg); }
            catch (NoSuchMethodException e) { WifiManager.class.getMethod("setApConfiguration", softApClass, boolean.class).invoke(wm, cfg, true); }
            SoftApIntentMapper.applyCountryCode(spec,
                    cc -> WifiManager.class.getMethod("setCountryCode", String.class).invoke(wm, cc), logger);
        }
        boolean enabled = intent.getBooleanExtra("enabled", true);
        boolean restart = hasConfig || !enabled || getWifiApState(context) != WIFI_AP_STATE_DISABLED;
        setTetheringEnabled(context, TETHERING_WIFI, enabled, restart);
    }

    private static int getWifiApState(Context context) {
        try {
            WifiManager wm = (WifiManager) context.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm == null) return -1;
            Object val = WifiManager.class.getMethod("getWifiApState").invoke(wm);
            return val instanceof Integer ? (Integer) val : -1;
        } catch (Throwable t) {
            Log.w(TAG, "getWifiApState failed", t);
            return -1;
        }
    }

    private static void waitForWifiApDisabled(Context context, long timeoutMs) throws InterruptedException {
        int state = getWifiApState(context);
        if (state < 0) { Thread.sleep(1500); return; }
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (state != WIFI_AP_STATE_DISABLED && state != WIFI_AP_STATE_FAILED && System.currentTimeMillis() < deadline) {
            Thread.sleep(100);
            state = getWifiApState(context);
            if (state < 0) { Thread.sleep(1200); return; }
        }
        Thread.sleep(150);
    }

    static boolean setTetheringEnabled(Context context, int tetherType, boolean enabled, boolean restart) throws Exception {
        Object tm = context.getSystemService("tethering");
        if (tm == null) return false;
        Class<?> tmClass = tm.getClass();
        if (restart || !enabled) tmClass.getMethod("stopTethering", int.class).invoke(tm, tetherType);
        if (enabled) {
            if (restart) {
                if (tetherType == TETHERING_WIFI) waitForWifiApDisabled(context, 4000L);
                else Thread.sleep(250);
            }
            Class<?> reqClass = Class.forName("android.net.TetheringManager$TetheringRequest");
            Class<?> builderClass = Class.forName("android.net.TetheringManager$TetheringRequest$Builder");
            Object tetherReq = builderClass.getMethod("build")
                    .invoke(builderClass.getConstructor(int.class).newInstance(tetherType));
            Class<?> cbClass = Class.forName("android.net.TetheringManager$StartTetheringCallback");
            Object cb = Proxy.newProxyInstance(
                    cbClass.getClassLoader(), new Class<?>[]{cbClass}, (proxy, method, args) -> {
                        if (method.getName().contains("Failed")) {
                            Log.w(TAG, "startTethering failed type=" + tetherType + " args=" + Arrays.toString(args));
                        }
                        return null;
                    });
            Executor exec = Runnable::run;
            tmClass.getMethod("startTethering", reqClass, Executor.class, cbClass).invoke(tm, tetherReq, exec, cb);
        }
        return true;
    }

    private static int resolveActiveSubId(Context context) {
        int subId = SubscriptionManager.getDefaultDataSubscriptionId();
        if (subId > 0) return subId;
        int slot1 = resolveSubIdForSlot(context, 1);
        return slot1 > 0 ? slot1 : resolveSubIdForSlot(context, 0);
    }

    private static String resolveSimNumeric(Context context, int subId) {
        TelephonyManager tm = (TelephonyManager) context.getSystemService(Context.TELEPHONY_SERVICE);
        if (tm != null && subId > 0) {
            try {
                TelephonyManager subTm = tm.createForSubscriptionId(subId);
                String op = subTm != null ? subTm.getSimOperator() : null;
                if (op != null && !op.isEmpty()) return op;
            } catch (Throwable t) {
                Log.w(TAG, "createForSubscriptionId(" + subId + ") failed", t);
            }
        }
        if (subId > 0) {
            try {
                Object sm = context.getSystemService(Context.TELEPHONY_SUBSCRIPTION_SERVICE);
                if (sm != null) {
                    Object info = sm.getClass().getMethod("getActiveSubscriptionInfo", int.class).invoke(sm, subId);
                    if (info != null) {
                        Object mcc = info.getClass().getMethod("getMccString").invoke(info);
                        Object mnc = info.getClass().getMethod("getMncString").invoke(info);
                        if (mcc instanceof String && mnc instanceof String
                                && !((String) mcc).isEmpty() && !((String) mnc).isEmpty()) {
                            return ((String) mcc) + ((String) mnc);
                        }
                    }
                }
            } catch (Throwable t) {
                Log.w(TAG, "getActiveSubscriptionInfo(" + subId + ") failed", t);
            }
        }
        String fallback = tm != null ? tm.getSimOperator() : "";
        return fallback == null ? "" : fallback;
    }

    private static Uri[] preferApnUris(int subId) {
        return subId > 0
                ? new Uri[]{Uri.parse("content://telephony/carriers/preferapn/subId/" + subId), PREFERAPN_URI}
                : new Uri[]{PREFERAPN_URI};
    }

    private static long queryPreferredApnId(ContentResolver cr, int subId) {
        for (Uri uri : preferApnUris(subId)) {
            try (Cursor c = cr.query(uri, new String[]{"_id"}, null, null, null)) {
                if (c != null && c.moveToFirst()) return c.getLong(0);
            } catch (Throwable ignored) {}
        }
        return -1L;
    }

    private static void setPreferredApn(ContentResolver cr, int subId, long rowId) {
        if (rowId < 0) return;
        ContentValues cv = new ContentValues();
        cv.put("apn_id", rowId);
        for (Uri uri : preferApnUris(subId)) {
            try {
                if (cr.update(uri, cv, null, null) > 0) return;
            } catch (Throwable t) {
                Log.w(TAG, "setPreferredApn failed for " + uri, t);
            }
        }
    }

    private static void handleSetSimSlot(Context context, Intent intent) {
        int slot;
        try { slot = ModemApnIntentHelper.parseSlotJson(intent.getStringExtra("json")); }
        catch (Throwable t) { Log.w(TAG, "setSimSlot invalid payload: " + t.getClass().getSimpleName()); return; }
        int subId = resolveSubIdForSlot(context, slot);
        if (subId > 0) {
            try {
                Object sm = context.getSystemService(Context.TELEPHONY_SUBSCRIPTION_SERVICE);
                if (sm != null) sm.getClass().getMethod("setDefaultDataSubId", int.class).invoke(sm, subId);
                else Log.w(TAG, "setSimSlot: SubscriptionManager unavailable");
            } catch (Throwable t) {
                Log.w(TAG, "setDefaultDataSubId(" + subId + ") unavailable or failed", t);
            }
        } else {
            Log.w(TAG, "setSimSlot: no active subscription for slot " + slot);
        }
        ReplyBridge.writeJsonReply(intent, "setSimSlot reply failed",
                () -> new JSONObject().put("slot", slot).put("telephony_sub_id", subId));
    }

    private static void handleDeleteApn(Context context, Intent intent) {
        try {
            long rowId = ModemApnIntentHelper.parseApnIdJson(intent.getStringExtra("json"));
            context.getContentResolver().delete(CARRIERS_URI, "_id = ?", new String[]{String.valueOf(rowId)});
            ReplyBridge.writeJsonReply(intent, "deleteApn reply failed", () -> queryApnsJson(context));
        } catch (Throwable t) {
            Log.e(TAG, "deleteApn failed: " + t.getClass().getSimpleName());
        }
    }

    private static void handlePutApn(Context context, Intent intent) {
        String jsonStr = intent.getStringExtra("json");
        if (jsonStr == null || jsonStr.isEmpty()) return;
        try {
            JSONObject req = new JSONObject(jsonStr);
            int subId = resolveActiveSubId(context);
            String numeric = resolveSimNumeric(context, subId);
            ContentValues cv = new ContentValues();
            cv.put("name", req.getString("name"));
            cv.put("apn", req.getString("apn"));
            cv.put("protocol", req.optString("protocol", "IPV4V6"));
            cv.put("roaming_protocol", req.optString("roaming_protocol", "IPV4V6"));
            cv.put("type", req.optString("type", "default,supl"));
            if (req.has("mtu") && !req.isNull("mtu")) {
                int mtuVal = req.getInt("mtu");
                if (mtuVal > 0) cv.put("mtu", mtuVal);
            }
            putIfPresentStr(req, cv, "user");
            putIfPresentStr(req, cv, "password");
            putIfPresentStr(req, cv, "proxy");
            if (req.has("auth_type") && !req.isNull("auth_type")) {
                cv.put("authtype", ModemApnIntentHelper.requireValidAuthType(req.getInt("auth_type")));
            }
            if (req.has("port") && !req.isNull("port")) {
                cv.put("port", ModemApnIntentHelper.formatPortForColumn(req.getInt("port")));
            }
            String reqMcc = (req.has("mcc") && !req.isNull("mcc")) ? req.getString("mcc") : null;
            String reqMnc = (req.has("mnc") && !req.isNull("mnc")) ? req.getString("mnc") : null;
            boolean hasOverride = ModemApnIntentHelper.isValidMcc(reqMcc == null ? null : reqMcc.trim())
                    && ModemApnIntentHelper.isValidMnc(reqMnc == null ? null : reqMnc.trim());
            ModemApnIntentHelper.NumericParts parts = ModemApnIntentHelper.resolveNumericOverride(reqMcc, reqMnc, numeric);
            ContentResolver cr = context.getContentResolver();
            if (req.has("id") && !req.isNull("id")) {
                if (hasOverride && parts != null) putNumeric(cv, parts);
                long rowId = req.getLong("id");
                cr.update(ContentUris.withAppendedId(CARRIERS_URI, rowId), cv, null, null);
                setPreferredApn(cr, subId, rowId);
            } else {
                cv.put("carrier_enabled", 1);
                cv.put("current", 1);
                cv.put("edited", 1);
                if (parts != null) putNumeric(cv, parts);
                Uri inserted = cr.insert(CARRIERS_URI, cv);
                if (inserted != null) setPreferredApn(cr, subId, ContentUris.parseId(inserted));
            }
            ReplyBridge.writeJsonReply(intent, "putApn reply failed", () -> queryApnsJson(context));
        } catch (Throwable t) {
            Log.e(TAG, "putApn failed: " + t.getClass().getSimpleName());
        }
    }

    private static void putIfPresentStr(JSONObject req, ContentValues cv, String key) throws Exception {
        if (req.has(key) && !req.isNull(key)) cv.put(key, req.getString(key));
    }

    private static void putNumeric(ContentValues cv, ModemApnIntentHelper.NumericParts p) {
        cv.put("numeric", p.numeric);
        cv.put("mcc", p.mcc);
        cv.put("mnc", p.mnc);
    }

    private static JSONObject queryApnsJson(Context context) throws Exception {
        int subId = resolveActiveSubId(context);
        String numeric = resolveSimNumeric(context, subId);
        JSONArray arr = new JSONArray();
        ContentResolver cr = context.getContentResolver();
        long prefId = queryPreferredApnId(cr, subId);
        if (!numeric.isEmpty()) appendApnRows(cr, "numeric = ?", new String[]{numeric}, 50, prefId, arr);
        if (arr.length() == 0) appendApnRows(cr, "current = 1", null, 50, prefId, arr);
        return new JSONObject().put("active_sub_id", subId).put("apns", arr);
    }

    private static void appendApnRows(
            ContentResolver cr, String selection, String[] selectionArgs, int limit, long prefId, JSONArray arr) throws Exception {
        try (Cursor c = cr.query(CARRIERS_URI, APN_COLS, selection, selectionArgs, "_id ASC")) {
            if (c == null) return;
            while (c.moveToNext() && arr.length() < limit) {
                long id = c.getLong(0);
                int mtuVal = c.isNull(9) ? 0 : c.getInt(9);
                String userVal = ModemApnIntentHelper.emptyToNull(safeStr(c, 12));
                Integer authTypeVal = c.isNull(14) ? null : ModemApnIntentHelper.normalizeAuthTypeOrNull(c.getInt(14));
                String proxyVal = ModemApnIntentHelper.emptyToNull(safeStr(c, 15));
                Integer portVal = ModemApnIntentHelper.parseApnPort(c.getString(16));
                arr.put(new JSONObject()
                        .put("id", id)
                        .put("name", safeStr(c, 1)).put("apn", safeStr(c, 2))
                        .put("numeric", safeStr(c, 3)).put("mcc", safeStr(c, 4)).put("mnc", safeStr(c, 5))
                        .put("protocol", safeStr(c, 6)).put("roaming_protocol", safeStr(c, 7)).put("type", safeStr(c, 8))
                        .put("mtu", mtuVal > 0 ? mtuVal : JSONObject.NULL)
                        .put("carrier_enabled", c.getInt(10) != 0)
                        .put("active", prefId >= 0 ? (id == prefId) : (c.getInt(11) != 0))
                        .put("ipv6_dotted_raw", JSONObject.NULL)
                        .put("user", userVal != null ? userVal : JSONObject.NULL)
                        .put("has_password", ModemApnIntentHelper.hasPassword(c.getString(13)))
                        .put("auth_type", authTypeVal != null ? authTypeVal : JSONObject.NULL)
                        .put("proxy", proxyVal != null ? proxyVal : JSONObject.NULL)
                        .put("port", portVal != null ? portVal : JSONObject.NULL));
            }
        }
    }

    private static int resolveSlotForSubId(Context context, int subId, Map<Integer, Integer> cache) {
        if (subId <= 0) return -1;
        Integer cached = cache.get(subId);
        if (cached != null) return cached;
        int slot = -1;
        try {
            Object sm = context.getSystemService(Context.TELEPHONY_SUBSCRIPTION_SERVICE);
            if (sm != null) {
                Object info = sm.getClass().getMethod("getActiveSubscriptionInfo", int.class).invoke(sm, subId);
                if (info != null) {
                    Object val = info.getClass().getMethod("getSimSlotIndex").invoke(info);
                    if (val instanceof Integer) slot = (Integer) val;
                }
            }
        } catch (Throwable ignored) {}
        cache.put(subId, slot);
        return slot;
    }

    private static JSONArray querySmsJson(Context context) throws Exception {
        JSONArray arr = new JSONArray();
        Map<Integer, Integer> slotCache = new HashMap<>();
        try (Cursor c = context.getContentResolver().query(SMS_URI, SMS_COLS, null, null, "date DESC")) {
            if (c == null) return arr;
            while (c.moveToNext() && arr.length() < 500) {
                String addr = safeStr(c, 2).trim();
                int subId = c.getInt(7);
                int slot = resolveSlotForSubId(context, subId, slotCache);
                JSONObject obj = new JSONObject()
                        .put("android_id", c.getLong(0))
                        .put("android_thread_id", c.getLong(1))
                        .put("address", addr.isEmpty() ? "Unknown" : addr)
                        .put("body", safeStr(c, 3))
                        .put("timestamp_ms", c.getLong(4))
                        .put("unread", c.getInt(5) == 0)
                        .put("direction", c.getInt(6) == 1 ? "inbound" : "outbound")
                        .put("sub_id", subId)
                        .put("status", c.getInt(8));
                if (slot == 0 || slot == 1) obj.put("slot", slot);
                arr.put(obj);
            }
        }
        return arr;
    }

    private static void handleMarkSmsRead(Context context, Intent intent) {
        try {
            long androidId = intent.getLongExtra("android_id", -1);
            String address = intent.getStringExtra("address");
            long maxDateMs = intent.getLongExtra("max_date_ms", -1);
            ContentValues cv = new ContentValues();
            cv.put("read", 1);
            cv.put("seen", 1);
            ContentResolver cr = context.getContentResolver();
            if (androidId > 0) {
                cr.update(SMS_URI, cv, "_id = ? AND read = 0", new String[]{String.valueOf(androidId)});
            } else if (address != null && !address.isEmpty()) {
                if (maxDateMs > 0) cr.update(SMS_URI, cv, "address = ? AND read = 0 AND date <= ?", new String[]{address, String.valueOf(maxDateMs)});
                else cr.update(SMS_URI, cv, "address = ? AND read = 0", new String[]{address});
            }
        } catch (Throwable t) {
            Log.w(TAG, "markSmsRead ignored", t);
        }
    }

    private static void handleDeleteSms(Context context, Intent intent) {
        try {
            long androidId = intent.getLongExtra("android_id", -1);
            String address = intent.getStringExtra("address");
            ContentResolver cr = context.getContentResolver();
            if (androidId > 0) cr.delete(SMS_URI, "_id = ?", new String[]{String.valueOf(androidId)});
            else if (address != null && !address.isEmpty()) cr.delete(SMS_URI, "address = ?", new String[]{address});
        } catch (Throwable t) {
            Log.w(TAG, "deleteSms ignored", t);
        }
    }

    private static void handleSetData(Context context, Intent intent) {
        TelephonyManager tm = (TelephonyManager) context.getSystemService(Context.TELEPHONY_SERVICE);
        if (tm == null) return;
        try {
            if (intent.hasExtra("mobile_data")) {
                TelephonyManager.class.getMethod("setDataEnabled", boolean.class)
                        .invoke(tm, intent.getBooleanExtra("mobile_data", true));
            }
            if (intent.hasExtra("data_roaming")) {
                TelephonyManager.class.getMethod("setDataRoamingEnabled", boolean.class)
                        .invoke(tm, intent.getBooleanExtra("data_roaming", false));
            }
        } catch (Throwable t) {
            Log.e(TAG, "setData failed", t);
        }
    }

    private static String safeStr(Cursor c, int idx) {
        String s = c.getString(idx);
        return s == null ? "" : s;
    }
}
