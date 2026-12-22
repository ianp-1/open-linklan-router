package com.openlinklan.lcd;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.IOException;
import java.util.List;

/**
 * Single-pass zero-DOM parser for SseEvent frames and REST JSON responses into LcdState.
 */
public final class SseParser {
    static final int SSE_INVALID = -1, SSE_IGNORED = 0, SSE_UPDATED = 1, SSE_CONTROLS = 2;
    static final int EP_STATUS = 0, EP_WAN = 1, EP_HEALTH = 2, EP_SOFTAP = 3, EP_CHARGING = 4,
            EP_THERMALS = 5, EP_THERMAL_GOV = 6, EP_DOH = 7, EP_RF_DIAG = 8,
            EP_AUTO_SIM = 9, EP_TRAFFIC = 10, EP_CONTROLS = 11, EP_LCD = 12, EP_TAILSCALE = 13,
            EP_SIGNAL_FINDER = 14, EP_RF_AUTO = 15;

    static final String[] WAN_ENUM = {"cellular", "wifi", "ethernet", "none"};
    static final String[] RF_AUTO_ENUM = {"disabled", "monitoring", "healing", "sweeping", "rollback_pending", "paused_mobile", "paused_esim"};
    static final String[] THERMAL_STAGE_ENUM = {"normal", "stage1", "stage2", "stage3"};
    static final String[] POWER_PROFILE_ENUM = {"auto", "performance", "balanced", "eco"};
    static final String[] DESK_PRESET_ENUM = {"off", "desk_50", "desk_60", "daily_80", "custom"};
    static final String[] DESK_ACTION_ENUM = {"desk_50", "desk_60", "daily_80", "off"};
    static final String[] RF_PRESET_ENUM = {"auto", "5g_midband", "long_range", "cool_lte"};

    static final int MAX_SSE_FRAME_CHARS = 256 * 1024;

    private SseParser() {}

    public interface FrameHandler {
        boolean shouldContinue();
        void onComment();
        void onFrame(String id, String event, String data);
    }

    public static void parseStream(BufferedReader br, boolean flushAtEof, FrameHandler handler) throws IOException {
        String eventId = null, eventName = null, singleData = null;
        StringBuilder dataBuf = null;
        boolean frameOversized = false;
        String line;
        while (handler.shouldContinue() && (line = br.readLine()) != null) {
            if (line.isEmpty()) {
                if (frameOversized) {
                    if (dataBuf != null) {
                        dataBuf.setLength(0);
                        if (dataBuf.capacity() > MAX_SSE_FRAME_CHARS) dataBuf = null;
                    }
                } else {
                    String payload = drainFrameData(singleData, dataBuf);
                    if (payload != null) handler.onFrame(eventId, eventName, payload);
                }
                eventId = null; eventName = null; singleData = null; frameOversized = false;
            } else if (line.charAt(0) == ':') {
                handler.onComment();
            } else if (line.startsWith("id:")) {
                eventId = JsonScan.trimSlice(line, 3, line.length());
            } else if (line.startsWith("event:")) {
                eventName = JsonScan.trimSlice(line, 6, line.length());
            } else if (line.startsWith("data:")) {
                if (frameOversized) continue;
                String chunk = JsonScan.trimSlice(line, 5, line.length());
                if (singleData == null && (dataBuf == null || dataBuf.length() == 0)) {
                    if (chunk.length() > MAX_SSE_FRAME_CHARS) {
                        frameOversized = true;
                    } else {
                        singleData = chunk;
                    }
                } else {
                    int existingLen = (dataBuf != null && dataBuf.length() > 0)
                            ? dataBuf.length()
                            : (singleData != null ? singleData.length() : 0);
                    int nextLen = existingLen + (existingLen > 0 ? 1 : 0) + chunk.length();
                    if (nextLen > MAX_SSE_FRAME_CHARS) {
                        frameOversized = true;
                        singleData = null;
                        if (dataBuf != null) dataBuf.setLength(0);
                        continue;
                    }
                    if (dataBuf == null) dataBuf = new StringBuilder(Math.min(MAX_SSE_FRAME_CHARS, nextLen + 64));
                    if (singleData != null) { dataBuf.append(singleData); singleData = null; }
                    if (dataBuf.length() > 0) dataBuf.append('\n');
                    dataBuf.append(chunk);
                }
            }
        }
        if (flushAtEof && !frameOversized && handler.shouldContinue()) {
            String payload = drainFrameData(singleData, dataBuf);
            if (payload != null) handler.onFrame(eventId, eventName, payload);
        }
    }

    public static void applySseStreamText(String rawStream, LcdState state) {
        if (rawStream == null || state == null) return;
        int len = rawStream.length(), i = 0;
        int idStart = -1, idEnd = -1, evStart = -1, evEnd = -1, dataStart = -1, dataEnd = -1;
        StringBuilder dataBuf = null;
        boolean frameOversized = false;
        while (i <= len) {
            int nl = (i < len) ? rawStream.indexOf('\n', i) : len;
            int lineEnd = (nl < 0) ? len : nl;
            int end = (lineEnd > i && rawStream.charAt(lineEnd - 1) == '\r') ? lineEnd - 1 : lineEnd;
            if (end == i) {
                if (frameOversized) {
                    if (dataBuf != null) dataBuf.setLength(0);
                } else {
                    flushStreamSlice(rawStream, idStart, idEnd, evStart, evEnd, dataStart, dataEnd, dataBuf, state);
                }
                idStart = evStart = dataStart = -1;
                frameOversized = false;
            } else if (rawStream.charAt(i) != ':') {
                if (rawStream.regionMatches(i, "id:", 0, 3)) { idStart = i + 3; idEnd = end; }
                else if (rawStream.regionMatches(i, "event:", 0, 6)) { evStart = i + 6; evEnd = end; }
                else if (rawStream.regionMatches(i, "data:", 0, 5)) {
                    if (frameOversized) {
                        if (nl < 0 || nl >= len) break;
                        i = nl + 1;
                        continue;
                    }
                    int s0 = i + 5, e0 = end;
                    while (s0 < e0 && rawStream.charAt(s0) <= ' ') s0++;
                    while (e0 > s0 && rawStream.charAt(e0 - 1) <= ' ') e0--;
                    int chunkLen = e0 - s0;
                    if (dataStart < 0 && (dataBuf == null || dataBuf.length() == 0)) {
                        if (chunkLen > MAX_SSE_FRAME_CHARS) {
                            frameOversized = true;
                        } else {
                            dataStart = s0; dataEnd = e0;
                        }
                    } else {
                        int existingLen = (dataBuf != null && dataBuf.length() > 0)
                                ? dataBuf.length()
                                : (dataStart >= 0 ? (dataEnd - dataStart) : 0);
                        int nextLen = existingLen + (existingLen > 0 ? 1 : 0) + chunkLen;
                        if (nextLen > MAX_SSE_FRAME_CHARS) {
                            frameOversized = true;
                            dataStart = -1;
                            if (dataBuf != null) dataBuf.setLength(0);
                        } else {
                            if (dataBuf == null) dataBuf = new StringBuilder(Math.min(MAX_SSE_FRAME_CHARS, nextLen + 64));
                            if (dataStart >= 0) { dataBuf.append(rawStream, dataStart, dataEnd); dataStart = -1; }
                            if (dataBuf.length() > 0) dataBuf.append('\n');
                            dataBuf.append(rawStream, s0, e0);
                        }
                    }
                }
            }
            if (nl < 0 || nl >= len) break;
            i = nl + 1;
        }
        if (!frameOversized) {
            flushStreamSlice(rawStream, idStart, idEnd, evStart, evEnd, dataStart, dataEnd, dataBuf, state);
        }
    }

    private static void flushStreamSlice(
            String raw, int idStart, int idEnd, int evStart, int evEnd,
            int dataStart, int dataEnd, StringBuilder dataBuf, LcdState state) {
        String idStr = idStart >= 0 ? JsonScan.trimSlice(raw, idStart, idEnd) : null;
        String evStr = evStart >= 0 ? JsonScan.trimSlice(raw, evStart, evEnd) : null;
        if (dataBuf != null && dataBuf.length() > 0) {
            String d = dataBuf.toString();
            dataBuf.setLength(0);
            dispatchSseFrameSlice(idStr, evStr, d, 0, d.length(), state, null);
        } else if (dataStart >= 0) {
            dispatchSseFrameSlice(idStr, evStr, raw, dataStart, dataEnd, state, null);
        }
    }

    private static String drainFrameData(String singleData, StringBuilder dataBuf) {
        if (dataBuf != null && dataBuf.length() > 0) {
            String out = dataBuf.toString();
            dataBuf.setLength(0);
            return out;
        }
        return singleData;
    }

    public static boolean applySseFrame(String idStr, String eventName, String jsonData, LcdState state) {
        return dispatchSseFrame(idStr, eventName, jsonData, state, null) == SSE_UPDATED;
    }

    static int dispatchSseFrame(
            String idStr, String eventName, String jsonData,
            LcdState state, LcdControlsSupport.ControlsEventData[] outCtrl) {
        if (jsonData == null || jsonData.isEmpty()) {
            applyIdIfPresent(idStr, state);
            return SSE_INVALID;
        }
        return dispatchSseFrameSlice(idStr, eventName, jsonData, 0, jsonData.length(), state, outCtrl);
    }

    private static void applyIdIfPresent(String idStr, LcdState state) {
        if (idStr != null && !idStr.isEmpty() && state != null) {
            long parsedId = JsonScan.parseLongTrimmed(idStr, Long.MIN_VALUE);
            if (parsedId != Long.MIN_VALUE) state.lastEventId = parsedId;
        }
    }

    private static int dispatchSseFrameSlice(
            String idStr, String eventName, String jsonData, int start, int end,
            LcdState state, LcdControlsSupport.ControlsEventData[] outCtrl) {
        applyIdIfPresent(idStr, state);
        if (jsonData == null || start >= end) return SSE_INVALID;
        try {
            JsonScan sc = new JsonScan(jsonData, start, end);
            sc.skipWs();
            if (sc.pos >= sc.len) return SSE_INVALID;
            int rootStart = sc.pos, dataPos = -1, inlineResult = -1;
            String type = eventName;
            boolean sawType = false;
            sc.openObj();
            while (sc.nextKey()) {
                if (sc.key("type")) {
                    sc.readScalarOrSkip();
                    if (sc.isStr()) { type = sc.str(eventName); sawType = true; }
                } else if (sc.key("data") && sc.peekType() == JsonScan.T_OBJ) {
                    dataPos = sc.pos;
                    if (sawType && inlineResult < 0) inlineResult = applyTypedObject(sc, type, state, outCtrl);
                    else sc.skipValue();
                } else {
                    sc.skipValue();
                }
            }
            sc.expectEof();
            if (state != null) state.linkState = LcdState.LINK_LIVE;
            if (inlineResult >= 0) return inlineResult;
            sc.pos = (dataPos >= 0) ? dataPos : rootStart;
            return applyTypedObject(sc, type, state, outCtrl);
        } catch (JsonScan.BadJson e) {
            return SSE_INVALID;
        }
    }

    private static int applyTypedObject(
            JsonScan sc, String type, LcdState s, LcdControlsSupport.ControlsEventData[] outCtrl) {
        if (type == null) { sc.skipValue(); return SSE_IGNORED; }
        if (outCtrl != null && "ControlsEvent".equals(type)) {
            outCtrl[0] = LcdControlsSupport.readControlsEventObj(sc);
            return SSE_CONTROLS;
        }
        if (s == null) { sc.skipValue(); return SSE_IGNORED; }
        switch (type) {
            case "Telemetry": applyTelemetryObj(sc, s); return SSE_UPDATED;
            case "Power": applyPowerObj(sc, s); return SSE_UPDATED;
            case "Clients": applyClientsObj(sc, s); return SSE_UPDATED;
            case "SmsReceived": applySmsReceivedObj(sc, s); return SSE_UPDATED;
            case "OtaState": applyOtaStateObj(sc, s); return SSE_UPDATED;
            case "LcdSettings": applyLcdSettingsObj(sc, s); return SSE_UPDATED;
            case "WanState": applyWanStateObj(sc, s); return SSE_UPDATED;
            default: sc.skipValue(); return SSE_IGNORED;
        }
    }

    static boolean tryApplyEndpoint(int ep, String json, LcdState s) {
        if (json == null || s == null) return false;
        try {
            JsonScan sc = new JsonScan(json);
            switch (ep) {
                case EP_STATUS: applyStatusObj(sc, s); break;
                case EP_WAN: applyWanObj(sc, s); break;
                case EP_HEALTH: applyHealthObj(sc, s); break;
                case EP_SOFTAP: applySoftApObj(sc, s); break;
                case EP_CHARGING: applyChargingObj(sc, s); break;
                case EP_THERMALS: applyThermalsObj(sc, s); break;
                case EP_THERMAL_GOV: applyThermalGovObj(sc, s); break;
                case EP_DOH: applyDohObj(sc, s); break;
                case EP_RF_DIAG: applyRfDiagObj(sc, s); break;
                case EP_AUTO_SIM: applyAutoSimObj(sc, s); break;
                case EP_TRAFFIC: applyTrafficObj(sc, s); break;
                case EP_CONTROLS: LcdControlsSupport.readControlsObj(sc, s); break;
                case EP_LCD: applyLcdSettingsObj(sc, s); break;
                case EP_TAILSCALE: applyTailscaleObj(sc, s); break;
                case EP_SIGNAL_FINDER: applySignalFinderObj(sc, s); break;
                case EP_RF_AUTO: applyRfAutoObj(sc, s); break;
                default: return false;
            }
            sc.expectEof();
            return true;
        } catch (JsonScan.BadJson e) {
            return false;
        }
    }

    public static void applyStatusJson(String json, LcdState s) { tryApplyEndpoint(EP_STATUS, json, s); }
    public static void applyHealthJson(String json, LcdState s) { tryApplyEndpoint(EP_HEALTH, json, s); }
    public static void applyChargingJson(String json, LcdState s) { tryApplyEndpoint(EP_CHARGING, json, s); }
    public static void applyThermalsJson(String json, LcdState s) { tryApplyEndpoint(EP_THERMALS, json, s); }
    public static void applyDohJson(String json, LcdState s) { tryApplyEndpoint(EP_DOH, json, s); }
    public static void applyThermalGovernorJson(String json, LcdState s) { tryApplyEndpoint(EP_THERMAL_GOV, json, s); }
    public static void applySoftApJson(String json, LcdState s) { tryApplyEndpoint(EP_SOFTAP, json, s); }
    public static void applyTailscaleJson(String json, LcdState s) { tryApplyEndpoint(EP_TAILSCALE, json, s); }
    public static void applyLcdSettingsJson(String json, LcdState s) { tryApplyEndpoint(EP_LCD, json, s); }
    public static void applyWanJson(String json, LcdState s) { tryApplyEndpoint(EP_WAN, json, s); }
    public static void applyAutoSimPolicyJson(String json, LcdState s) { tryApplyEndpoint(EP_AUTO_SIM, json, s); }
    public static void applyTrafficJson(String json, LcdState s) { tryApplyEndpoint(EP_TRAFFIC, json, s); }
    public static void applyRfDiagnosticsJson(String json, LcdState s) { tryApplyEndpoint(EP_RF_DIAG, json, s); }
    public static void applyRfAutoJson(String json, LcdState s) { tryApplyEndpoint(EP_RF_AUTO, json, s); }
    public static void applySignalFinderJson(String json, LcdState s) { tryApplyEndpoint(EP_SIGNAL_FINDER, json, s); }
    public static void applyControlsJson(String json, LcdState s) { tryApplyEndpoint(EP_CONTROLS, json, s); }
    public static LcdControlsSupport.ControlsEventData parseControlsEvent(String ev, String json) {
        return LcdControlsSupport.parseControlsEvent(ev, json);
    }

    private static void applyTelemetryObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            switch (sc.keyFirst()) {
                case 'd': if (sc.key("dl_mbps")) s.dlMbps = sc.d(s.dlMbps); break;
                case 'u': if (sc.key("ul_mbps")) s.ulMbps = sc.d(s.ulMbps); break;
                case 'r':
                    if (sc.key("rsrp")) s.rsrp = sc.d(s.rsrp);
                    else if (sc.key("rf_score") && sc.isNum()) s.rfScore = clampScore(sc.i(s.rfScore));
                    break;
                case 's':
                    if (sc.key("sinr")) s.sinr = sc.d(s.sinr);
                    else if (sc.key("signal_quality")) s.signalQuality = sc.str(s.signalQuality);
                    break;
                case 'c':
                    if (sc.key("ca_summary")) s.caSummary = sc.str(s.caSummary);
                    else if (sc.key("carrier_name")) s.carrierName = sc.str(s.carrierName);
                    else if (sc.key("ca_bandwidth_mhz") && sc.isNum()) s.caBandwidthMhz = sc.numDouble;
                    break;
                case 'p': if (sc.key("primary_band")) s.primaryBand = sc.str(s.primaryBand); break;
                case 'n':
                    if (sc.key("network_mode")) s.networkMode = sc.str(s.networkMode);
                    else if (sc.key("nr_rsrp") && sc.isNum()) s.nrRsrp = sc.numDouble;
                    break;
                case 'l': if (sc.key("lte_rsrp") && sc.isNum()) s.lteRsrp = sc.numDouble; break;
                default: break;
            }
        }
        if (s.signalFinder != null && s.signalFinder.active) s.signalFinder.recordSample(s.rsrp, s.sinr);
    }

    private static void applyPowerObj(JsonScan sc, LcdState s) {
        boolean sawSc = false, sawTopUp = false, topUpVal = s.topUpActive, hasGlobal = false;
        double seedElev = Double.NaN, seedHot = Double.NaN;
        sc.openObj();
        while (sc.nextKey()) {
            char kf = sc.keyFirst();
            if (kf == 't' && sc.key("thresholds") && sc.peekType() == JsonScan.T_OBJ) { hasGlobal |= readThresholdsObj(sc, s); continue; }
            if (kf == 't' && sc.key("thermals") && sc.peekType() == JsonScan.T_ARR) {
                double[] seed = readThermalZonesArr(sc, s);
                if (seed != null) { seedElev = seed[0]; seedHot = seed[1]; }
                continue;
            }
            sc.readScalarOrSkip();
            switch (kf) {
                case 'b': if (sc.key("battery_pct")) s.batteryPct = sc.i(s.batteryPct); break;
                case 'c':
                    if (sc.key("charging_state")) s.chargingState = sc.str(s.chargingState);
                    else if (sc.key("charging_watts")) s.chargingWatts = sc.d(s.chargingWatts);
                    break;
                case 'e': if (sc.key("enable_sc")) { sawSc = true; s.enableSc = sc.b(s.enableSc); } break;
                case 's': if (sc.key("sc_tuisoc")) s.scTuisoc = sc.i(s.scTuisoc); break;
                case 'r': if (sc.key("router_watts") && sc.isNum()) s.routerWatts = sc.numDouble; break;
                case 'd': if (sc.key("desk_preset") && !sc.isNull()) s.deskPreset = sc.enumVal(s.deskPreset, DESK_PRESET_ENUM); break;
                case 't':
                    if (sc.key("top_up_active") && sc.isBool()) { sawTopUp = true; topUpVal = sc.boolVal; }
                    else if (sc.key("top_up_remaining_s") && sc.isNum()) s.topUpRemainingS = Math.max(0L, sc.l(s.topUpRemainingS));
                    else if (sc.key("thermal_stage") && !sc.isNull()) s.thermalStage = sc.enumVal(s.thermalStage, THERMAL_STAGE_ENUM);
                    break;
                case 'u': if (sc.key("underpowered_hub") && sc.isBool()) s.underpoweredHub = sc.boolVal; break;
                case 'p':
                    if (sc.key("pd_ready") && sc.isBool()) s.pdReady = sc.boolVal;
                    else if (sc.key("power_profile") && !sc.isNull()) s.powerProfile = sc.enumVal(s.powerProfile, POWER_PROFILE_ENUM);
                    break;
                case 'h': if (sc.key("highest_temp_c")) s.highestTempC = sc.d(s.highestTempC); break;
                default: break;
            }
        }
        if (sawSc && s.enableSc) { s.topUpActive = false; s.topUpRemainingS = 0L; }
        if (sawTopUp) { s.topUpActive = topUpVal; if (!s.topUpActive) s.topUpRemainingS = 0L; }
        if (!hasGlobal && isValidThresholdPair(seedElev, seedHot)) { s.thermalElevatedC = seedElev; s.thermalHotC = seedHot; }
    }

    private static void applyClientsObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("total_count")) { sc.readScalarOrSkip(); s.clientsTotal = sc.i(s.clientsTotal); }
            else if (sc.key("wifi_count")) { sc.readScalarOrSkip(); s.wifiClients = sc.i(s.wifiClients); }
            else if (sc.key("usb_count")) { sc.readScalarOrSkip(); s.usbClients = sc.i(s.usbClients); }
            else sc.skipValue();
        }
    }

    private static void applySmsReceivedObj(JsonScan sc, LcdState s) {
        String otp = null, msgOtp = null, sender = "";
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("otp_code")) { sc.readScalarOrSkip(); otp = sc.str(null); }
            else if (sc.key("message") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) {
                    if (sc.key("otp_code")) msgOtp = sc.str(null);
                    else if (sc.key("address")) sender = sc.str("");
                }
            } else sc.skipValue();
        }
        if (otp == null || otp.isEmpty()) otp = msgOtp;
        if (otp != null && !otp.isEmpty() && s.otpOverlayEnabled && !s.lcdStealth) {
            s.otpCode = otp; s.otpSender = sender; s.otpRemainingS = KeyStateMachine.OTP_TIMEOUT_S; s.otpOverlayActive = true;
        }
    }

    private static void applyOtaStateObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("active_slot")) { sc.readScalarOrSkip(); s.activeSlot = sc.str(s.activeSlot); }
            else if (sc.key("trial_active")) { sc.readScalarOrSkip(); s.trialActive = sc.b(s.trialActive); }
            else if (sc.key("trial_seconds_remaining")) { sc.readScalarOrSkip(); s.trialSecondsRemaining = sc.l(s.trialSecondsRemaining); }
            else if (sc.key("trial_status")) { sc.readScalarOrSkip(); s.trialStatus = sc.str(s.trialStatus); }
            else if (sc.key("last_rollback_reason")) { sc.readScalarOrSkip(); s.lastRollbackReason = sc.str(s.lastRollbackReason); }
            else sc.skipValue();
        }
    }

    private static void applyLcdSettingsObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("otp_overlay_enabled")) s.otpOverlayEnabled = sc.b(s.otpOverlayEnabled);
            else if (sc.key("stealth")) s.lcdStealth = sc.b(s.lcdStealth);
            else if (sc.key("brightness")) s.brightness = sc.i(s.brightness);
            else if (sc.key("screen_timeout_s")) s.screenTimeoutS = sc.i(s.screenTimeoutS);
        }
        if (!s.otpOverlayEnabled || s.lcdStealth) { s.otpOverlayActive = false; s.otpRemainingS = 0; }
    }

    private static void applyWanStateObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("active_wan")) s.activeWan = sc.enumVal(s.activeWan, WAN_ENUM);
            else if (sc.key("failover_active")) s.wanFailoverActive = sc.b(s.wanFailoverActive);
            else if (sc.key("captive_state")) s.captivePortalActive = parseCaptiveVal(sc, s.captivePortalActive);
            else if (sc.key("ethernet_role")) s.ethernetRole = sc.str(s.ethernetRole);
            else if (sc.key("wifi_wan_ssid")) s.wifiWanSsid = sc.nullStr(s.wifiWanSsid);
            else if (sc.key("quiet_ap")) s.quietAp = sc.b(s.quietAp);
        }
    }

    private static void applyStatusObj(JsonScan sc, LcdState s) {
        String wanIp = null, tsIp = null, explicitUrl = null;
        boolean sawWg = false, wgVal = s.wireguardConnected;
        sc.openObj();
        while (sc.nextScalar()) {
            switch (sc.keyFirst()) {
                case 'v': if (sc.key("version")) s.version = sc.str(s.version); break;
                case 'a':
                    if (sc.key("active_slot")) s.activeSlot = sc.str(s.activeSlot);
                    else if (sc.key("active_wan")) s.activeWan = sc.enumVal(s.activeWan, WAN_ENUM);
                    else if (sc.key("active_vpn_count") && sc.isNum()) {
                        s.activeVpnCount = Math.max(0, sc.i(s.activeVpnCount));
                        s.wireguardConnected = s.activeVpnCount > 0;
                    } else if (sc.key("agent_port") && sc.isNum()) {
                        int p = sc.i(s.agentPort);
                        if (p >= 1 && p <= 65535) s.agentPort = p;
                    }
                    break;
                case 's':
                    if (sc.key("sim_slot")) s.simSlot = sc.i(s.simSlot);
                    else if (sc.key("sinr")) s.sinr = sc.d(s.sinr);
                    else if (sc.key("signal_quality")) s.signalQuality = sc.str(s.signalQuality);
                    else if (sc.key("sc_tuisoc")) s.scTuisoc = sc.i(s.scTuisoc);
                    break;
                case 'c':
                    if (sc.key("carrier_name")) s.carrierName = sc.str(s.carrierName);
                    else if (sc.key("ca_summary")) s.caSummary = sc.str(s.caSummary);
                    else if (sc.key("clients_count")) s.clientsTotal = sc.i(s.clientsTotal);
                    else if (sc.key("charging_state")) s.chargingState = sc.str(s.chargingState);
                    else if (sc.key("captive_portal_active")) s.captivePortalActive = sc.b(s.captivePortalActive);
                    else if (sc.key("ca_bandwidth_mhz") && sc.isNum()) s.caBandwidthMhz = sc.numDouble;
                    break;
                case 'n': if (sc.key("network_mode")) s.networkMode = sc.str(s.networkMode); break;
                case 'p':
                    if (sc.key("primary_band")) s.primaryBand = sc.str(s.primaryBand);
                    else if (sc.key("power_profile") && !sc.isNull()) s.powerProfile = sc.enumVal(s.powerProfile, POWER_PROFILE_ENUM);
                    break;
                case 'r':
                    if (sc.key("rsrp")) s.rsrp = sc.d(s.rsrp);
                    else if (sc.key("rf_score") && sc.isNum()) s.rfScore = clampScore(sc.i(s.rfScore));
                    else if (sc.key("rf_auto_state")) s.rfAutoState = sc.isNull() ? null : sc.enumVal(s.rfAutoState, RF_AUTO_ENUM);
                    else if (sc.key("router_watts") && sc.isNum()) s.routerWatts = sc.numDouble;
                    break;
                case 'd':
                    if (sc.key("dl_mbps")) s.dlMbps = sc.d(s.dlMbps);
                    else if (sc.key("doh_enabled")) s.dohEnabled = sc.b(s.dohEnabled);
                    break;
                case 'u':
                    if (sc.key("ul_mbps")) s.ulMbps = sc.d(s.ulMbps);
                    else if (sc.key("usb_ip")) s.usbIp = sc.str(s.usbIp);
                    else if (sc.key("uptime_s")) s.uptimeS = sc.l(s.uptimeS);
                    break;
                case 'l': if (sc.key("lan_ip")) s.lanIp = sc.str(s.lanIp); break;
                case 'w':
                    if (sc.key("wan_ip")) wanIp = sc.str(null);
                    else if (sc.key("wan_failover_active")) s.wanFailoverActive = sc.b(s.wanFailoverActive);
                    else if (sc.key("wifi_wan_ssid")) s.wifiWanSsid = sc.nullStr(s.wifiWanSsid);
                    else if (sc.key("wireguard_connected") && sc.isBool()) { sawWg = true; wgVal = sc.boolVal; }
                    else if (sc.key("web_console_url") && sc.isStr()) explicitUrl = sc.str(null);
                    break;
                case 't':
                    if (sc.key("tailscale_ip")) tsIp = sc.str(null);
                    else if (sc.key("tailscale_connected")) s.tailscaleConnected = sc.b(s.tailscaleConnected);
                    else if (sc.key("thermal_stage") && !sc.isNull()) s.thermalStage = sc.enumVal(s.thermalStage, THERMAL_STAGE_ENUM);
                    break;
                case 'b': if (sc.key("battery_pct")) s.batteryPct = sc.i(s.batteryPct); break;
                case 'e':
                    if (sc.key("enable_sc")) s.enableSc = sc.b(s.enableSc);
                    else if (sc.key("ethernet_role")) s.ethernetRole = sc.str(s.ethernetRole);
                    else if (sc.key("endc_deactivated") && sc.isBool()) s.endcDeactivated = sc.boolVal;
                    break;
                default: break;
            }
        }
        s.wanIp = wanIp; s.tailscaleIp = tsIp;
        if (sawWg) s.wireguardConnected = wgVal;
        String derived = (explicitUrl != null && !explicitUrl.trim().isEmpty())
                ? explicitUrl.trim() : LcdState.formatWebConsoleUrl(s.lanIp, s.agentPort);
        s.webConsoleUrl = derived.isEmpty() ? null : derived;
        s.linkState = LcdState.LINK_LIVE;
    }

    private static void applyHealthObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("uptime_s")) s.uptimeS = sc.l(s.uptimeS);
            else if (sc.key("active_slot")) s.activeSlot = sc.str(s.activeSlot);
            else if (sc.key("version")) s.version = sc.str(s.version);
            else if (sc.key("trial_active")) s.trialActive = sc.b(s.trialActive);
            else if (sc.key("trial_seconds_remaining")) s.trialSecondsRemaining = sc.l(s.trialSecondsRemaining);
            else if (sc.key("last_panic_summary")) s.lastPanicSummary = sc.str(s.lastPanicSummary);
            else if (sc.key("last_rollback_reason")) s.lastRollbackReason = sc.str(s.lastRollbackReason);
            else if (sc.key("status") && sc.valEquals("restarting")) s.linkState = LcdState.LINK_RESTARTING;
        }
    }

    private static void applyChargingObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("enable_sc")) s.enableSc = sc.b(s.enableSc);
            else if (sc.key("sc_tuisoc")) s.scTuisoc = sc.i(s.scTuisoc);
            else if (sc.key("battery_pct")) s.batteryPct = sc.i(s.batteryPct);
            else if (sc.key("charging_state")) s.chargingState = sc.str(s.chargingState);
            else if (sc.key("charging_watts")) s.chargingWatts = sc.d(s.chargingWatts);
            else if (sc.key("desk_preset") && !sc.isNull()) s.deskPreset = sc.enumVal(s.deskPreset, DESK_PRESET_ENUM);
            else if (sc.key("top_up_active") && sc.isBool()) { s.topUpActive = sc.boolVal; if (!s.topUpActive) s.topUpRemainingS = 0L; }
            else if (sc.key("top_up_remaining_s") && sc.isNum()) s.topUpRemainingS = Math.max(0L, sc.l(s.topUpRemainingS));
            else if (sc.key("router_watts") && sc.isNum()) s.routerWatts = sc.numDouble;
            else if (sc.key("underpowered_hub") && sc.isBool()) s.underpoweredHub = sc.boolVal;
            else if (sc.key("pd_ready") && sc.isBool()) s.pdReady = sc.boolVal;
        }
    }

    private static void applyThermalsObj(JsonScan sc, LcdState s) {
        boolean hasGlobal = false;
        double seedElev = Double.NaN, seedHot = Double.NaN;
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("thresholds") && sc.peekType() == JsonScan.T_OBJ) hasGlobal |= readThresholdsObj(sc, s);
            else if (sc.key("zones") && sc.peekType() == JsonScan.T_ARR) {
                double[] seed = readThermalZonesArr(sc, s);
                if (seed != null) { seedElev = seed[0]; seedHot = seed[1]; }
            } else {
                sc.readScalarOrSkip();
                if (sc.key("highest_temp_c") && sc.isNum()) s.highestTempC = sc.numDouble;
            }
        }
        if (!hasGlobal && isValidThresholdPair(seedElev, seedHot)) { s.thermalElevatedC = seedElev; s.thermalHotC = seedHot; }
    }

    private static void applyDohObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("enabled") && sc.isBool()) s.dohEnabled = sc.boolVal;
            else if (sc.key("listen_addr") && sc.isStr()) {
                int port = parseListenPort(sc.str(null));
                if (port > 0) s.dohPort = port;
            }
        }
    }

    private static void applyThermalGovObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("configured_profile") && sc.isStr()) {
                String cfg = sc.enumVal(s.configuredPowerProfile, POWER_PROFILE_ENUM);
                if (cfg != null) s.configuredPowerProfile = cfg;
            } else if (sc.key("effective_profile") && sc.isStr()) s.powerProfile = sc.enumVal(s.powerProfile, POWER_PROFILE_ENUM);
            else if (sc.key("stage") && sc.isStr()) s.thermalStage = sc.enumVal(s.thermalStage, THERMAL_STAGE_ENUM);
            else if (sc.key("nr_scg_shed") && sc.isBool()) s.nrScgShed = sc.boolVal;
            else if (sc.key("charging_paused") && sc.isBool()) s.chargingPaused = sc.boolVal;
        }
    }

    private static void applySoftApObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("ssid")) s.wifiSsid = sc.str(s.wifiSsid);
            else if (sc.key("passphrase")) s.wifiPassphrase = sc.str(s.wifiPassphrase);
            else if (sc.key("passphrase_masked")) s.wifiPassphraseMasked = sc.str(s.wifiPassphraseMasked);
            else if (sc.key("band")) s.wifiBand = sc.str(s.wifiBand);
            else if (sc.key("channel")) s.wifiChannel = sc.i(s.wifiChannel);
            else if (sc.key("hidden")) s.wifiHidden = sc.b(s.wifiHidden);
        }
    }

    private static void applyTailscaleObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("running")) s.tailscaleConnected = sc.b(s.tailscaleConnected);
            else if (sc.key("tailnet_ip")) s.tailscaleIp = sc.str(s.tailscaleIp);
            else if (sc.key("exit_node_enabled")) s.exitNodeEnabled = sc.b(s.exitNodeEnabled);
        }
    }

    private static void applyWanObj(JsonScan sc, LcdState s) {
        int sourcesPos = -1;
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("wifi") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) if (sc.key("connected_ssid")) s.wifiWanSsid = sc.nullStr(s.wifiWanSsid);
            } else if (sc.key("ethernet") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) {
                    if (sc.key("role")) s.ethernetRole = sc.str(s.ethernetRole);
                    else if (sc.key("quiet_ap")) s.quietAp = sc.b(s.quietAp);
                }
            } else if (sc.key("captive_portal") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) if (sc.key("state")) s.captivePortalActive = parseCaptiveVal(sc, s.captivePortalActive);
            } else if (sc.key("sources") && sc.peekType() == JsonScan.T_OBJ) {
                sourcesPos = sc.pos; sc.skipValue();
            } else {
                sc.readScalarOrSkip();
                if (sc.key("active_wan")) s.activeWan = sc.enumVal(s.activeWan, WAN_ENUM);
                else if (sc.key("failover_active")) s.wanFailoverActive = sc.b(s.wanFailoverActive);
            }
        }
        int endPos = sc.pos;
        if (sourcesPos >= 0) {
            if ("none".equals(s.activeWan)) {
                s.wanRollingRttMs = -1; s.wanProbeRttMs = -1; s.wanProbeLossPct = -1.0; s.wanQualityDegraded = false;
            } else {
                sc.pos = sourcesPos;
                sc.openObj();
                while (sc.nextKey()) {
                    if (sc.key(s.activeWan) && sc.peekType() == JsonScan.T_OBJ) {
                        s.wanRollingRttMs = -1; s.wanProbeRttMs = -1; s.wanProbeLossPct = -1.0; s.wanQualityDegraded = false;
                        sc.openObj();
                        while (sc.nextScalar()) {
                            if (sc.key("rolling_rtt_ms") && sc.isNum()) s.wanRollingRttMs = Math.max(0, sc.i(-1));
                            else if (sc.key("probe_rtt_ms") && sc.isNum()) s.wanProbeRttMs = Math.max(0, sc.i(-1));
                            else if (sc.key("probe_loss_pct") && sc.isNum()) s.wanProbeLossPct = Math.max(0.0, sc.numDouble);
                            else if (sc.key("quality_degraded") && sc.isBool()) s.wanQualityDegraded = sc.boolVal;
                        }
                    } else sc.skipValue();
                }
            }
        }
        sc.pos = endPos;
    }

    private static void applyAutoSimObj(JsonScan sc, LcdState s) {
        int rootStart = sc.pos, cfgPos = -1, stPos = -1;
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("config") && sc.peekType() == JsonScan.T_OBJ) { cfgPos = sc.pos; sc.skipValue(); }
            else if (sc.key("status") && sc.peekType() == JsonScan.T_OBJ) { stPos = sc.pos; sc.skipValue(); }
            else sc.skipValue();
        }
        int endPos = sc.pos;
        sc.pos = (cfgPos >= 0) ? cfgPos : rootStart;
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("enabled") && sc.isBool()) s.autoSimEnabled = sc.boolVal;
            else if (sc.key("max_switches_per_hour") && sc.isNum()) s.autoSimMaxSwitches1h = Math.max(1, sc.i(s.autoSimMaxSwitches1h));
        }
        sc.pos = (stPos >= 0) ? stPos : rootStart;
        boolean sawSwLast = false;
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("active_slot") && sc.isNum()) s.autoSimActiveSlot = sc.i(s.autoSimActiveSlot);
            else if (sc.key("switches_last_hour") && sc.isNum()) { sawSwLast = true; s.autoSimSwitches1h = Math.max(0, sc.i(s.autoSimSwitches1h)); }
            else if (sc.key("switches_1h") && sc.isNum() && !sawSwLast) s.autoSimSwitches1h = Math.max(0, sc.i(s.autoSimSwitches1h));
            else if (sc.key("last_switch_reason")) s.autoSimLastSwitchReason = sc.nullStr(s.autoSimLastSwitchReason);
            else if (sc.key("paused_by_esim_lock") && sc.isBool()) s.autoSimPausedByEsimLock = sc.boolVal;
            else if (sc.key("dwell_remaining_s") && sc.isNum()) s.autoSimDwellRemainingS = Math.max(0L, sc.l(s.autoSimDwellRemainingS));
        }
        sc.pos = endPos;
    }

    private static void applyTrafficObj(JsonScan sc, LcdState s) {
        int rootStart = sc.pos, qPos = -1;
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("cellular_quota") && sc.peekType() == JsonScan.T_OBJ) { qPos = sc.pos; sc.skipValue(); }
            else sc.skipValue();
        }
        int endPos = sc.pos;
        sc.pos = (qPos >= 0) ? qPos : rootStart;
        boolean mUsed = false, mLim = false, dUsed = false, dLim = false;
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("monthly_used_mb") && sc.isNum()) { mUsed = true; s.monthlyUsedMb = Math.max(0.0, sc.numDouble); }
            else if (sc.key("monthly_used_bytes") && sc.isNum() && !mUsed) s.monthlyUsedMb = Math.max(0.0, sc.numDouble / 1048576.0);
            else if (sc.key("monthly_limit_mb") && (sc.isNum() || sc.isNull())) { mLim = true; s.monthlyLimitMb = sc.isNull() ? 0.0 : Math.max(0.0, sc.numDouble); }
            else if (sc.key("monthly_limit_bytes") && !mLim && (sc.isNum() || sc.isNull())) s.monthlyLimitMb = sc.isNull() ? 0.0 : Math.max(0.0, sc.numDouble / 1048576.0);
            else if (sc.key("daily_used_mb") && sc.isNum()) { dUsed = true; s.dailyUsedMb = Math.max(0.0, sc.numDouble); }
            else if (sc.key("daily_used_bytes") && sc.isNum() && !dUsed) s.dailyUsedMb = Math.max(0.0, sc.numDouble / 1048576.0);
            else if (sc.key("daily_limit_mb") && (sc.isNum() || sc.isNull())) { dLim = true; s.dailyLimitMb = sc.isNull() ? 0.0 : Math.max(0.0, sc.numDouble); }
            else if (sc.key("daily_limit_bytes") && !dLim && (sc.isNum() || sc.isNull())) s.dailyLimitMb = sc.isNull() ? 0.0 : Math.max(0.0, sc.numDouble / 1048576.0);
            else if (sc.key("cap_enforced_active") && sc.isBool()) s.capEnforcedActive = sc.boolVal;
        }
        sc.pos = endPos;
    }

    private static void applyRfDiagObj(JsonScan sc, LcdState s) {
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("lte_anchor") && sc.peekType() == JsonScan.T_OBJ) s.lteRsrp = readNestedRsrp(sc, s.lteRsrp);
            else if (sc.key("nr_leg") && sc.peekType() == JsonScan.T_OBJ) s.nrRsrp = readNestedRsrp(sc, s.nrRsrp);
            else if (sc.key("thermal_throttle") && sc.peekType() == JsonScan.T_OBJ) {
                boolean active = false;
                sc.openObj();
                while (sc.nextScalar()) {
                    if ((sc.key("tx_backoff_lte_db") || sc.key("tx_backoff_nr_db")
                            || sc.key("cooler_level_lte") || sc.key("cooler_level_nr")) && sc.i(0) > 0) active = true;
                    else if ((sc.key("ca_throttled") || sc.key("scg_off") || sc.key("pa_throttled")) && sc.b(false)) active = true;
                }
                s.thermalThrottleActive = active;
            } else {
                sc.readScalarOrSkip();
                if (sc.key("network_mode") && sc.isStr() && sc.valEnd > sc.valStart) s.networkMode = sc.str(s.networkMode);
                else if (sc.key("primary_band") && sc.isStr() && sc.valEnd > sc.valStart) s.primaryBand = sc.str(s.primaryBand);
                else if (sc.key("ca_summary") && sc.isStr() && sc.valEnd > sc.valStart) s.caSummary = sc.str(s.caSummary);
                else if (sc.key("serving_pci")) s.servingPci = sc.isNull() ? -1 : sc.i(s.servingPci);
                else if (sc.key("serving_arfcn")) s.servingArfcn = sc.isNull() ? -1 : sc.i(s.servingArfcn);
                else if (sc.key("ca_bandwidth_mhz") && sc.isNum()) s.caBandwidthMhz = sc.numDouble;
                else if (sc.key("endc_deactivated") && sc.isBool()) s.endcDeactivated = sc.boolVal;
                else if (sc.key("rf_score") && sc.isNum()) s.rfScore = clampScore(sc.i(s.rfScore));
            }
        }
    }

    private static double readNestedRsrp(JsonScan sc, double cur) {
        double out = cur;
        sc.openObj();
        while (sc.nextScalar()) if (sc.key("rsrp") && sc.isNum()) out = sc.numDouble;
        return out;
    }

    private static void applyRfAutoObj(JsonScan sc, LcdState s) {
        boolean sawStatus = false, cfgDisabled = false;
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("status") && sc.peekType() == JsonScan.T_OBJ) {
                sawStatus = true;
                sc.openObj();
                while (sc.nextScalar()) {
                    if (sc.key("state")) s.rfAutoState = sc.isNull() ? null : sc.enumVal(s.rfAutoState, RF_AUTO_ENUM);
                    else if (sc.key("active_preset")) s.rfAutoPreset = sc.nullStr(s.rfAutoPreset);
                }
            } else if (sc.key("config") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) if (sc.key("enabled") && !sc.b(true)) cfgDisabled = true;
            } else sc.skipValue();
        }
        if (!sawStatus && cfgDisabled) s.rfAutoState = "disabled";
    }

    private static void applySignalFinderObj(JsonScan sc, LcdState s) {
        if (s.signalFinder == null) { sc.skipValue(); return; }
        boolean active = s.signalFinder.active;
        int expiresS = s.signalFinder.remainingS, cadenceHz = s.signalFinder.cadenceHz;
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("active")) active = sc.b(active);
            else if (sc.key("expires_s")) expiresS = sc.i(expiresS);
            else if (sc.key("cadence_hz")) cadenceHz = sc.i(cadenceHz);
        }
        s.signalFinder.syncFromServerResponse(active, expiresS, cadenceHz);
    }

    private static boolean readThresholdsObj(JsonScan sc, LcdState s) {
        double elev = Double.NaN, hot = Double.NaN;
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("elevated_c") && sc.isNum()) elev = sc.numDouble;
            else if (sc.key("hot_c") && sc.isNum()) hot = sc.numDouble;
        }
        if (isValidThresholdPair(elev, hot)) { s.thermalElevatedC = elev; s.thermalHotC = hot; return true; }
        return false;
    }

    private static double[] readThermalZonesArr(JsonScan sc, LcdState s) {
        List<LcdState.ThermalEntry> list = s.thermals;
        int writeIdx = 0;
        double seedElev = Double.NaN, seedHot = Double.NaN;
        boolean seeded = false;
        sc.openArr();
        while (sc.nextElem()) {
            if (sc.peekType() != JsonScan.T_OBJ) { sc.skipValue(); continue; }
            LcdState.ThermalEntry prev = writeIdx < list.size() ? list.get(writeIdx) : null;
            String key = "", label = "", sev = "normal";
            double tempC = 0.0, elev = Double.NaN, hot = Double.NaN;
            sc.openObj();
            while (sc.nextScalar()) {
                switch (sc.keyFirst()) {
                    case 'k': if (sc.key("key")) key = sc.str(prev != null ? prev.key : ""); break;
                    case 'l': if (sc.key("label")) label = sc.str(prev != null ? prev.label : ""); break;
                    case 't': if (sc.key("temp_c")) tempC = sc.d(0.0); break;
                    case 's': if (sc.key("severity")) sev = sc.str(prev != null ? prev.severity : "normal"); break;
                    case 'e': if (sc.key("elevated_c") && sc.isNum()) elev = sc.numDouble; break;
                    case 'h': if (sc.key("hot_c") && sc.isNum()) hot = sc.numDouble; break;
                    default: break;
                }
            }
            if (!seeded && isValidThresholdPair(elev, hot)) { seedElev = elev; seedHot = hot; seeded = true; }
            LcdState.ThermalEntry entry = (prev != null && prev.key.equals(key) && prev.label.equals(label)
                    && prev.severity.equals(sev) && Double.compare(prev.tempC, tempC) == 0
                    && Double.compare(prev.elevatedC, elev) == 0 && Double.compare(prev.hotC, hot) == 0)
                    ? prev : new LcdState.ThermalEntry(key, label, tempC, sev, elev, hot);
            if (writeIdx < list.size()) list.set(writeIdx, entry);
            else list.add(entry);
            writeIdx++;
        }
        while (list.size() > writeIdx) list.remove(list.size() - 1);
        return seeded ? new double[]{seedElev, seedHot} : null;
    }

    private static boolean isValidThresholdPair(double e, double h) { return Double.isFinite(e) && Double.isFinite(h) && e > 0.0 && h > e; }

    private static boolean parseCaptiveVal(JsonScan sc, boolean fb) {
        String norm = sc.enumVal(null, "detected", "assist_active", "clear");
        if ("detected".equals(norm) || "assist_active".equals(norm)) return true;
        return "clear".equals(norm) ? false : fb;
    }

    static int parseListenPort(String listenAddr) {
        if (listenAddr == null) return 0;
        String s = listenAddr.trim();
        int colon = s.lastIndexOf(':');
        if (colon < 0 || colon + 1 >= s.length()) return 0;
        long p = JsonScan.parseLongTrimmed(s.substring(colon + 1), 0L);
        return (p >= 1 && p <= 65535) ? (int) p : 0;
    }

    static int clampScore(int score) { return Math.max(0, Math.min(100, score)); }

    static JSONObject parseObject(String json) {
        if (json == null || json.trim().isEmpty()) return null;
        try { return new JSONObject(json); } catch (JSONException e) { return null; }
    }

    static String str(JSONObject obj, String key, String fb) { Object v = obj != null ? obj.opt(key) : null; return (v instanceof String) ? (String) v : fb; }
    static boolean boolVal(JSONObject obj, String key, boolean fb) { Object v = obj != null ? obj.opt(key) : null; return (v instanceof Boolean) ? (Boolean) v : fb; }
    static int intVal(JSONObject obj, String key, int fb) { Object v = obj != null ? obj.opt(key) : null; return (v instanceof Number) ? ((Number) v).intValue() : fb; }
}
