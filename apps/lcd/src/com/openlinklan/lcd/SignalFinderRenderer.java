package com.openlinklan.lcd;

import java.util.Locale;

/**
 * High-contrast, sunlight-readable 240x320 Signal-Finder placement renderer.
 */
final class SignalFinderRenderer {
    private static final int SF_BG = 0xFF000000;
    private static final int SF_CARD = 0xFF0E1015;
    private static final int SF_CHART_BG = 0xFF080A0E;
    private static final int SF_BORDER = 0xFF3E424D;
    private static final int SF_GRID = 0xFF232730;
    private static final int SF_GOLD = 0xFFFFD60A;
    private static final int SF_MUTED = 0xFFB4B8C2;

    private SignalFinderRenderer() {}

    static void render(PixelSurface g, LcdState s) {
        SignalFinderState sf = s.signalFinder;
        double rsrp = sf.hasSamples ? sf.currentRsrp : s.rsrp;
        double sinr = sf.hasSamples ? sf.currentSinr : s.sinr;
        int qualCol = qualityColor(rsrp, s.signalQuality);

        g.clear(SF_BG);
        drawTopBar(g, s, sf);
        drawGiantNumeralsCard(g, sf, rsrp, sinr, qualCol);
        drawSignalBar(g, s, sf, rsrp, qualCol);
        drawSparklineCard(g, sf, rsrp, qualCol);
        drawServingMetaCard(g, s, sf);
    }

    private static void drawTopBar(PixelSurface g, LcdState s, SignalFinderState sf) {
        g.fillRect(0, 0, LcdRenderer.WIDTH, LcdRenderer.HEADER_H, 0xFF101218);
        g.drawLine(0, LcdRenderer.HEADER_H - 1, LcdRenderer.WIDTH, LcdRenderer.HEADER_H - 1, 1, SF_BORDER);
        g.drawText("SIGNAL FINDER", 8, 18, 11, LcdRenderer.WHITE, true, false, PixelSurface.ALIGN_LEFT);

        int remS = Math.max(0, sf.remainingS);
        String timerText = remS + "s";
        boolean urgent = remS <= 20;
        int timerW = Math.max(36, g.measureText(timerText, 10, true, true) + 12);
        int timerX = LcdRenderer.WIDTH - 6 - timerW;
        g.fillRoundRect(timerX, 5, timerW, 18, 9, urgent ? LcdRenderer.AMBER : LcdRenderer.COBALT);
        g.drawText(timerText, timerX + timerW / 2, 18, 10, urgent ? LcdRenderer.BLACK : LcdRenderer.WHITE,
                true, true, PixelSurface.ALIGN_CENTER);

        if (s.isRfThrottled()) {
            LcdRenderer.drawRightPill(g, timerX - 4, 6, 52, 10, "THROTTLE", LcdRenderer.AMBER, LcdRenderer.BLACK);
        } else if (s.rfScore >= 0) {
            String sc = "RF " + s.rfScore;
            int scW = Math.max(36, g.measureText(sc, 9, true, true) + 10);
            int scX = timerX - 4 - scW;
            g.fillRoundRect(scX, 6, scW, 16, 8, LcdRenderer.scoreBg(s.rfScore));
            g.drawText(sc, scX + scW / 2, 17, 9, LcdRenderer.scoreColor(s.rfScore), true, true, PixelSurface.ALIGN_CENTER);
        }
    }

    private static void drawGiantNumeralsCard(PixelSurface g, SignalFinderState sf, double rsrp, double sinr, int qualCol) {
        g.fillRoundRect(6, 32, 228, 82, 8, SF_CARD);
        g.strokeRect(6, 32, 228, 82, 2, qualCol);

        g.drawText("RSRP (dBm)", 14, 46, 10, SF_MUTED, true, false, PixelSurface.ALIGN_LEFT);
        String rsrpStr = Double.isFinite(rsrp) ? LcdRenderer.fmt1(rsrp, false) : "--";
        g.drawText(rsrpStr, 14, 81, rsrpStr.length() >= 6 ? 25 : 28, LcdRenderer.WHITE, true, true, PixelSurface.ALIGN_LEFT);

        if (sf.hasSamples) {
            double dRsrp = sf.getRsrpDeltaFromStart();
            int dCol = dRsrp > 0.25 ? LcdRenderer.EMERALD : (dRsrp < -0.25 ? LcdRenderer.CRIMSON : SF_MUTED);
            g.drawText("START " + LcdRenderer.fmt1(dRsrp, true), 14, 104, 10, dCol, true, true, PixelSurface.ALIGN_LEFT);
        } else {
            g.drawText("SAMPLING...", 14, 104, 10, SF_MUTED, true, false, PixelSurface.ALIGN_LEFT);
        }

        g.drawLine(132, 40, 132, 106, 1, SF_BORDER);

        g.drawText("SINR (dB)", 140, 46, 10, SF_MUTED, true, false, PixelSurface.ALIGN_LEFT);
        String sinrStr = Double.isFinite(sinr) ? LcdRenderer.fmt1(sinr, true) : "--";
        int sinrCol = !Double.isFinite(sinr) ? SF_MUTED : (sinr >= 13.0 ? LcdRenderer.EMERALD : (sinr >= 3.0 ? LcdRenderer.AMBER : LcdRenderer.CRIMSON));
        g.drawText(sinrStr, 226, 81, sinrStr.length() >= 6 ? 22 : 26, sinrCol, true, true, PixelSurface.ALIGN_RIGHT);

        if (sf.hasSamples) {
            double dSinr = sf.getSinrDeltaFromStart();
            int dCol = dSinr > 0.25 ? LcdRenderer.EMERALD : (dSinr < -0.25 ? LcdRenderer.CRIMSON : SF_MUTED);
            g.drawText(LcdRenderer.fmt1(dSinr, true) + " dB", 226, 104, 10, dCol, true, true, PixelSurface.ALIGN_RIGHT);
        }
    }

    private static void drawSignalBar(PixelSurface g, LcdState s, SignalFinderState sf, double rsrp, int qualCol) {
        int bx = 8, by = 120, bw = 224, bh = 10;
        g.fillRoundRect(bx, by, bw, bh, 4, 0xFF1A1D24);
        g.fillRoundRect(bx, by, Math.max(6, (int) Math.round(bw * normalizeRsrp(rsrp))), bh, 4, qualCol);
        if (sf.hasSamples) {
            int peakX = bx + (int) Math.round((bw - 3) * normalizeRsrp(sf.peakRsrp));
            g.fillRect(peakX - 1, by - 2, 5, bh + 4, SF_BG);
            g.fillRect(peakX, by - 2, 3, bh + 4, SF_GOLD);
        }
        g.drawText(qualityLabel(rsrp, s.signalQuality), 8, 143, 10, qualCol, true, false, PixelSurface.ALIGN_LEFT);
        if (sf.hasSamples) {
            if (sf.isAtPeak()) {
                g.fillRoundRect(164, 132, 68, 14, 7, LcdRenderer.EMERALD);
                g.drawText("AT PEAK!", 198, 142, 9, LcdRenderer.BLACK, true, false, PixelSurface.ALIGN_CENTER);
            } else {
                g.drawText("PK " + LcdRenderer.fmt1(sf.peakRsrp, false) + " (" + LcdRenderer.fmt1(sf.getRsrpGapFromPeak(), false) + ")",
                        232, 143, 9, SF_GOLD, true, true, PixelSurface.ALIGN_RIGHT);
            }
        }
    }

    private static void drawSparklineCard(PixelSurface g, SignalFinderState sf, double currentRsrp, int qualCol) {
        g.fillRoundRect(6, 149, 228, 93, 8, SF_CHART_BG);
        g.strokeRect(6, 149, 228, 93, 1, SF_BORDER);
        g.drawText("SPARKLINE", 12, 162, 9, SF_MUTED, true, false, PixelSurface.ALIGN_LEFT);
        if (sf.hasSamples) {
            g.drawText("PEAK " + LcdRenderer.fmt1(sf.peakRsrp, false) + " / " + LcdRenderer.fmt1(sf.peakSinr, true),
                    228, 162, 9, SF_GOLD, true, true, PixelSurface.ALIGN_RIGHT);
        } else {
            g.drawText("PEAK --", 228, 162, 9, SF_MUTED, true, true, PixelSurface.ALIGN_RIGHT);
        }

        int px = 12, py = 169, pw = 216, ph = 54;
        g.drawLine(px, py, px + pw, py, 1, SF_GRID);
        g.drawLine(px, py + ph / 2, px + pw, py + ph / 2, 1, SF_GRID);
        g.drawLine(px, py + ph, px + pw, py + ph, 1, SF_GRID);

        int count = sf.getHistoryCount();
        if (count > 0) {
            double minV = sf.peakRsrp, maxV = sf.peakRsrp;
            for (int i = 0; i < count; i++) {
                double v = sf.getRsrpAt(i);
                if (v < minV) minV = v;
                if (v > maxV) maxV = v;
            }
            double span = Math.max(12.0, (maxV - minV) + 4.0);
            double mid = (maxV + minV) * 0.5;
            double low = mid - span * 0.5;
            double high = mid + span * 0.5;

            int peakY = mapY(sf.peakRsrp, low, high, py, ph);
            for (int dx = px; dx < px + pw; dx += 8) {
                g.drawLine(dx, peakY, Math.min(px + pw, dx + 4), peakY, 1, SF_GOLD);
            }
            g.fillRoundRect(px + 2, Math.max(py + 1, peakY - 6), 18, 11, 3, SF_GOLD);
            g.drawText("PK", px + 11, Math.max(py + 9, peakY + 2), 8, LcdRenderer.BLACK, true, true, PixelSurface.ALIGN_CENTER);

            int denom = Math.max(1, SignalFinderState.HISTORY_CAPACITY - 1);
            int offsetSlots = SignalFinderState.HISTORY_CAPACITY - count;
            int prevX = -1, prevY = -1, peakSampleX = -1, peakSampleY = -1;
            for (int i = 0; i < count; i++) {
                double v = sf.getRsrpAt(i);
                int sx = px + (int) Math.round(((offsetSlots + i) * (double) pw) / denom);
                int sy = mapY(v, low, high, py, ph);
                if (prevX >= 0) g.drawLine(prevX, prevY, sx, sy, 2, LcdRenderer.SKY);
                if (Math.abs(v - sf.peakRsrp) < 0.05) { peakSampleX = sx; peakSampleY = sy; }
                prevX = sx;
                prevY = sy;
            }
            if (peakSampleX >= 0) g.fillRect(peakSampleX - 2, peakSampleY - 2, 5, 5, SF_GOLD);
            if (prevX >= 0) g.fillRect(prevX - 2, prevY - 2, 5, 5, LcdRenderer.WHITE);
        } else {
            g.drawText("WAITING FOR " + Math.max(1, sf.cadenceHz) + "Hz RF SAMPLES...", 120, py + ph / 2 + 4,
                    9, SF_MUTED, false, true, PixelSurface.ALIGN_CENTER);
        }

        if (sf.hasSamples) {
            g.drawText("START " + LcdRenderer.fmt1(sf.startRsrp, false), 12, 236, 9, SF_MUTED, false, true, PixelSurface.ALIGN_LEFT);
            double dRsrp = sf.getRsrpDeltaFromStart();
            g.drawText("DELTA " + LcdRenderer.fmt1(dRsrp, true) + " dB", 228, 236, 9,
                    dRsrp >= 0.0 ? LcdRenderer.EMERALD : LcdRenderer.CRIMSON, true, true, PixelSurface.ALIGN_RIGHT);
        } else {
            g.drawText("NOW " + LcdRenderer.fmt1(currentRsrp, false) + " dBm", 12, 236, 9, qualCol, false, true, PixelSurface.ALIGN_LEFT);
        }
    }

    private static void drawServingMetaCard(PixelSurface g, LcdState s, SignalFinderState sf) {
        g.fillRoundRect(6, 246, 228, 53, 8, SF_CARD);
        g.strokeRect(6, 246, 228, 53, 1, SF_BORDER);

        g.drawText("BAND", 14, 265, 9, SF_MUTED, false, false, PixelSurface.ALIGN_LEFT);
        String band = (s.primaryBand != null && !s.primaryBand.isEmpty()) ? s.primaryBand : "--";
        g.drawText(LcdRenderer.truncate(band, 8), 48, 265, 11, LcdRenderer.COBALT_TEXT, true, true, PixelSurface.ALIGN_LEFT);

        g.drawText("PCI", 146, 265, 9, SF_MUTED, false, false, PixelSurface.ALIGN_LEFT);
        g.drawText(s.servingPci >= 0 ? Integer.toString(s.servingPci) : "--", 226, 265, 11, LcdRenderer.WHITE, true, true, PixelSurface.ALIGN_RIGHT);
        g.drawLine(14, 273, 226, 273, 1, SF_GRID);

        g.drawText("CA", 14, 291, 9, SF_MUTED, false, false, PixelSurface.ALIGN_LEFT);
        String caText = s.caBandwidthMhz > 0.0 ? LcdRenderer.formatBandwidthMhz(s.caBandwidthMhz) : LcdRenderer.truncate(s.caSummary, 11);
        g.drawText(caText, 48, 291, 11, LcdRenderer.SKY, true, true, PixelSurface.ALIGN_LEFT);
        g.drawText(LcdRenderer.compactRat(s.networkMode) + " " + Math.max(1, sf.cadenceHz) + "Hz",
                226, 291, 10, SF_MUTED, true, true, PixelSurface.ALIGN_RIGHT);
    }

    private static int mapY(double val, double low, double high, int topY, int height) {
        double norm = Math.max(0.0, Math.min(1.0, (val - low) / Math.max(1.0, high - low)));
        return topY + height - 2 - (int) Math.round(norm * (height - 4));
    }

    private static double normalizeRsrp(double rsrp) {
        return Double.isFinite(rsrp) ? Math.max(0.0, Math.min(1.0, (rsrp + 120.0) / 60.0)) : 0.0;
    }

    private static int qualityColor(double rsrp, String fallbackQuality) {
        if (SignalFinderState.isValidRsrp(rsrp)) {
            return rsrp >= -95.0 ? LcdRenderer.EMERALD : (rsrp >= -105.0 ? LcdRenderer.AMBER : LcdRenderer.CRIMSON);
        }
        if ("strong".equalsIgnoreCase(fallbackQuality) || "good".equalsIgnoreCase(fallbackQuality)) return LcdRenderer.EMERALD;
        return "fair".equalsIgnoreCase(fallbackQuality) ? LcdRenderer.AMBER : LcdRenderer.CRIMSON;
    }

    private static String qualityLabel(double rsrp, String fallbackQuality) {
        if (SignalFinderState.isValidRsrp(rsrp)) {
            if (rsrp >= -85.0) return "STRONG";
            if (rsrp >= -95.0) return "GOOD";
            if (rsrp >= -105.0) return "FAIR";
            return "WEAK";
        }
        return fallbackQuality != null ? fallbackQuality.toUpperCase(Locale.US) : "WEAK";
    }
}
