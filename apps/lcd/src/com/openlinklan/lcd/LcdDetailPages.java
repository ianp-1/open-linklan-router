package com.openlinklan.lcd;

import java.util.List;
import java.util.Locale;

/**
 * Renders Pages 3 (Power & Thermals), 4 (Network & Mesh), and 5 (System & Quick Ops).
 */
final class LcdDetailPages {
    private LcdDetailPages() {}

    static void drawPagePower(PixelSurface g, LcdState s) {
        LcdRenderer.drawCard(g, 8, 34, 224, 98);
        g.drawText("POWER", 16, 51, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);

        String chgLabel = compactChargingLabel(s);
        boolean chgPaused = s.chargingPaused && !"Discharging".equalsIgnoreCase(s.chargingState);
        boolean chgGood = !chgPaused && ("Capped".equalsIgnoreCase(s.chargingState) || "Full".equalsIgnoreCase(s.chargingState));
        boolean chgActive = !chgPaused && "Charging".equalsIgnoreCase(s.chargingState);
        int chgCol = chgGood ? LcdRenderer.EMERALD : (chgActive ? LcdRenderer.COBALT_TEXT : LcdRenderer.AMBER);
        int chgBg = chgGood ? LcdRenderer.EMERALD_BG : (chgActive ? LcdRenderer.COBALT_BG : LcdRenderer.AMBER_BG);
        int badgeX = LcdRenderer.drawRightPill(g, 224, 39, 48, 14, chgLabel, chgBg, chgCol);

        if (s.underpoweredHub) {
            LcdRenderer.drawRightPill(g, badgeX - 4, 39, 52, 12, "LOW HUB", LcdRenderer.AMBER, LcdRenderer.BLACK);
        } else if (s.pdReady) {
            LcdRenderer.drawRightPill(g, badgeX - 4, 39, 26, 12, "PD", LcdRenderer.COBALT_BG, LcdRenderer.COBALT_TEXT);
        }

        int pct = Math.max(0, Math.min(100, s.batteryPct));
        g.drawText(pct + "%", 16, 83, 28, LcdRenderer.INK, true, true, PixelSurface.ALIGN_LEFT);

        g.drawText(LcdRenderer.fmt1(s.getDisplayPowerWatts(), false) + " W", 224, 74, 16,
                s.underpoweredHub ? LcdRenderer.AMBER : LcdRenderer.INK, true, true, PixelSurface.ALIGN_RIGHT);
        boolean showChargeSub = s.hasRouterWatts() && "Charging".equalsIgnoreCase(s.chargingState) && s.chargingWatts > 0.05;
        String wattsSub = showChargeSub ? ("CHG +" + LcdRenderer.fmt1(s.chargingWatts, false) + " W")
                : (s.hasRouterWatts() ? "ROUTER DRAW" : "BATTERY W");
        g.drawText(wattsSub, 224, 86, 9,
                showChargeSub ? LcdRenderer.EMERALD : (s.hasRouterWatts() ? LcdRenderer.SKY : LcdRenderer.MUTED),
                true, false, PixelSurface.ALIGN_RIGHT);

        int barCol = pct <= 15 ? LcdRenderer.CRIMSON
                : (s.topUpActive ? LcdRenderer.AMBER : (s.enableSc || chgGood ? LcdRenderer.EMERALD : LcdRenderer.COBALT));
        LcdRenderer.drawBar(g, 16, 93, 208, 5, 2, Math.max(4, Math.round(208.0f * pct / 100.0f)), barCol);
        if (s.enableSc && !s.topUpActive && s.scTuisoc > 0 && s.scTuisoc < 100) {
            g.fillRect(16 + Math.round(208.0f * s.scTuisoc / 100.0f) - 1, 91, 2, 9, LcdRenderer.INK);
        }

        String preset = s.getEffectiveDeskPreset();
        String careLabel = deskCarePillLabel(s, preset);
        int careBg = s.topUpActive ? LcdRenderer.AMBER_BG : (s.enableSc ? LcdRenderer.EMERALD_BG : LcdRenderer.SURFACE_ALT);
        int careFg = s.topUpActive ? LcdRenderer.AMBER : (s.enableSc ? LcdRenderer.EMERALD : LcdRenderer.MUTED);
        int careW = Math.max(58, g.measureText(careLabel, 9, true, false) + 14);
        LcdRenderer.drawPill(g, 16, 106, careW, 18, careLabel, careBg, careFg);

        String careNote;
        int noteCol = LcdRenderer.MUTED;
        if (s.underpoweredHub) { careNote = "UNDERPOWERED"; noteCol = LcdRenderer.AMBER; }
        else if (s.topUpActive && s.topUpRemainingS > 0L) { careNote = formatDurationShort(s.topUpRemainingS) + " LEFT"; noteCol = LcdRenderer.AMBER; }
        else if (s.topUpActive) { careNote = "UNTIL 100%"; noteCol = LcdRenderer.AMBER; }
        else if (s.chargingPaused) { careNote = "CHG PAUSED"; noteCol = LcdRenderer.AMBER; }
        else if ("desk_50".equals(preset) || "desk_60".equals(preset)) { careNote = "DESK CARE"; noteCol = LcdRenderer.EMERALD; }
        else if (s.enableSc) careNote = "SMART CAP ON";
        else careNote = "NO CHARGE CAP";
        g.drawText(careNote, 224, 118, 9, noteCol, true, false, PixelSurface.ALIGN_RIGHT);

        LcdRenderer.drawCard(g, 8, 138, 224, 158);
        String prof = s.getDisplayPowerProfile();
        String profCode = powerProfileCode(prof);
        int profBg = powerProfileBg(prof);
        int profFg = powerProfileColor(prof);
        int profW = Math.max(32, g.measureText(profCode, 9, true, false) + 12);

        if (s.isThermalThrottled()) {
            LcdRenderer.drawPill(g, 16, 143, profW, 16, profCode, profBg, profFg);
            String stageLabel = thermalStageBadgeLabel(s.thermalStage);
            boolean critical = "stage3".equalsIgnoreCase(s.thermalStage);
            int stageW = Math.max(66, g.measureText(stageLabel, 9, true, false) + 12);
            LcdRenderer.drawPill(g, 16 + profW + 4, 143, stageW, 16, stageLabel,
                    critical ? LcdRenderer.CRIMSON : LcdRenderer.AMBER,
                    critical ? LcdRenderer.WHITE : LcdRenderer.BLACK);
        } else {
            g.drawText("THERMALS", 16, 155, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
            LcdRenderer.drawPill(g, 16 + g.measureText("THERMALS", 10, true, false) + 6, 143, profW, 16, profCode, profBg, profFg);
        }
        double stateElevatedC = s.getThermalElevatedC();
        double stateHotC = s.getThermalHotC();
        g.drawText("PEAK " + LcdRenderer.fmt1(s.highestTempC, false) + "\u00B0C", 224, 155, 10,
                thermalColor(s.highestTempC, stateElevatedC, stateHotC), true, true, PixelSurface.ALIGN_RIGHT);
        g.drawLine(16, 164, 224, 164, 1, LcdRenderer.BORDER);

        List<LcdState.ThermalEntry> list = s.thermals;
        int n = list.size();
        if (n == 0) {
            g.drawText("Waiting for thermal telemetry...", 120, 228, 11, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_CENTER);
            return;
        }
        // Zero-alloc stable top-3 selection (matches TimSort descending tempC order).
        LcdState.ThermalEntry t0 = null, t1 = null, t2 = null;
        for (int i = 0; i < n; i++) {
            LcdState.ThermalEntry cur = list.get(i);
            if (t0 == null || cur.tempC > t0.tempC) { t2 = t1; t1 = t0; t0 = cur; }
            else if (t1 == null || cur.tempC > t1.tempC) { t2 = t1; t1 = cur; }
            else if (t2 == null || cur.tempC > t2.tempC) { t2 = cur; }
        }
        drawThermalRow(g, t0, 0, stateElevatedC, stateHotC);
        if (t1 != null) drawThermalRow(g, t1, 1, stateElevatedC, stateHotC);
        if (t2 != null) drawThermalRow(g, t2, 2, stateElevatedC, stateHotC);
    }

    private static void drawThermalRow(PixelSurface g, LcdState.ThermalEntry t, int i, double stateElevC, double stateHotC) {
        int ry = 170 + i * 41;
        if (i > 0) g.drawLine(16, ry - 4, 224, ry - 4, 1, LcdRenderer.BORDER);
        double elevC = t.resolveElevatedC(stateElevC);
        double hotC = t.resolveHotC(stateHotC, elevC);
        double scaleC = LcdState.thermalBarScaleC(hotC);
        int col = thermalColor(t.tempC, elevC, hotC);
        g.drawText(LcdRenderer.truncateToWidth(g, t.label, 11, true, false, 142),
                16, ry + 13, 11, LcdRenderer.INK, true, false, PixelSurface.ALIGN_LEFT);
        g.drawText(LcdRenderer.fmt1(t.tempC, false) + "\u00B0C", 224, ry + 13, 12, col, true, true, PixelSurface.ALIGN_RIGHT);
        float frac = (float) Math.max(0.05, Math.min(1.0, t.tempC / scaleC));
        LcdRenderer.drawBar(g, 16, ry + 21, 208, 6, 3, Math.max(6, Math.round(208 * frac)), col);
        g.fillRect(16 + Math.min(207, Math.max(0, Math.round((float) (208.0 * elevC / scaleC)))), ry + 20, 1, 8, 0xFFB45309);
        g.fillRect(16 + Math.min(207, Math.max(0, Math.round((float) (208.0 * hotC / scaleC)))), ry + 20, 1, 8, 0xFFC81E1E);
    }

    private static String compactChargingLabel(LcdState s) {
        if (s.chargingPaused && !"Discharging".equalsIgnoreCase(s.chargingState)) return "PAUSED";
        if (s.chargingState == null || s.chargingState.isEmpty()) return "UNKNOWN";
        if ("Discharging".equalsIgnoreCase(s.chargingState)) return "DISCHG";
        return s.chargingState.toUpperCase(Locale.US);
    }

    private static String deskCarePillLabel(LcdState s, String preset) {
        if (s.topUpActive) return "TOP-UP 100%";
        if ("desk_50".equals(preset)) return "DESK 50%";
        if ("desk_60".equals(preset)) return "DESK 60%";
        if ("daily_80".equals(preset)) return "CAP 80%";
        if ("custom".equals(preset)) return "CAP " + s.scTuisoc + "%";
        return "CAP OFF";
    }

    static String powerProfileCode(String p) {
        if ("performance".equalsIgnoreCase(p)) return "PERF";
        if ("balanced".equalsIgnoreCase(p)) return "BAL";
        if ("eco".equalsIgnoreCase(p)) return "ECO";
        return "AUTO";
    }

    private static int powerProfileColor(String p) {
        if ("performance".equalsIgnoreCase(p)) return LcdRenderer.VIOLET;
        if ("balanced".equalsIgnoreCase(p)) return LcdRenderer.EMERALD;
        if ("eco".equalsIgnoreCase(p)) return LcdRenderer.SKY;
        return LcdRenderer.COBALT_TEXT;
    }

    private static int powerProfileBg(String p) {
        if ("performance".equalsIgnoreCase(p)) return LcdRenderer.VIOLET_BG;
        if ("balanced".equalsIgnoreCase(p)) return LcdRenderer.EMERALD_BG;
        if ("eco".equalsIgnoreCase(p)) return 0xFF122C38;
        return LcdRenderer.COBALT_BG;
    }

    static String thermalStageBadgeLabel(String stage) {
        if ("stage3".equalsIgnoreCase(stage)) return "THROTTLE S3";
        if ("stage2".equalsIgnoreCase(stage)) return "THROTTLE S2";
        if ("stage1".equalsIgnoreCase(stage)) return "THROTTLE S1";
        return "NORMAL";
    }

    private static String formatDurationShort(long secs) {
        if (secs < 60L) return secs + "s";
        long mins = (secs + 59L) / 60L;
        if (mins < 60L) return mins + "m";
        long hrs = secs / 3600L;
        long remMins = (secs % 3600L) / 60L;
        return remMins > 0L ? (hrs + "h " + remMins + "m") : (hrs + "h");
    }

    static void drawPageNetwork(PixelSurface g, LcdState s) {
        LcdRenderer.drawCard(g, 8, 34, 224, 116);
        g.drawText("INTERFACES", 16, 51, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
        int badgeX = 224;
        if (s.wanQualityDegraded) {
            badgeX = LcdRenderer.drawRightPill(g, badgeX, 39, 54, 12, "DEGRADED", LcdRenderer.AMBER, LcdRenderer.BLACK) - 4;
        }
        int rttMs = s.getDisplayWanRttMs();
        if (rttMs >= 0) {
            boolean bad = s.wanQualityDegraded || rttMs >= 280;
            int rttCol = bad ? LcdRenderer.CRIMSON : (rttMs >= 120 ? LcdRenderer.AMBER : LcdRenderer.EMERALD);
            int rttBg = bad ? LcdRenderer.CRIMSON_BG : (rttMs >= 120 ? LcdRenderer.AMBER_BG : LcdRenderer.EMERALD_BG);
            LcdRenderer.drawRightPill(g, badgeX, 39, 36, 12, rttMs + "ms", rttBg, rttCol);
        }
        g.drawLine(16, 59, 224, 59, 1, LcdRenderer.BORDER);
        String lanLabel = s.quietAp ? "LAN (Quiet)" : ("lan_tether".equalsIgnoreCase(s.ethernetRole) ? "LAN (ap0+eth0)" : "LAN (ap0)");
        String lanVal = s.quietAp ? "AP Off" : ((s.lanIp != null && !s.lanIp.trim().isEmpty()) ? s.lanIp : "--");
        LcdRenderer.drawKvRow(g, 16, 76, lanLabel, lanVal, s.quietAp ? LcdRenderer.AMBER : LcdRenderer.INK);
        LcdRenderer.drawKvRow(g, 16, 97, "USB (rndis0)", (s.usbIp != null && !s.usbIp.trim().isEmpty()) ? s.usbIp : "--", LcdRenderer.INK);

        String wanVal;
        int wanCol = wanOpsColor(s);
        if ("none".equalsIgnoreCase(s.activeWan)) wanVal = "No Uplink";
        else if (s.captivePortalActive) wanVal = "Captive Portal";
        else if ("wifi".equalsIgnoreCase(s.activeWan)) wanVal = (s.wifiWanSsid != null && !s.wifiWanSsid.isEmpty()) ? s.wifiWanSsid : "Wi-Fi Up";
        else if ("ethernet".equalsIgnoreCase(s.activeWan)) wanVal = "Ethernet Up";
        else wanVal = (s.wanIp != null && !s.wanIp.isEmpty()) ? s.wanIp : "Cellular Up";
        LcdRenderer.drawKvRow(g, 16, 118, "WAN (" + LcdRenderer.compactWanTag(s.activeWan, s.networkMode) + ")", wanVal, wanCol);
        LcdRenderer.drawKvRow(g, 16, 139, "CLIENTS", s.clientsTotal + " (" + s.wifiClients + "W / " + s.usbClients + "U)", LcdRenderer.INK);

        LcdRenderer.drawCard(g, 8, 158, 224, 138);
        g.drawText("MESH & VPN", 16, 175, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
        LcdRenderer.drawRightPill(g, 224, 163, 68, 14,
                s.tailscaleConnected ? "TS RUNNING" : "TS STOPPED",
                s.tailscaleConnected ? LcdRenderer.EMERALD_BG : LcdRenderer.SURFACE_ALT,
                s.tailscaleConnected ? LcdRenderer.EMERALD : LcdRenderer.MUTED);
        g.drawLine(16, 183, 224, 183, 1, LcdRenderer.BORDER);

        LcdRenderer.drawKvRow(g, 16, 204, "TAILNET IP",
                (s.tailscaleIp != null && !s.tailscaleIp.isEmpty()) ? s.tailscaleIp : "--",
                s.tailscaleConnected ? LcdRenderer.EMERALD : LcdRenderer.MUTED);
        LcdRenderer.drawKvRow(g, 16, 230, "VPN", vpnSummary(s),
                (s.tailscaleConnected || s.wireguardConnected) ? LcdRenderer.EMERALD : LcdRenderer.MUTED);
        LcdRenderer.drawKvRow(g, 16, 256, s.dohPort > 0 ? ("DoH (:" + s.dohPort + ")") : "DoH",
                s.dohEnabled ? "Active" : "Disabled", s.dohEnabled ? LcdRenderer.COBALT_TEXT : LcdRenderer.MUTED);
        LcdRenderer.drawKvRow(g, 16, 282, "OTP OVERLAY", s.otpOverlayEnabled ? "Enabled" : "Suppressed",
                s.otpOverlayEnabled ? LcdRenderer.INK : LcdRenderer.MUTED);
    }

    static void drawPageSystem(PixelSurface g, LcdState s) {
        LcdRenderer.drawCard(g, 8, 34, 224, 92);
        g.drawText("SYSTEM & OTA", 16, 51, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
        String slotVal = (s.activeSlot != null && !s.activeSlot.trim().isEmpty()) ? s.activeSlot.trim().toUpperCase(Locale.US) : "--";
        LcdRenderer.drawRightPill(g, 224, 39, 52, 14, "SLOT " + slotVal, LcdRenderer.COBALT_BG, LcdRenderer.COBALT_TEXT);
        g.drawLine(16, 59, 224, 59, 1, LcdRenderer.BORDER);

        String verStr = (s.version != null && !s.version.trim().isEmpty()) ? ("v" + s.version.trim()) : "--";
        String otaText = s.trialActive
                ? (verStr + " (TRIAL " + s.trialSecondsRemaining + "s)")
                : (verStr + " (" + s.trialStatus.toUpperCase(Locale.US) + ")");
        LcdRenderer.drawKvRow(g, 16, 76, "FIRMWARE", otaText, s.trialActive ? LcdRenderer.AMBER : LcdRenderer.EMERALD);
        LcdRenderer.drawKvRow(g, 16, 96, "UPTIME", formatDuration(s.uptimeS), LcdRenderer.INK);
        LcdRenderer.drawKvRow(g, 16, 116, "FREE RAM", s.freeRamMb > 0 ? s.freeRamMb + " MB" : "--", LcdRenderer.INK);

        if (s.armedAction != LcdState.ARMED_NONE) {
            g.fillRoundRect(8, 134, 224, 160, 8, LcdRenderer.CRIMSON_BG);
            g.strokeRect(8, 134, 224, 160, 2, LcdRenderer.CRIMSON);
            String opName = s.armedAction == LcdState.ARMED_MODEM_RESET ? "MODEM RESET" : "DEVICE REBOOT";
            g.drawText("CONFIRM " + opName, 120, 168, 13, LcdRenderer.CRIMSON, true, false, PixelSurface.ALIGN_CENTER);
            g.drawText(Math.max(1, s.armedCountdownS) + "s", 120, 222, 36, LcdRenderer.INK, true, true, PixelSurface.ALIGN_CENTER);
            g.drawText(s.controlsTwoButton ? "PRESS UP/DN TO ABORT" : "PRESS VOL+/VOL- TO ABORT",
                    120, 266, 10, LcdRenderer.AMBER, true, false, PixelSurface.ALIGN_CENTER);
            return;
        }
        LcdControlsSupport.drawPageSystemOps(g, s, s.controlsTwoButton);
    }

    static String vpnSummary(LcdState s) {
        if (s.tailscaleConnected && s.wireguardConnected) return "TS + WG";
        if (s.wireguardConnected) return "WireGuard Up";
        if (s.tailscaleConnected) return s.exitNodeEnabled ? "Tailscale (Exit)" : "Tailscale Up";
        return "Direct";
    }

    private static int wanOpsColor(LcdState s) {
        if ("none".equalsIgnoreCase(s.activeWan)) return LcdRenderer.CRIMSON;
        if (s.wanQualityDegraded || s.captivePortalActive || s.wanFailoverActive) return LcdRenderer.AMBER;
        if ("wifi".equalsIgnoreCase(s.activeWan)) return LcdRenderer.COBALT_TEXT;
        if ("ethernet".equalsIgnoreCase(s.activeWan)) return LcdRenderer.SKY;
        return LcdRenderer.EMERALD;
    }

    private static int thermalColor(double tempC, double elevatedC, double hotC) {
        return tempC >= hotC ? LcdRenderer.CRIMSON : (tempC >= elevatedC ? LcdRenderer.AMBER : LcdRenderer.EMERALD);
    }

    private static String formatDuration(long secs) {
        if (secs < 60) return secs + "s";
        long mins = secs / 60;
        if (mins < 60) return mins + "m " + (secs % 60) + "s";
        return (mins / 60) + "h " + (mins % 60) + "m";
    }
}
