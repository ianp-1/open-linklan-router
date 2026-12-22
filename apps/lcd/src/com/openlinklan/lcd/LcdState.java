package com.openlinklan.lcd;

import java.util.ArrayList;
import java.util.List;

/**
 * Pure-Java state snapshot for the 240x320 LCD deck, OTP overlay, and offline fail-safe screen.
 */
public final class LcdState implements Cloneable {
    public static final String DEFAULT_AGENT_HOST = "127.0.0.1";
    public static final int DEFAULT_AGENT_PORT = 9090;
    public static final double DEFAULT_THERMAL_ELEVATED_C = 65.0;
    public static final double DEFAULT_THERMAL_HOT_C = 80.0;
    public static final int PAGE_COUNT = 5;
    public static final int PAGE_SIGNAL = 0;
    public static final int PAGE_WIFI = 1;
    public static final int PAGE_POWER = 2;
    public static final int PAGE_NETWORK = 3;
    public static final int PAGE_SYSTEM = 4;
    public static final long FREE_RAM_REFRESH_INTERVAL_MS = 1000L;
    public static final long POWER_PAGE_REFRESH_INTERVAL_MS = 4000L;
    public static final long TIER3_PAGE_REFRESH_INTERVAL_MS = 5000L;
    public static final long SIGNAL_TIER3_REFRESH_INTERVAL_MS = 15000L;
    public static final long SIGNAL_FINDER_DIAG_INTERVAL_MS = 4000L;
    public static final int SIGNAL_FINDER_DURATION_S = SignalFinderState.DEFAULT_DURATION_S;
    public static final int WIFI_MODE_JOIN_QR = 0;
    public static final int WIFI_MODE_WEB_QR = 1;
    public static final int WIFI_MODE_PSK_REVEAL = 2;

    public static final int OPS_MODEM_RESET = 0;
    public static final int OPS_REBOOT = 1;
    public static final int OPS_NEXT_PAGE = 2;
    public static final int OPS_COUNT = 3;
    public static final int OPS_CLEAR_RF = 3;
    public static final int OPS_SWITCH_SIM = 4;
    public static final int[] TWO_BUTTON_OPS = {OPS_MODEM_RESET, OPS_CLEAR_RF, OPS_SWITCH_SIM, OPS_REBOOT};

    public static final int ARMED_NONE = 0;
    public static final int ARMED_MODEM_RESET = 1;
    public static final int ARMED_REBOOT = 2;

    public static final int LINK_LIVE = 0;
    public static final int LINK_STALE = 1;
    public static final int LINK_RESTARTING = 2;
    public static final int LINK_OFFLINE = 3;

    public static final class ThermalEntry {
        public final String key;
        public final String label;
        public final double tempC;
        public final String severity;
        public final double elevatedC;
        public final double hotC;

        public ThermalEntry(String key, String label, double tempC, String severity) {
            this(key, label, tempC, severity, Double.NaN, Double.NaN);
        }

        public ThermalEntry(String key, String label, double tempC, String severity, double elevatedC, double hotC) {
            this.key = key;
            this.label = label;
            this.tempC = tempC;
            this.severity = severity;
            this.elevatedC = elevatedC;
            this.hotC = hotC;
        }

        public double resolveElevatedC(double fallbackElevatedC) {
            return (Double.isFinite(elevatedC) && elevatedC > 0.0) ? elevatedC : fallbackElevatedC;
        }

        public double resolveHotC(double fallbackHotC, double resolvedElevatedC) {
            if (Double.isFinite(hotC) && hotC > resolvedElevatedC) return hotC;
            return Math.max(fallbackHotC, resolvedElevatedC + 1.0);
        }
    }

    public int pageIndex = 0;
    public int wifiQrMode = WIFI_MODE_JOIN_QR;
    public int pskRevealRemainingS = 0;
    public int page5Cursor = OPS_MODEM_RESET;

    public boolean holdActive = false;
    public float holdProgress = 0.0f;
    public int armedAction = ARMED_NONE;
    public int armedCountdownS = 0;
    public String actionFeedback = "";

    public int linkState = LINK_OFFLINE;
    public long lastEventId = 0;

    public String carrierName = "No Service";
    public String networkMode = "--";
    public String caSummary = "--";
    public String primaryBand = "--";
    public String signalQuality = "fair";
    public double rsrp = -110.0;
    public double sinr = 0.0;
    public double dlMbps = 0.0;
    public double ulMbps = 0.0;
    public int simSlot = 0;

    public int rfScore = -1;
    public double caBandwidthMhz = -1.0;
    public String rfAutoState = null;
    public String rfAutoPreset = null;
    public boolean endcDeactivated = false;
    public boolean thermalThrottleActive = false;
    public double lteRsrp = Double.NaN;
    public double nrRsrp = Double.NaN;
    public int servingPci = -1;
    public int servingArfcn = -1;
    public SignalFinderState signalFinder = new SignalFinderState();

    public String wifiSsid = "";
    public String wifiPassphrase = "";
    public String wifiPassphraseMasked = "********";
    public String wifiBand = "";
    public int wifiChannel = 0;
    public boolean wifiHidden = false;
    public int agentPort = DEFAULT_AGENT_PORT;
    public String apiEndpoint = DEFAULT_AGENT_HOST + ":" + DEFAULT_AGENT_PORT;
    public int apiPort = DEFAULT_AGENT_PORT;
    public String webConsoleUrl = null;

    public int batteryPct = 0;
    public String chargingState = "Discharging";
    public double chargingWatts = 0.0;
    public double routerWatts = Double.NaN;
    public boolean enableSc = false;
    public int scTuisoc = 80;
    public String deskPreset = null;
    public boolean topUpActive = false;
    public long topUpRemainingS = 0L;
    public boolean underpoweredHub = false;
    public boolean pdReady = false;
    public String powerProfile = "auto";
    public String configuredPowerProfile = null;
    public String thermalStage = "normal";
    public boolean nrScgShed = false;
    public boolean chargingPaused = false;
    public double highestTempC = 0.0;
    public double thermalElevatedC = DEFAULT_THERMAL_ELEVATED_C;
    public double thermalHotC = DEFAULT_THERMAL_HOT_C;
    public List<ThermalEntry> thermals = new ArrayList<>();

    public String activeWan = "cellular";
    public boolean wanFailoverActive = false;
    public boolean captivePortalActive = false;
    public String ethernetRole = "wan";
    public String wifiWanSsid = null;
    public boolean quietAp = false;
    public int wanRollingRttMs = -1;
    public int wanProbeRttMs = -1;
    public double wanProbeLossPct = -1.0;
    public boolean wanQualityDegraded = false;

    public int clientsTotal = 0;
    public int wifiClients = 0;
    public int usbClients = 0;
    public String lanIp = "";
    public String usbIp = "";
    public String wanIp = null;
    public boolean tailscaleConnected = false;
    public String tailscaleIp = null;
    public boolean exitNodeEnabled = false;
    public boolean dohEnabled = false;
    public int dohPort = 0;
    public int activeVpnCount = 0;
    public boolean wireguardConnected = false;

    public boolean autoSimEnabled = false;
    public int autoSimActiveSlot = -1;
    public int autoSimSwitches1h = 0;
    public int autoSimMaxSwitches1h = 2;
    public String autoSimLastSwitchReason = null;
    public boolean autoSimPausedByEsimLock = false;
    public long autoSimDwellRemainingS = 0L;

    public double monthlyUsedMb = 0.0;
    public double monthlyLimitMb = 0.0;
    public double dailyUsedMb = 0.0;
    public double dailyLimitMb = 0.0;
    public boolean capEnforcedActive = false;

    public String activeSlot = "";
    public String version = "";
    public boolean trialActive = false;
    public long trialSecondsRemaining = 0;
    public String trialStatus = "idle";
    public long uptimeS = 0;
    public long freeRamMb = 0;
    public boolean lcdStealth = false;
    public int brightness = 102;
    public int screenTimeoutS = 60;

    public boolean otpOverlayEnabled = true;
    public boolean otpOverlayActive = false;
    public String otpCode = "";
    public String otpSender = "";
    public int otpRemainingS = 0;

    public String controlsPreset = "stock";
    public boolean controlsTwoButton = false;
    public int controlsDoubleTapMs = 320;
    public boolean controlsGrabActive = false;
    public boolean stockDoubleTapBack = false;

    public String lastRollbackReason = null;
    public String lastPanicSummary = null;

    public String getWebConsoleUrl() {
        if (webConsoleUrl != null && !webConsoleUrl.trim().isEmpty()) return webConsoleUrl.trim();
        return formatWebConsoleUrl(lanIp, agentPort);
    }

    public static String formatWebConsoleUrl(String lanIp, int port) {
        if (lanIp == null) return "";
        String host = lanIp.trim();
        if (host.isEmpty()) return "";
        int safePort = (port >= 1 && port <= 65535) ? port : DEFAULT_AGENT_PORT;
        return "http://" + host + ":" + safePort;
    }

    public int getApiPort() {
        return (apiPort >= 1 && apiPort <= 65535) ? apiPort : DEFAULT_AGENT_PORT;
    }

    public String getApiEndpoint() {
        if (apiEndpoint != null && !apiEndpoint.trim().isEmpty()) return apiEndpoint.trim();
        return DEFAULT_AGENT_HOST + ":" + getApiPort();
    }

    public double getThermalElevatedC() {
        return (Double.isFinite(thermalElevatedC) && thermalElevatedC > 0.0)
                ? thermalElevatedC : DEFAULT_THERMAL_ELEVATED_C;
    }

    public double getThermalHotC() {
        double elev = getThermalElevatedC();
        if (Double.isFinite(thermalHotC) && thermalHotC > elev) return thermalHotC;
        return Math.max(DEFAULT_THERMAL_HOT_C, elev + 1.0);
    }

    public static double thermalBarScaleC(double hotC) {
        double safeHot = (Double.isFinite(hotC) && hotC > 1.0) ? hotC : DEFAULT_THERMAL_HOT_C;
        return Math.max(safeHot + 10.0, safeHot * 1.125);
    }

    public int page5OpsCount() { return controlsTwoButton ? TWO_BUTTON_OPS.length : OPS_COUNT; }

    public int page5OpAt(int cursor) {
        if (controlsTwoButton) {
            return (cursor >= 0 && cursor < TWO_BUTTON_OPS.length) ? TWO_BUTTON_OPS[cursor] : OPS_MODEM_RESET;
        }
        return cursor;
    }

    public boolean isRfThrottled() { return thermalThrottleActive || endcDeactivated; }
    public boolean hasRouterWatts() { return Double.isFinite(routerWatts) && routerWatts >= 0.0; }
    public double getDisplayPowerWatts() { return hasRouterWatts() ? routerWatts : chargingWatts; }

    public String getEffectiveDeskPreset() {
        if (!enableSc) return "off";
        if (scTuisoc == 50) return "desk_50";
        if (scTuisoc == 60) return "desk_60";
        if (scTuisoc == 80) return "daily_80";
        return "custom";
    }

    public String getDisplayPowerProfile() {
        if (configuredPowerProfile != null && !configuredPowerProfile.isEmpty()) return configuredPowerProfile;
        return (powerProfile != null && !powerProfile.isEmpty()) ? powerProfile : "auto";
    }

    public boolean isThermalThrottled() { return thermalStage != null && !"normal".equalsIgnoreCase(thermalStage); }
    public int getDisplayWanRttMs() { return wanRollingRttMs >= 0 ? wanRollingRttMs : wanProbeRttMs; }

    public boolean hasCellularQuotaLimit() {
        return (Double.isFinite(monthlyLimitMb) && monthlyLimitMb > 0.0)
                || (Double.isFinite(dailyLimitMb) && dailyLimitMb > 0.0);
    }

    public boolean isDailyQuotaPrimary() {
        boolean hasDaily = Double.isFinite(dailyLimitMb) && dailyLimitMb > 0.0;
        boolean hasMonthly = Double.isFinite(monthlyLimitMb) && monthlyLimitMb > 0.0;
        if (!hasDaily) return false;
        if (!hasMonthly) return true;
        return (Math.max(0.0, dailyUsedMb) / dailyLimitMb) > (Math.max(0.0, monthlyUsedMb) / monthlyLimitMb);
    }

    public double getQuotaUsageRatio() {
        if (!hasCellularQuotaLimit()) return -1.0;
        double best = 0.0;
        if (Double.isFinite(monthlyLimitMb) && monthlyLimitMb > 0.0) {
            best = Math.max(best, Math.max(0.0, monthlyUsedMb) / monthlyLimitMb);
        }
        if (Double.isFinite(dailyLimitMb) && dailyLimitMb > 0.0) {
            best = Math.max(best, Math.max(0.0, dailyUsedMb) / dailyLimitMb);
        }
        return best;
    }

    private static boolean isRefreshDue(long nowMs, long lastRefreshMs, boolean hasRefreshed, long intervalMs) {
        return !hasRefreshed || nowMs - lastRefreshMs >= intervalMs;
    }

    public static boolean shouldRefreshFreeRam(int pageIndex, long nowMs, long lastRefreshMs, boolean hasRefreshed) {
        return pageIndex == PAGE_SYSTEM && isRefreshDue(nowMs, lastRefreshMs, hasRefreshed, FREE_RAM_REFRESH_INTERVAL_MS);
    }

    public static boolean shouldRefreshPowerPage(int pageIndex, long nowMs, long lastRefreshMs, boolean hasRefreshed) {
        return pageIndex == PAGE_POWER && isRefreshDue(nowMs, lastRefreshMs, hasRefreshed, POWER_PAGE_REFRESH_INTERVAL_MS);
    }

    public static boolean shouldRefreshTier3View(int pageIndex, long nowMs, long lastRefreshMs, boolean hasRefreshed) {
        long interval = (pageIndex == PAGE_NETWORK)
                ? TIER3_PAGE_REFRESH_INTERVAL_MS
                : (pageIndex == PAGE_SIGNAL ? SIGNAL_TIER3_REFRESH_INTERVAL_MS : -1L);
        return interval > 0L && isRefreshDue(nowMs, lastRefreshMs, hasRefreshed, interval);
    }

    public static boolean shouldRefreshSignalFinderDiag(boolean active, long nowMs, long lastRefreshMs, boolean hasRefreshed) {
        return active && isRefreshDue(nowMs, lastRefreshMs, hasRefreshed, SIGNAL_FINDER_DIAG_INTERVAL_MS);
    }

    public LcdState copy() {
        try {
            LcdState c = (LcdState) super.clone();
            c.thermals = this.thermals.isEmpty() ? new ArrayList<>(0) : new ArrayList<>(this.thermals);
            c.signalFinder = this.signalFinder != null ? this.signalFinder.copy() : new SignalFinderState();
            return c;
        } catch (CloneNotSupportedException e) {
            throw new AssertionError(e);
        }
    }

    /** Zero-allocation copy into a caller-owned snapshot (used by LcdView.onDraw). */
    void copyInto(LcdState c) {
        List<ThermalEntry> dstThermals = c.thermals;
        SignalFinderState dstSf = c.signalFinder;
        c.pageIndex = pageIndex; c.wifiQrMode = wifiQrMode; c.pskRevealRemainingS = pskRevealRemainingS;
        c.page5Cursor = page5Cursor; c.holdActive = holdActive; c.holdProgress = holdProgress;
        c.armedAction = armedAction; c.armedCountdownS = armedCountdownS; c.actionFeedback = actionFeedback;
        c.linkState = linkState; c.lastEventId = lastEventId; c.carrierName = carrierName;
        c.networkMode = networkMode; c.caSummary = caSummary; c.primaryBand = primaryBand;
        c.signalQuality = signalQuality; c.rsrp = rsrp; c.sinr = sinr; c.dlMbps = dlMbps;
        c.ulMbps = ulMbps; c.simSlot = simSlot; c.rfScore = rfScore; c.caBandwidthMhz = caBandwidthMhz;
        c.rfAutoState = rfAutoState; c.rfAutoPreset = rfAutoPreset; c.endcDeactivated = endcDeactivated;
        c.thermalThrottleActive = thermalThrottleActive; c.lteRsrp = lteRsrp; c.nrRsrp = nrRsrp;
        c.servingPci = servingPci; c.servingArfcn = servingArfcn; c.wifiSsid = wifiSsid;
        c.wifiPassphrase = wifiPassphrase; c.wifiPassphraseMasked = wifiPassphraseMasked;
        c.wifiBand = wifiBand; c.wifiChannel = wifiChannel; c.wifiHidden = wifiHidden;
        c.agentPort = agentPort; c.apiEndpoint = apiEndpoint; c.apiPort = apiPort;
        c.webConsoleUrl = webConsoleUrl; c.batteryPct = batteryPct; c.chargingState = chargingState;
        c.chargingWatts = chargingWatts; c.routerWatts = routerWatts; c.enableSc = enableSc;
        c.scTuisoc = scTuisoc; c.deskPreset = deskPreset; c.topUpActive = topUpActive;
        c.topUpRemainingS = topUpRemainingS; c.underpoweredHub = underpoweredHub; c.pdReady = pdReady;
        c.powerProfile = powerProfile; c.configuredPowerProfile = configuredPowerProfile;
        c.thermalStage = thermalStage; c.nrScgShed = nrScgShed; c.chargingPaused = chargingPaused;
        c.highestTempC = highestTempC; c.thermalElevatedC = thermalElevatedC; c.thermalHotC = thermalHotC;
        c.activeWan = activeWan; c.wanFailoverActive = wanFailoverActive; c.captivePortalActive = captivePortalActive;
        c.ethernetRole = ethernetRole; c.wifiWanSsid = wifiWanSsid; c.quietAp = quietAp;
        c.wanRollingRttMs = wanRollingRttMs; c.wanProbeRttMs = wanProbeRttMs;
        c.wanProbeLossPct = wanProbeLossPct; c.wanQualityDegraded = wanQualityDegraded;
        c.clientsTotal = clientsTotal; c.wifiClients = wifiClients; c.usbClients = usbClients;
        c.lanIp = lanIp; c.usbIp = usbIp; c.wanIp = wanIp; c.tailscaleConnected = tailscaleConnected;
        c.tailscaleIp = tailscaleIp; c.exitNodeEnabled = exitNodeEnabled; c.dohEnabled = dohEnabled;
        c.dohPort = dohPort; c.activeVpnCount = activeVpnCount; c.wireguardConnected = wireguardConnected;
        c.autoSimEnabled = autoSimEnabled; c.autoSimActiveSlot = autoSimActiveSlot;
        c.autoSimSwitches1h = autoSimSwitches1h; c.autoSimMaxSwitches1h = autoSimMaxSwitches1h;
        c.autoSimLastSwitchReason = autoSimLastSwitchReason; c.autoSimPausedByEsimLock = autoSimPausedByEsimLock;
        c.autoSimDwellRemainingS = autoSimDwellRemainingS; c.monthlyUsedMb = monthlyUsedMb;
        c.monthlyLimitMb = monthlyLimitMb; c.dailyUsedMb = dailyUsedMb; c.dailyLimitMb = dailyLimitMb;
        c.capEnforcedActive = capEnforcedActive; c.activeSlot = activeSlot; c.version = version;
        c.trialActive = trialActive; c.trialSecondsRemaining = trialSecondsRemaining; c.trialStatus = trialStatus;
        c.uptimeS = uptimeS; c.freeRamMb = freeRamMb; c.lcdStealth = lcdStealth;
        c.brightness = brightness; c.screenTimeoutS = screenTimeoutS; c.otpOverlayEnabled = otpOverlayEnabled;
        c.otpOverlayActive = otpOverlayActive; c.otpCode = otpCode; c.otpSender = otpSender;
        c.otpRemainingS = otpRemainingS; c.controlsPreset = controlsPreset;
        c.controlsTwoButton = controlsTwoButton; c.controlsDoubleTapMs = controlsDoubleTapMs;
        c.controlsGrabActive = controlsGrabActive; c.stockDoubleTapBack = stockDoubleTapBack;
        c.lastRollbackReason = lastRollbackReason; c.lastPanicSummary = lastPanicSummary;
        dstThermals.clear(); dstThermals.addAll(this.thermals);
        if (this.signalFinder != null) this.signalFinder.copyInto(dstSf);
    }
}
