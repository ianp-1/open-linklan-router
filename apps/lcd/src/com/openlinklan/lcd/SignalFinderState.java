package com.openlinklan.lcd;

import java.util.Arrays;

/**
 * Pure-Java bounded session state for the 240x320 Signal-Finder placement mode.
 * Lazily allocates rolling history buffers so inactive LcdState snapshots cost zero array heap.
 */
public final class SignalFinderState {
    public static final int DEFAULT_DURATION_S = 120;
    public static final int HISTORY_CAPACITY = 36;
    private static final double MIN_VALID_RSRP = -160.0;
    private static final double MAX_VALID_RSRP = 0.0;

    public boolean active = false;
    public int remainingS = 0;
    public int cadenceHz = 2;

    public boolean hasSamples = false;
    public double startRsrp = Double.NaN;
    public double startSinr = Double.NaN;
    public double peakRsrp = Double.NaN;
    public double peakSinr = Double.NaN;
    public double currentRsrp = Double.NaN;
    public double currentSinr = Double.NaN;

    private double[] rsrpHistory;
    private double[] sinrHistory;
    private int historyHead = 0;
    private int historyCount = 0;

    private void ensureHistory() {
        if (rsrpHistory == null) {
            rsrpHistory = new double[HISTORY_CAPACITY];
            sinrHistory = new double[HISTORY_CAPACITY];
        }
    }

    public void start(int durationS, double initialRsrp, double initialSinr) {
        this.active = true;
        this.remainingS = clampDuration(durationS);
        this.cadenceHz = 2;
        clearSamples();
        recordSample(initialRsrp, initialSinr);
    }

    public void resetPeak(int durationS, double currentRsrpFallback, double currentSinrFallback) {
        if (!active) {
            start(durationS, currentRsrpFallback, currentSinrFallback);
            return;
        }
        double seedRsrp = hasSamples ? currentRsrp : currentRsrpFallback;
        double seedSinr = hasSamples ? currentSinr : currentSinrFallback;
        this.remainingS = clampDuration(durationS);
        clearSamples();
        recordSample(seedRsrp, seedSinr);
    }

    public void stop() {
        this.active = false;
        this.remainingS = 0;
    }

    public void recordSample(double rsrp, double sinr) {
        if (!active || !isValidRsrp(rsrp) || !Double.isFinite(sinr)) return;
        this.currentRsrp = rsrp;
        this.currentSinr = sinr;
        if (!this.hasSamples) {
            this.startRsrp = rsrp;
            this.startSinr = sinr;
            this.peakRsrp = rsrp;
            this.peakSinr = sinr;
            this.hasSamples = true;
        } else {
            if (rsrp > this.peakRsrp) this.peakRsrp = rsrp;
            if (sinr > this.peakSinr) this.peakSinr = sinr;
        }
        ensureHistory();
        this.rsrpHistory[historyHead] = rsrp;
        this.sinrHistory[historyHead] = sinr;
        this.historyHead = (this.historyHead + 1) % HISTORY_CAPACITY;
        if (this.historyCount < HISTORY_CAPACITY) this.historyCount++;
    }

    public boolean tickElapsedSeconds(int elapsedS) {
        if (!active || elapsedS <= 0) return false;
        remainingS -= elapsedS;
        if (remainingS <= 0) {
            remainingS = 0;
            active = false;
            return true;
        }
        return false;
    }

    public void syncFromServerResponse(boolean serverActive, int expiresS, int serverCadenceHz) {
        if (!serverActive) { stop(); return; }
        if (active) {
            if (expiresS > 0) this.remainingS = clampDuration(expiresS);
            if (serverCadenceHz > 0) this.cadenceHz = serverCadenceHz;
        }
    }

    public int getHistoryCount() { return historyCount; }
    public double getRsrpAt(int logicalIndex) { return rsrpHistory[physicalIndex(logicalIndex)]; }
    public double getSinrAt(int logicalIndex) { return sinrHistory[physicalIndex(logicalIndex)]; }
    public double getRsrpDeltaFromStart() { return hasSamples ? (currentRsrp - startRsrp) : 0.0; }
    public double getSinrDeltaFromStart() { return hasSamples ? (currentSinr - startSinr) : 0.0; }
    public double getRsrpGapFromPeak() { return hasSamples ? (currentRsrp - peakRsrp) : 0.0; }
    public boolean isAtPeak() { return hasSamples && currentRsrp >= (peakRsrp - 0.5); }

    public SignalFinderState copy() {
        SignalFinderState c = new SignalFinderState();
        copyInto(c);
        return c;
    }

    void copyInto(SignalFinderState c) {
        c.active = this.active;
        c.remainingS = this.remainingS;
        c.cadenceHz = this.cadenceHz;
        c.hasSamples = this.hasSamples;
        c.startRsrp = this.startRsrp;
        c.startSinr = this.startSinr;
        c.peakRsrp = this.peakRsrp;
        c.peakSinr = this.peakSinr;
        c.currentRsrp = this.currentRsrp;
        c.currentSinr = this.currentSinr;
        c.historyHead = this.historyHead;
        c.historyCount = this.historyCount;
        if (this.historyCount > 0 && this.rsrpHistory != null) {
            c.ensureHistory();
            System.arraycopy(this.rsrpHistory, 0, c.rsrpHistory, 0, HISTORY_CAPACITY);
            System.arraycopy(this.sinrHistory, 0, c.sinrHistory, 0, HISTORY_CAPACITY);
        }
    }

    private void clearSamples() {
        this.hasSamples = false;
        this.startRsrp = Double.NaN;
        this.startSinr = Double.NaN;
        this.peakRsrp = Double.NaN;
        this.peakSinr = Double.NaN;
        this.currentRsrp = Double.NaN;
        this.currentSinr = Double.NaN;
        this.historyHead = 0;
        this.historyCount = 0;
        if (this.rsrpHistory != null) {
            Arrays.fill(this.rsrpHistory, Double.NaN);
            Arrays.fill(this.sinrHistory, Double.NaN);
        }
    }

    private int physicalIndex(int logicalIndex) {
        if (logicalIndex < 0 || logicalIndex >= historyCount) {
            throw new IndexOutOfBoundsException("index=" + logicalIndex + " count=" + historyCount);
        }
        int start = (historyHead - historyCount + HISTORY_CAPACITY) % HISTORY_CAPACITY;
        return (start + logicalIndex) % HISTORY_CAPACITY;
    }

    static boolean isValidRsrp(double rsrp) {
        return Double.isFinite(rsrp) && rsrp > MIN_VALID_RSRP && rsrp < MAX_VALID_RSRP;
    }

    static int clampDuration(int durationS) {
        return durationS <= 0 ? DEFAULT_DURATION_S : Math.min(DEFAULT_DURATION_S, durationS);
    }
}
