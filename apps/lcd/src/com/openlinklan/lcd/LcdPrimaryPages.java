package com.openlinklan.lcd;

import java.util.Locale;

/**
 * Renders Page 1 (Signal Home), Page 2 (Wi-Fi/Web QR & PSK Reveal),
 * the 15s SMS OTP modal overlay, and the Offline / OTA Restarting fail-safe screen.
 */
final class LcdPrimaryPages {
    private static final int[] SPECTRUM_COLS = {0xFFDC2626, 0xFFD97706, 0xFF16A34A, 0xFF4ADE80};

    private LcdPrimaryPages() {}

    static void drawPageSignal(PixelSurface g, LcdState s) {
        boolean showQuota = s.hasCellularQuotaLimit();
        int card1Y = showQuota ? 33 : 34;
        LcdRenderer.drawCard(g, 8, card1Y, 224, showQuota ? 47 : 50);

        boolean live = s.linkState == LcdState.LINK_LIVE;
        int liveX = LcdRenderer.drawRightPill(g, 224, card1Y + (showQuota ? 5 : 6), 44, 16,
                live ? "LIVE" : "STALE",
                live ? LcdRenderer.EMERALD_BG : LcdRenderer.AMBER_BG,
                live ? LcdRenderer.EMERALD : LcdRenderer.AMBER);

        g.drawText(LcdRenderer.truncateToWidth(g, s.carrierName, 14, true, false, Math.max(40, liveX - 22)),
                16, card1Y + (showQuota ? 18 : 20), 14, LcdRenderer.INK, true, false, PixelSurface.ALIGN_LEFT);

        int badgesLeftX = drawWanBadges(g, 224, card1Y + (showQuota ? 27 : 28), s);
        g.drawText(LcdRenderer.truncateToWidth(g, homeWanSubtitle(s), 10, false, false, Math.max(24, badgesLeftX - 22)),
                16, card1Y + (showQuota ? 38 : 39), 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);

        int rateY = showQuota ? 85 : 91;
        int rateH = showQuota ? 61 : 70;
        int arrowY = rateY + (showQuota ? 8 : 10);
        int lblY = rateY + (showQuota ? 15 : 17);
        int numY = rateY + (showQuota ? 38 : 43);
        int unitY = rateY + (showQuota ? 49 : 56);
        int barY = rateY + (showQuota ? 54 : 61);
        int bigSize = showQuota ? 20 : 22;

        drawRateCard(g, 8, rateY, rateH, arrowY, lblY, numY, unitY, barY, bigSize, "DOWNLINK", s.dlMbps, LcdRenderer.SKY, true);
        drawRateCard(g, 123, rateY, rateH, arrowY, lblY, numY, unitY, barY, bigSize, "UPLINK", s.ulMbps, LcdRenderer.VIOLET, false);

        int rfY = showQuota ? 151 : 168;
        LcdRenderer.drawCard(g, 8, rfY, 224, showQuota ? 92 : 96);
        int badgeRightX = LcdRenderer.drawRightPill(g, 224, rfY + 5, 44, 12,
                qualityLabel(s.signalQuality), qualityBg(s.signalQuality), qualityColor(s.signalQuality));

        boolean throttled = s.isRfThrottled();
        boolean showAuto = LcdRenderer.isAutoRfBadgeVisible(s.rfAutoState);
        if (throttled) {
            badgeRightX = LcdRenderer.drawRightPill(g, badgeRightX - 4, rfY + 5, 52, 10, "THROTTLE",
                    LcdRenderer.AMBER, LcdRenderer.BLACK);
        }
        if (showAuto) {
            badgeRightX = LcdRenderer.drawRightPill(g, badgeRightX - 4, rfY + 5, 36, 10, "AUTO",
                    LcdRenderer.rfAutoBadgeBg(s.rfAutoState), LcdRenderer.rfAutoBadgeColor(s.rfAutoState));
        }
        int maxRfTitleW = Math.max(20, badgeRightX - 20);
        if (s.rfScore >= 0) {
            g.drawText(LcdRenderer.truncateToWidth(g, "RF " + s.rfScore, 10, true, true, maxRfTitleW),
                    16, rfY + 17, 10, LcdRenderer.scoreColor(s.rfScore), true, true, PixelSurface.ALIGN_LEFT);
        } else {
            g.drawText(LcdRenderer.truncateToWidth(g, (throttled && showAuto) ? "RF" : "RF SIGNAL", 10, true, false, maxRfTitleW),
                    16, rfY + 17, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
        }

        drawSpectrumGauge(g, 16, rfY + (showQuota ? 28 : 29), 208, s.rsrp);

        int row1Y = rfY + (showQuota ? 61 : 63);
        int row2Y = rfY + (showQuota ? 81 : 83);
        g.drawLine(16, rfY + (showQuota ? 44 : 45), 224, rfY + (showQuota ? 44 : 45), 1, LcdRenderer.BORDER);
        g.drawText("RSRP", 16, row1Y, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
        g.drawText(LcdRenderer.fmt1(s.rsrp, false) + " dBm", 48, row1Y, 11, LcdRenderer.INK, true, true, PixelSurface.ALIGN_LEFT);
        g.drawText("BAND", 148, row1Y, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
        g.drawText(LcdRenderer.truncate(s.primaryBand, 6), 224, row1Y, 11, LcdRenderer.COBALT_TEXT, true, true, PixelSurface.ALIGN_RIGHT);

        g.drawText("SINR", 16, row2Y, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
        g.drawText(LcdRenderer.fmt1(s.sinr, true) + " dB", 48, row2Y, 11, LcdRenderer.INK, true, true, PixelSurface.ALIGN_LEFT);
        if (s.caBandwidthMhz > 0.0) {
            g.drawText("CA", 148, row2Y, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
            g.drawText(LcdRenderer.formatBandwidthMhz(s.caBandwidthMhz), 224, row2Y, 11, LcdRenderer.SKY, true, true, PixelSurface.ALIGN_RIGHT);
        } else {
            g.drawText("MODE", 148, row2Y, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
            g.drawText(LcdRenderer.compactRat(s.networkMode), 224, row2Y, 11, LcdRenderer.INK, true, true, PixelSurface.ALIGN_RIGHT);
        }

        if (showQuota) drawQuotaStrip(g, 8, 248, 224, 22, s);

        int pillY = showQuota ? 275 : 272;
        int pillH = showQuota ? 22 : 24;
        boolean vpnUp = s.tailscaleConnected || s.wireguardConnected;
        String vpnLabel = (s.wireguardConnected && !s.tailscaleConnected) ? "WG: ON" : (s.tailscaleConnected ? "TS: ON" : "TS: OFF");
        LcdRenderer.drawPill(g, 8, pillY, 70, pillH, vpnLabel,
                vpnUp ? LcdRenderer.EMERALD_BG : LcdRenderer.SURFACE_ALT, vpnUp ? LcdRenderer.EMERALD : LcdRenderer.MUTED);
        LcdRenderer.drawPill(g, 85, pillY, 70, pillH, s.dohEnabled ? "DoH: ON" : "DoH: OFF",
                s.dohEnabled ? LcdRenderer.COBALT_BG : LcdRenderer.SURFACE_ALT,
                s.dohEnabled ? LcdRenderer.COBALT_TEXT : LcdRenderer.MUTED);
        String capLabel = s.topUpActive ? "TOP-UP" : (s.enableSc ? (s.scTuisoc + "% CAP") : "CAP: OFF");
        int capBg = s.topUpActive ? LcdRenderer.AMBER_BG : (s.enableSc ? LcdRenderer.EMERALD_BG : LcdRenderer.SURFACE_ALT);
        int capFg = s.topUpActive ? LcdRenderer.AMBER : (s.enableSc ? LcdRenderer.EMERALD : LcdRenderer.MUTED);
        LcdRenderer.drawPill(g, 162, pillY, 70, pillH, capLabel, capBg, capFg);
    }

    private static void drawRateCard(
            PixelSurface g, int x, int y, int h, int arrowY, int lblY, int numY, int unitY, int barY,
            int bigSize, String label, double mbps, int col, boolean down) {
        LcdRenderer.drawCard(g, x, y, 109, h);
        int ax = x + 8;
        g.drawLine(ax + 3, arrowY, ax + 3, arrowY + 7, 1, col);
        int tipY = down ? arrowY + 7 : arrowY;
        int wingY = down ? arrowY + 4 : arrowY + 3;
        g.drawLine(ax, wingY, ax + 3, tipY, 1, col);
        g.drawLine(ax + 6, wingY, ax + 3, tipY, 1, col);
        g.drawText(label, x + 18, lblY, 10, col, true, false, PixelSurface.ALIGN_LEFT);
        g.drawText(LcdRenderer.fmt1(mbps, false), x + 8, numY, mbps >= 1000.0 ? 18 : bigSize,
                LcdRenderer.INK, true, true, PixelSurface.ALIGN_LEFT);
        g.drawText("Mbps", x + 8, unitY, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
        int fillW = mbps > 0.05 ? Math.max(6, (int) Math.round(93 * Math.min(1.0, Math.log10(1.0 + mbps) / 3.0))) : 0;
        LcdRenderer.drawBar(g, x + 8, barY, 93, 3, 1, fillW, col);
    }

    private static void drawQuotaStrip(PixelSurface g, int x, int y, int w, int h, LcdState s) {
        int col = LcdRenderer.quotaColor(s);
        double ratio = Math.max(0.0, s.getQuotaUsageRatio());
        g.fillRoundRect(x, y, w, h, 8, LcdRenderer.SURFACE);
        g.strokeRect(x, y, w, h, 1, (s.capEnforcedActive || ratio >= 0.75) ? col : LcdRenderer.BORDER);

        boolean daily = s.isDailyQuotaPrimary();
        String leftText = (daily ? "DAY " : "DATA ") + LcdRenderer.formatQuotaCompact(
                daily ? s.dailyUsedMb : s.monthlyUsedMb, daily ? s.dailyLimitMb : s.monthlyLimitMb);
        String rightText = s.capEnforcedActive ? "CAP!" : ((int) Math.min(999L, Math.round(ratio * 100.0)) + "%");
        g.drawText(leftText, x + 8, y + 11, 9, LcdRenderer.INK, true, true, PixelSurface.ALIGN_LEFT);
        g.drawText(rightText, x + w - 8, y + 11, 9, col, true, true, PixelSurface.ALIGN_RIGHT);

        int barW = w - 16;
        int fillW = s.capEnforcedActive ? barW : (ratio > 0.005 ? Math.max(4, (int) Math.round(barW * Math.min(1.0, ratio))) : 0);
        LcdRenderer.drawBar(g, x + 8, y + 15, barW, 4, 2, fillW, col);
    }

    private static void drawSpectrumGauge(PixelSurface g, int x, int y, int w, double rsrp) {
        final int gap = 4;
        int segW = (w - gap * 3) / 4;
        for (int i = 0; i < 4; i++) {
            int sx = x + i * (segW + gap);
            g.fillRoundRect(sx, y + 1, (i == 3) ? (x + w - sx) : segW, 5, 2, SPECTRUM_COLS[i]);
        }
        double pos = mapRsrpToSegmentCoord(rsrp);
        int segIdx = Math.min(3, Math.max(0, (int) Math.floor(pos)));
        int segStart = x + segIdx * (segW + gap);
        int segSpan = (segIdx == 3) ? (x + w - segStart) : segW;
        int pinX = segStart + (int) Math.round((segSpan - 4) * Math.max(0.0, Math.min(1.0, pos - segIdx)));
        g.fillRect(pinX - 1, y - 2, 6, 11, LcdRenderer.BG);
        g.fillRoundRect(pinX, y - 1, 4, 9, 1, LcdRenderer.INK);
    }

    private static double mapRsrpToSegmentCoord(double rsrp) {
        if (!Double.isFinite(rsrp) || rsrp <= -120.0) return 0.0;
        if (rsrp < -105.0) return (rsrp + 120.0) / 15.0;
        if (rsrp < -95.0) return 1.0 + (rsrp + 105.0) / 10.0;
        if (rsrp < -85.0) return 2.0 + (rsrp + 95.0) / 10.0;
        if (rsrp < -65.0) return 3.0 + Math.min(0.999, (rsrp + 85.0) / 20.0);
        return 3.999;
    }

    static void drawPageWifiQr(PixelSurface g, LcdState s) {
        String title = s.wifiQrMode == LcdState.WIFI_MODE_WEB_QR ? "WEB CONSOLE QR"
                : (s.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL ? "WIFI PSK REVEAL" : "WIFI JOIN QR");
        g.drawText(title, 8, 46, 11, LcdRenderer.INK, true, false, PixelSurface.ALIGN_LEFT);
        String bandLabel = formatWifiBandLabel(s.wifiBand);
        LcdRenderer.drawRightPill(g, 232, 34, 48, 16, bandLabel, LcdRenderer.SURFACE_ALT, LcdRenderer.COBALT_TEXT);

        if (s.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL) {
            LcdRenderer.drawCard(g, 8, 56, 224, 160);
            g.drawText("WIFI PASSPHRASE", 120, 84, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_CENTER);
            String psk = (s.wifiPassphrase != null && !s.wifiPassphrase.isEmpty()) ? s.wifiPassphrase : s.wifiPassphraseMasked;
            g.fillRoundRect(20, 100, 200, 48, 8, LcdRenderer.SURFACE_ALT);
            g.strokeRect(20, 100, 200, 48, 1, LcdRenderer.BORDER);
            int pskSize = psk.length() > 22 ? 12 : (psk.length() > 16 ? 14 : 17);
            g.drawText(LcdRenderer.truncateToWidth(g, psk, pskSize, true, true, 184),
                    120, 100 + (48 + pskSize) / 2 - 2, pskSize, LcdRenderer.INK, true, true, PixelSurface.ALIGN_CENTER);
            int remS = Math.max(1, Math.min(KeyStateMachine.PSK_TIMEOUT_S, s.pskRevealRemainingS));
            g.drawText("AUTO-HIDES IN " + remS + "s", 120, 178, 10, LcdRenderer.AMBER, true, false, PixelSurface.ALIGN_CENTER);
            LcdRenderer.drawBar(g, 40, 190, 160, 4, 2, Math.max(6, Math.round(160.0f * remS / KeyStateMachine.PSK_TIMEOUT_S)), LcdRenderer.AMBER);
        } else {
            boolean isWebQr = s.wifiQrMode == LcdState.WIFI_MODE_WEB_QR;
            String payload = isWebQr ? s.getWebConsoleUrl()
                    : ((s.wifiSsid == null || s.wifiSsid.trim().isEmpty()) ? ""
                            : QrMatrix.formatWifiPayload(s.wifiSsid, s.wifiPassphrase, s.wifiHidden));
            QrMatrix qr;
            try { qr = payload.isEmpty() ? null : QrMatrix.encode(payload); }
            catch (IllegalArgumentException tooLong) { qr = null; }
            if (qr == null) {
                LcdRenderer.drawCard(g, 8, 56, 224, 160);
                if (payload.isEmpty()) {
                    g.drawText(isWebQr ? "NO CONSOLE URL" : "NO WIFI SSID", 120, 128, 13, LcdRenderer.INK, true, false, PixelSurface.ALIGN_CENTER);
                    g.drawText(isWebQr ? "WAITING FOR LAN IP" : "WAITING FOR SOFTAP", 120, 152, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_CENTER);
                } else {
                    LcdRenderer.drawPill(g, 74, 78, 92, 18, "LIMIT >" + QrMatrix.MAX_BYTE_LENGTH + "B", LcdRenderer.AMBER_BG, LcdRenderer.AMBER);
                    g.drawText("QR TOO LONG", 120, 126, 14, LcdRenderer.INK, true, false, PixelSurface.ALIGN_CENTER);
                    g.drawText(s.controlsTwoButton ? "PRESS BOTH TO REVEAL PSK" : "HOLD TO REVEAL PSK",
                            120, 154, 10, LcdRenderer.INK, true, false, PixelSurface.ALIGN_CENTER);
                    g.drawText("OR SHORTEN SSID / PSK", 120, 176, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_CENTER);
                }
            } else {
                g.fillRoundRect(40, 56, 160, 160, 8, LcdRenderer.WHITE);
                g.strokeRect(40, 56, 160, 160, 1, 0xFF38383D);
                g.drawQrMatrix(qr, 40, 56, 160, LcdRenderer.BLACK);
            }
        }

        LcdRenderer.drawCard(g, 8, 223, 224, 73);
        LcdRenderer.drawKvRow(g, 16, 242, "SSID", (s.wifiSsid != null && !s.wifiSsid.isEmpty()) ? s.wifiSsid : "--", LcdRenderer.INK);
        String consoleDisplay = stripScheme(s.getWebConsoleUrl());
        LcdRenderer.drawKvRow(g, 16, 263, "CONSOLE", consoleDisplay.isEmpty() ? "--" : consoleDisplay, LcdRenderer.COBALT_TEXT);
        g.drawLine(16, 271, 224, 271, 1, LcdRenderer.BORDER);
        g.drawText(s.wifiChannel > 0 ? (bandLabel + "  CH " + s.wifiChannel) : (bandLabel + "  CH --"),
                16, 287, 10, LcdRenderer.MUTED, false, false, PixelSurface.ALIGN_LEFT);
        g.drawText(s.wifiClients + (s.wifiClients == 1 ? " CLIENT" : " CLIENTS"),
                224, 287, 10, LcdRenderer.INK, true, false, PixelSurface.ALIGN_RIGHT);
    }

    private static String stripScheme(String url) {
        if (url == null) return "";
        if (url.startsWith("https://")) return url.substring(8);
        if (url.startsWith("http://")) return url.substring(7);
        return url;
    }

    private static String formatWifiBandLabel(String band) {
        if (band == null) return "Wi-Fi";
        String b = band.trim().toLowerCase(Locale.US);
        if ("5ghz".equals(b) || "5g".equals(b) || "5".equals(b)) return "5 GHz";
        if ("2.4ghz".equals(b) || "24ghz".equals(b) || "2.4".equals(b)) return "2.4 GHz";
        if ("6ghz".equals(b) || "6g".equals(b) || "6".equals(b)) return "6 GHz";
        return "Wi-Fi";
    }

    static void drawOtpOverlay(PixelSurface g, LcdState s) {
        g.fillRect(0, LcdRenderer.HEADER_H, LcdRenderer.WIDTH, LcdRenderer.FOOTER_Y - LcdRenderer.HEADER_H, 0xEB0A0A0C);
        g.fillRoundRect(14, 62, LcdRenderer.WIDTH - 28, 198, 8, LcdRenderer.SURFACE);
        g.strokeRect(14, 62, LcdRenderer.WIDTH - 28, 198, 2, LcdRenderer.COBALT);

        int remS = Math.max(1, Math.min(KeyStateMachine.OTP_TIMEOUT_S, s.otpRemainingS));
        g.drawText("SMS OTP CODE", 26, 88, 11, LcdRenderer.COBALT_TEXT, true, false, PixelSurface.ALIGN_LEFT);
        LcdRenderer.drawPill(g, 174, 74, 40, 18, remS + "s", LcdRenderer.AMBER_BG, LcdRenderer.AMBER);
        g.drawLine(26, 100, 214, 100, 1, LcdRenderer.BORDER);

        g.fillRoundRect(26, 112, 188, 56, 8, LcdRenderer.SURFACE_ALT);
        g.strokeRect(26, 112, 188, 56, 1, LcdRenderer.BORDER);
        String code = LcdRenderer.truncate(s.otpCode, 10);
        int codeSize = code.length() >= 9 ? 24 : (code.length() >= 7 ? 28 : 34);
        g.drawText(code, LcdRenderer.WIDTH / 2, 112 + (56 + codeSize) / 2 - 4, codeSize, LcdRenderer.INK, true, true, PixelSurface.ALIGN_CENTER);
        LcdRenderer.drawBar(g, 26, 176, 188, 4, 2, Math.max(6, Math.round(188.0f * remS / KeyStateMachine.OTP_TIMEOUT_S)), LcdRenderer.AMBER);

        g.drawText(LcdRenderer.truncateToWidth(g, "FROM: " + (s.otpSender != null ? s.otpSender : ""), 11, false, true, 188),
                LcdRenderer.WIDTH / 2, 206, 11, LcdRenderer.MUTED, false, true, PixelSurface.ALIGN_CENTER);
        g.drawText(s.controlsTwoButton ? "PRESS UP/DN TO DISMISS" : "PRESS KEY TO DISMISS",
                LcdRenderer.WIDTH / 2, 238, 10, LcdRenderer.INK, true, false, PixelSurface.ALIGN_CENTER);
    }

    static void drawOfflineFailSafe(PixelSurface g, LcdState s) {
        boolean restarting = s.linkState == LcdState.LINK_RESTARTING || s.trialActive;
        LcdRenderer.drawCard(g, 8, 34, 224, 74);
        String pillLabel = restarting ? "OTA TRIAL" : "OFFLINE";
        int pillW = Math.max(62, g.measureText(pillLabel, 9, true, false) + 16);
        LcdRenderer.drawPill(g, 16, 42, pillW, 16, pillLabel,
                restarting ? LcdRenderer.AMBER_BG : LcdRenderer.CRIMSON_BG,
                restarting ? LcdRenderer.AMBER : LcdRenderer.CRIMSON);
        g.drawText(restarting ? "Agent Restarting" : "Offline - USB ADB Ready", 16, 77, 13, LcdRenderer.INK, true, false, PixelSurface.ALIGN_LEFT);
        g.drawText(restarting ? ("Health trial active (" + s.trialSecondsRemaining + "s)") : (s.getApiEndpoint() + " unreachable"),
                16, 95, 10, LcdRenderer.MUTED, false, true, PixelSurface.ALIGN_LEFT);

        LcdRenderer.drawCard(g, 8, 116, 224, 136);
        String verVal = (s.version != null && !s.version.trim().isEmpty()) ? ("v" + LcdRenderer.truncate(s.version.trim(), 10)) : "--";
        String slotVal = (s.activeSlot != null && !s.activeSlot.trim().isEmpty()) ? s.activeSlot.trim().toUpperCase(Locale.US) : "--";
        LcdRenderer.drawKvRow(g, 16, 137, "SLOT / VER", slotVal + "  " + verVal, LcdRenderer.INK);
        g.drawLine(16, 147, 224, 147, 1, LcdRenderer.BORDER);

        g.drawText("LAST ROLLBACK", 16, 166, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
        boolean hasRb = s.lastRollbackReason != null && !s.lastRollbackReason.isEmpty();
        g.drawText(LcdRenderer.truncateToWidth(g, hasRb ? s.lastRollbackReason : "None", 10, false, true, 208),
                16, 184, 10, hasRb ? LcdRenderer.AMBER : LcdRenderer.MUTED, false, true, PixelSurface.ALIGN_LEFT);
        g.drawText("LAST PANIC", 16, 212, 10, LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_LEFT);
        boolean hasPn = s.lastPanicSummary != null && !s.lastPanicSummary.isEmpty();
        g.drawText(LcdRenderer.truncateToWidth(g, hasPn ? s.lastPanicSummary : "None", 10, false, true, 208),
                16, 230, 10, hasPn ? LcdRenderer.CRIMSON : LcdRenderer.MUTED, false, true, PixelSurface.ALIGN_LEFT);

        g.fillRoundRect(20, 262, 200, 30, 8, LcdRenderer.COBALT_BG);
        g.strokeRect(20, 262, 200, 30, 1, LcdRenderer.COBALT);
        String retryCta = s.controlsTwoButton ? ("BOTH: OK TO RETRY :" + s.getApiPort())
                : ("HOLD " + KeyStateMachine.holdDurationLabel() + " TO RETRY :" + s.getApiPort());
        g.drawText(retryCta, LcdRenderer.WIDTH / 2, 281, 10, LcdRenderer.COBALT_TEXT, true, false, PixelSurface.ALIGN_CENTER);
    }

    private static int drawWanBadges(PixelSurface g, int rightX, int y, LcdState s) {
        final int h = 15, gap = 3, textY = y + (h + 9) / 2 - 1;
        int x = rightX;
        String wan = s.activeWan == null ? "cellular" : s.activeWan;
        String label;
        int bg, fg;
        if ("wifi".equalsIgnoreCase(wan)) { label = "WiFi"; bg = LcdRenderer.COBALT_BG; fg = LcdRenderer.COBALT_TEXT; }
        else if ("ethernet".equalsIgnoreCase(wan)) { label = "ETH"; bg = 0xFF122C38; fg = LcdRenderer.SKY; }
        else if ("none".equalsIgnoreCase(wan)) { label = "NO WAN"; bg = LcdRenderer.CRIMSON_BG; fg = LcdRenderer.CRIMSON; }
        else { label = LcdRenderer.compactCellularBadge(s.networkMode); bg = LcdRenderer.EMERALD_BG; fg = LcdRenderer.EMERALD; }
        int wanW = Math.max(24, g.measureText(label, 9, true, false) + 10);
        x -= wanW;
        g.fillRoundRect(x, y, wanW, h, h / 2, bg);
        g.drawText(label, x + wanW / 2, textY, 9, fg, true, false, PixelSurface.ALIGN_CENTER);

        if (s.wanFailoverActive) {
            int fbW = g.measureText("FB", 9, true, false) + 16;
            x -= gap + fbW;
            g.fillRoundRect(x, y, fbW, h, h / 2, LcdRenderer.AMBER_BG);
            g.fillRoundRect(x + 4, y + 5, 5, 5, 2, LcdRenderer.AMBER);
            g.drawText("FB", x + 12, textY, 9, LcdRenderer.AMBER, true, false, PixelSurface.ALIGN_LEFT);
        }
        if (s.captivePortalActive) {
            int cpW = Math.max(22, g.measureText("CP", 9, true, false) + 10);
            x -= gap + cpW;
            g.fillRoundRect(x, y, cpW, h, h / 2, LcdRenderer.AMBER);
            g.drawText("CP", x + cpW / 2, textY, 9, LcdRenderer.BLACK, true, false, PixelSurface.ALIGN_CENTER);
        }
        if (s.autoSimEnabled) {
            int asW = Math.max(48, g.measureText("AUTO-SIM", 9, true, false) + 10);
            x -= gap + asW;
            g.fillRoundRect(x, y, asW, h, h / 2, s.autoSimPausedByEsimLock ? LcdRenderer.AMBER_BG : LcdRenderer.COBALT_BG);
            g.drawText("AUTO-SIM", x + asW / 2, textY, 9, s.autoSimPausedByEsimLock ? LcdRenderer.AMBER : LcdRenderer.COBALT_TEXT,
                    true, false, PixelSurface.ALIGN_CENTER);
        }
        return x;
    }

    private static String homeWanSubtitle(LcdState s) {
        String wan = s.activeWan == null ? "cellular" : s.activeWan;
        if ("wifi".equalsIgnoreCase(wan)) return (s.wifiWanSsid != null && !s.wifiWanSsid.isEmpty()) ? s.wifiWanSsid : "Wi-Fi WAN";
        if ("ethernet".equalsIgnoreCase(wan)) return "Ethernet WAN";
        if ("none".equalsIgnoreCase(wan)) return "No active uplink";
        return (s.caSummary != null && !s.caSummary.isEmpty() && !"--".equals(s.caSummary)) ? s.caSummary : s.networkMode;
    }

    private static String qualityLabel(String q) {
        if ("strong".equalsIgnoreCase(q)) return "STRONG";
        if ("good".equalsIgnoreCase(q)) return "GOOD";
        if ("fair".equalsIgnoreCase(q)) return "FAIR";
        return "WEAK";
    }

    private static int qualityColor(String q) {
        if ("strong".equalsIgnoreCase(q) || "good".equalsIgnoreCase(q)) return LcdRenderer.EMERALD;
        return "fair".equalsIgnoreCase(q) ? LcdRenderer.AMBER : LcdRenderer.CRIMSON;
    }

    private static int qualityBg(String q) {
        if ("strong".equalsIgnoreCase(q) || "good".equalsIgnoreCase(q)) return LcdRenderer.EMERALD_BG;
        return "fair".equalsIgnoreCase(q) ? LcdRenderer.AMBER_BG : LcdRenderer.CRIMSON_BG;
    }
}
