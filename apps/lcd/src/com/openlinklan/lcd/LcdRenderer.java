package com.openlinklan.lcd;

import java.util.Locale;

/**
 * Pure 240x320 Canvas renderer entry point: shared palette, persistent header/footer chrome,
 * reusable primitives, and dispatch to primary/detail/signal-finder renderers.
 */
public final class LcdRenderer {
    public static final int WIDTH = 240;
    public static final int HEIGHT = 320;
    public static final int HEADER_H = 28;
    public static final int FOOTER_Y = 304;
    public static final int FOOTER_H = 16;

    static final int BG = 0xFF0A0A0C;
    static final int CHROME_BG = 0xFF121214;
    static final int SURFACE = 0xFF1C1C1E;
    static final int SURFACE_ALT = 0xFF28282D;
    static final int BORDER = 0xFF34343A;
    static final int INK = 0xFFF5F5F7;
    static final int MUTED = 0xFFA1A1A6;
    static final int DIM = 0xFF6E6E73;
    static final int PIP_IDLE = 0xFF52525B;
    static final int SKY = 0xFF32ADE6;
    static final int VIOLET = 0xFFA78BFA;
    static final int VIOLET_BG = 0xFF2A1E44;
    static final int EMERALD = 0xFF30D158;
    static final int EMERALD_BG = 0xFF142E1D;
    static final int AMBER = 0xFFFF9F0A;
    static final int AMBER_BG = 0xFF33240F;
    static final int CRIMSON = 0xFFFF453A;
    static final int CRIMSON_BG = 0xFF351719;
    static final int COBALT = 0xFF0A84FF;
    static final int COBALT_BG = 0xFF172C46;
    static final int COBALT_TEXT = 0xFF58A9FF;
    static final int WHITE = 0xFFFFFFFF;
    static final int BLACK = 0xFF000000;

    private LcdRenderer() {}

    public static void render(PixelSurface g, LcdState s) {
        boolean offline = s.linkState == LcdState.LINK_OFFLINE || s.linkState == LcdState.LINK_RESTARTING;
        boolean signalFinderActive = !offline && s.signalFinder != null && s.signalFinder.active;

        if (signalFinderActive) {
            SignalFinderRenderer.render(g, s);
        } else {
            g.clear(BG);
            drawHeader(g, s);
            if (offline) {
                LcdPrimaryPages.drawOfflineFailSafe(g, s);
            } else {
                switch (s.pageIndex) {
                    case 0: LcdPrimaryPages.drawPageSignal(g, s); break;
                    case 1: LcdPrimaryPages.drawPageWifiQr(g, s); break;
                    case 2: LcdDetailPages.drawPagePower(g, s); break;
                    case 3: LcdDetailPages.drawPageNetwork(g, s); break;
                    default: LcdDetailPages.drawPageSystem(g, s); break;
                }
            }
        }
        if (s.otpOverlayActive && s.otpOverlayEnabled) {
            LcdPrimaryPages.drawOtpOverlay(g, s);
        }
        drawFooter(g, s);
    }

    private static void drawHeader(PixelSurface g, LcdState s) {
        g.fillRect(0, 0, WIDTH, HEADER_H, CHROME_BG);
        g.drawLine(0, HEADER_H - 1, WIDTH, HEADER_H - 1, 1, BORDER);

        boolean offline = s.linkState == LcdState.LINK_OFFLINE;
        boolean restarting = s.linkState == LcdState.LINK_RESTARTING;
        int bars = offline ? 0 : signalBars(s.signalQuality);
        int barColor = restarting ? AMBER : (bars >= 3 ? EMERALD : (bars == 2 ? AMBER : CRIMSON));
        for (int i = 0; i < 4; i++) {
            int bh = 4 + i * 3;
            g.fillRect(8 + i * 4, 20 - bh, 3, bh, i < bars ? barColor : 0xFF3A3A40);
        }

        String rat = compactRat(s.networkMode);
        g.drawText(rat, 28, 18, 11, offline ? MUTED : INK, true, true, PixelSurface.ALIGN_LEFT);
        int simX = Math.min(82, 28 + g.measureText(rat, 11, true, true) + 6);
        g.fillRoundRect(simX, 7, 22, 14, 4, SURFACE_ALT);
        g.drawText(s.simSlot == 0 ? "S1" : "eS", simX + 11, 17, 9, COBALT_TEXT, true, false, PixelSurface.ALIGN_CENTER);

        int battPct = Math.max(0, Math.min(100, s.batteryPct));
        boolean chargingActive = !s.chargingPaused && "Charging".equalsIgnoreCase(s.chargingState);
        int battCol = battPct <= 15 ? CRIMSON
                : (s.topUpActive ? AMBER : (s.enableSc ? EMERALD : (chargingActive ? SKY : INK)));
        String battText = battPct + "%";
        int battX = WIDTH - 24;
        g.fillRect(WIDTH - 20, 10, 10, 8, BORDER);
        g.fillRect(WIDTH - 19, 11, 8, 6, BG);
        g.fillRect(WIDTH - 10, 12, 2, 4, BORDER);
        if (battPct > 0) g.fillRect(WIDTH - 18, 12, Math.max(1, Math.round(6.0f * battPct / 100.0f)), 4, battCol);
        g.drawText(battText, battX, 18, 11, battCol, true, true, PixelSurface.ALIGN_RIGHT);
        g.drawText("W:" + s.wifiClients, battX - g.measureText(battText, 11, true, true) - 8, 18,
                11, MUTED, true, true, PixelSurface.ALIGN_RIGHT);
    }

    private static void drawFooter(PixelSurface g, LcdState s) {
        g.fillRect(0, FOOTER_Y, WIDTH, FOOTER_H, CHROME_BG);
        g.drawLine(0, FOOTER_Y, WIDTH, FOOTER_Y, 1, BORDER);

        boolean pagesActive = s.linkState != LcdState.LINK_OFFLINE && s.linkState != LcdState.LINK_RESTARTING;
        boolean signalFinderActive = pagesActive && s.signalFinder != null && s.signalFinder.active;

        if (s.holdActive) {
            float p = Math.max(0.0f, Math.min(1.0f, s.holdProgress));
            g.fillRoundRect(8, FOOTER_Y + 3, WIDTH - 16, 10, 4, SURFACE_ALT);
            boolean ready = p >= 1.0f;
            g.fillRoundRect(8, FOOTER_Y + 3, Math.max(4, Math.round((WIDTH - 16) * p)), 10, 4, ready ? EMERALD : COBALT);
            String label = ready ? (signalFinderActive ? "RELEASE: RESET PK" : "RELEASE TO RUN")
                    : ("HOLD " + KeyStateMachine.holdDurationLabel() + "...");
            g.drawText(label, WIDTH / 2, FOOTER_Y + 11, 9, ready ? BLACK : INK, true, false, PixelSurface.ALIGN_CENTER);
            return;
        }

        boolean hasFeedback = s.actionFeedback != null && !s.actionFeedback.isEmpty();
        boolean otpShowing = s.otpOverlayActive && s.otpOverlayEnabled;
        if (signalFinderActive && !otpShowing) {
            g.fillRoundRect(6, FOOTER_Y + 2, 46, 12, 6, COBALT_BG);
            g.drawText("FINDER", 29, FOOTER_Y + 11, 8, COBALT_TEXT, true, false, PixelSurface.ALIGN_CENTER);
            String sfHint = hasFeedback ? s.actionFeedback
                    : (s.controlsTwoButton ? LcdControlsSupport.twoButtonSignalFinderHint() : "TAP: EXIT | HOLD: RST PK");
            g.drawText(truncateToWidth(g, sfHint, 9, hasFeedback, false, WIDTH - 8 - 58),
                    WIDTH - 8, FOOTER_Y + 11, 9, hasFeedback ? COBALT_TEXT : MUTED, hasFeedback, false, PixelSurface.ALIGN_RIGHT);
            return;
        }

        for (int i = 0; i < LcdState.PAGE_COUNT; i++) {
            int cx = 10 + i * 10;
            int cy = FOOTER_Y + 8;
            if (pagesActive && i == s.pageIndex) g.fillRoundRect(cx - 4, cy - 3, 8, 6, 3, COBALT);
            else g.fillRoundRect(cx - 2, cy - 2, 4, 4, 2, PIP_IDLE);
        }

        String hint;
        int hintCol = hasFeedback ? COBALT_TEXT : MUTED;
        boolean hintBold = hasFeedback;
        if (hasFeedback) {
            hint = s.actionFeedback;
        } else if (otpShowing) {
            hint = s.controlsTwoButton ? "UP/DN: DISMISS OTP" : "ANY KEY: DISMISS OTP";
            hintCol = COBALT_TEXT;
            hintBold = true;
        } else if (pagesActive && s.pageIndex == LcdState.PAGE_SYSTEM && s.armedAction != LcdState.ARMED_NONE) {
            hint = s.controlsTwoButton ? "UP/DN: ABORT" : "ANY KEY: ABORT";
            hintCol = AMBER;
            hintBold = true;
        } else if (s.controlsTwoButton) {
            hint = LcdControlsSupport.twoButtonFooterHint(s, pagesActive);
        } else if (!pagesActive) {
            hint = "HOLD: RETRY :" + s.getApiPort();
        } else {
            switch (s.pageIndex) {
                case 0: hint = "NEXT | HOLD: FINDER"; break;
                case 1: hint = "NEXT | HOLD: QR/PSK"; break;
                case 2: hint = "NEXT | HOLD: " + page3CycleShortLabel(s); break;
                case 3: hint = "NEXT | HOLD: TAILSCALE"; break;
                default: hint = "MOVE | HOLD: RUN OP"; break;
            }
        }
        g.drawText(truncateToWidth(g, hint, 9, hintBold, false, WIDTH - 8 - 68),
                WIDTH - 8, FOOTER_Y + 11, 9, hintCol, hintBold, false, PixelSurface.ALIGN_RIGHT);
    }

    static String page3CycleShortLabel(LcdState s) {
        String next = KeyStateMachine.nextPage3CycleTarget(s);
        if ("desk_60".equals(next)) return "DESK 60%";
        if ("daily_80".equals(next)) return "CAP 80%";
        if ("top_up".equals(next)) return "TOP-UP";
        return "DESK 50%";
    }

    static void drawCard(PixelSurface g, int x, int y, int w, int h) {
        g.fillRoundRect(x, y, w, h, 8, SURFACE);
        g.strokeRect(x, y, w, h, 1, BORDER);
    }

    static void drawPill(PixelSurface g, int x, int y, int w, int h, String label, int bg, int fg) {
        g.fillRoundRect(x, y, w, h, h / 2, bg);
        int textSize = h >= 24 ? 11 : (h >= 20 ? 10 : 9);
        g.drawText(label, x + w / 2, y + (h + textSize) / 2 - 1, textSize, fg, true, false, PixelSurface.ALIGN_CENTER);
    }

    static int drawRightPill(PixelSurface g, int rightX, int y, int minW, int pad, String label, int bg, int fg) {
        int w = Math.max(minW, g.measureText(label, 9, true, false) + pad);
        int x = rightX - w;
        drawPill(g, x, y, w, 16, label, bg, fg);
        return x;
    }

    static void drawBar(PixelSurface g, int x, int y, int w, int h, int radius, int fillW, int col) {
        g.fillRoundRect(x, y, w, h, radius, 0xFF121215);
        if (fillW > 0) g.fillRoundRect(x, y, fillW, h, radius, col);
    }

    static void drawKvRow(PixelSurface g, int x, int y, String k, String v, int valColor) {
        g.drawText(k, x, y, 10, MUTED, false, false, PixelSurface.ALIGN_LEFT);
        int maxValW = Math.max(40, (WIDTH - 2 * x) - g.measureText(k, 10, false, false) - 8);
        g.drawText(truncateToWidth(g, v, 11, true, true, maxValW), WIDTH - x, y, 11, valColor, true, true, PixelSurface.ALIGN_RIGHT);
    }

    static int quotaColor(LcdState s) {
        if (s.capEnforcedActive) return CRIMSON;
        double ratio = s.getQuotaUsageRatio();
        return ratio >= 0.90 ? CRIMSON : (ratio >= 0.75 ? AMBER : EMERALD);
    }

    static String formatQuotaCompact(double usedMb, double limitMb) {
        if (limitMb >= 1024.0) {
            double usedGb = usedMb / 1024.0;
            double limitGb = limitMb / 1024.0;
            String uStr = usedGb >= 100.0 ? fmt0(usedGb) : fmt1(usedGb, false);
            String lStr = Math.abs(limitGb - Math.rint(limitGb)) < 0.05 ? fmt0(limitGb) : fmt1(limitGb, false);
            return uStr + "/" + lStr + "G";
        }
        return fmt0(usedMb) + "/" + fmt0(limitMb) + "M";
    }

    static String fmt0(double v) {
        if (!Double.isFinite(v)) return String.format(Locale.US, "%.0f", v);
        long r = Math.round(v);
        if (r == 0L && Double.doubleToRawLongBits(v) < 0L) return "-0";
        return Long.toString(r);
    }

    static String fmt1(double v, boolean signed) {
        if (!Double.isFinite(v) || Math.abs(v) > 1e14) {
            return String.format(Locale.US, signed ? "%+.1f" : "%.1f", v);
        }
        boolean neg = Double.doubleToRawLongBits(v) < 0L;
        long tenths = Math.round(Math.abs(v) * 10.0);
        long whole = tenths / 10L;
        int frac = (int) (tenths % 10L);
        StringBuilder sb = new StringBuilder(12);
        if (neg) sb.append('-');
        else if (signed) sb.append('+');
        sb.append(whole).append('.').append((char) ('0' + frac));
        return sb.toString();
    }

    static String truncate(String s, int max) {
        if (s == null) return "";
        if (s.length() <= max) return s;
        return max <= 3 ? s.substring(0, max) : s.substring(0, max - 2) + "..";
    }

    static String truncateToWidth(PixelSurface g, String s, int px, boolean bold, boolean mono, int maxW) {
        if (s == null || s.isEmpty()) return "";
        if (g.measureText(s, px, bold, mono) <= maxW) return s;
        int lo = 1;
        int hi = s.length() - 1;
        int best = 1;
        while (lo <= hi) {
            int mid = (lo + hi) >>> 1;
            if (g.measureText(s.substring(0, mid) + "..", px, bold, mono) <= maxW) {
                best = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        return s.substring(0, best) + "..";
    }

    static String compactCellularBadge(String mode) {
        if (mode == null) return "CELL";
        String upper = mode.trim().toUpperCase(Locale.US);
        if (upper.isEmpty() || "--".equals(upper) || "NO SERVICE".equals(upper) || "UNKNOWN".equals(upper)) return "CELL";
        if (upper.contains("5G") || upper.contains("NR") || upper.contains("NSA") || hasWordToken(upper, "SA")) return "5G";
        if (upper.contains("LTE") || upper.contains("4G")) return "LTE";
        if (upper.contains("3G") || upper.contains("UMTS") || upper.contains("WCDMA") || upper.contains("HSPA")) return "3G";
        if (upper.contains("2G") || upper.contains("GSM") || upper.contains("EDGE")) return "2G";
        return "CELL";
    }

    private static boolean hasWordToken(String text, String token) {
        int from = 0;
        while (true) {
            int idx = text.indexOf(token, from);
            if (idx < 0) return false;
            int end = idx + token.length();
            boolean leftOk = idx == 0 || !Character.isLetterOrDigit(text.charAt(idx - 1));
            boolean rightOk = end >= text.length() || !Character.isLetterOrDigit(text.charAt(end));
            if (leftOk && rightOk) return true;
            from = idx + 1;
        }
    }

    static String compactWanTag(String activeWan, String networkMode) {
        if ("wifi".equalsIgnoreCase(activeWan)) return "WiFi";
        if ("ethernet".equalsIgnoreCase(activeWan)) return "ETH";
        if ("none".equalsIgnoreCase(activeWan)) return "NONE";
        return compactCellularBadge(networkMode);
    }

    private static int signalBars(String quality) {
        if ("strong".equalsIgnoreCase(quality)) return 4;
        if ("good".equalsIgnoreCase(quality)) return 3;
        if ("fair".equalsIgnoreCase(quality)) return 2;
        return 1;
    }

    static int scoreColor(int score) { return score >= 75 ? EMERALD : (score >= 45 ? AMBER : CRIMSON); }
    static int scoreBg(int score) { return score >= 75 ? EMERALD_BG : (score >= 45 ? AMBER_BG : CRIMSON_BG); }

    static boolean isAutoRfBadgeVisible(String rfAutoState) {
        return rfAutoState != null && !rfAutoState.isEmpty() && !"disabled".equalsIgnoreCase(rfAutoState);
    }

    static int rfAutoBadgeColor(String st) {
        if ("monitoring".equalsIgnoreCase(st)) return EMERALD;
        if ("sweeping".equalsIgnoreCase(st)) return COBALT_TEXT;
        if ("healing".equalsIgnoreCase(st) || "rollback_pending".equalsIgnoreCase(st)) return AMBER;
        return MUTED;
    }

    static int rfAutoBadgeBg(String st) {
        if ("monitoring".equalsIgnoreCase(st)) return EMERALD_BG;
        if ("sweeping".equalsIgnoreCase(st)) return COBALT_BG;
        if ("healing".equalsIgnoreCase(st) || "rollback_pending".equalsIgnoreCase(st)) return AMBER_BG;
        return SURFACE_ALT;
    }

    static String formatBandwidthMhz(double mhz) {
        if (mhz <= 0.0 || !Double.isFinite(mhz)) return "--";
        double rounded = Math.rint(mhz);
        return (Math.abs(mhz - rounded) < 0.05) ? ((int) rounded + " MHz") : (fmt1(mhz, false) + " MHz");
    }

    static String compactRat(String mode) {
        if (mode == null) return "NO SVC";
        String upper = mode.trim().toUpperCase(Locale.US);
        if (upper.isEmpty() || "--".equals(upper) || "NO SERVICE".equals(upper) || "UNKNOWN".equals(upper)) return "NO SVC";
        if (upper.contains("NSA")) return "5G NSA";
        if (hasWordToken(upper, "SA")) return "5G SA";
        if (upper.contains("5G")) return "5G";
        if (upper.contains("LTE")) return "LTE";
        return truncate(mode.trim(), 6);
    }
}
