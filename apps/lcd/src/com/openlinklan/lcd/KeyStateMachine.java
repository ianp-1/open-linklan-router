package com.openlinklan.lcd;

/**
 * Pure-Java button-only navigation and action state machine for mtk-kpd (24/25).
 */
public final class KeyStateMachine {
    public static final int KEY_VOL_UP = 24;
    public static final int KEY_VOL_DN = 25;
    public static final long HOLD_THRESHOLD_MS = 1500L;
    public static final long ARMED_COUNTDOWN_MS = 2000L;
    public static final int OTP_TIMEOUT_S = 15;
    public static final int PSK_TIMEOUT_S = 15;
    private static final String HOLD_LABEL = buildHoldLabel();

    private static String buildHoldLabel() {
        if (HOLD_THRESHOLD_MS % 1000L == 0L) return (HOLD_THRESHOLD_MS / 1000L) + "s";
        if (HOLD_THRESHOLD_MS % 100L == 0L) return (HOLD_THRESHOLD_MS / 1000L) + "." + ((HOLD_THRESHOLD_MS % 1000L) / 100L) + "s";
        return HOLD_THRESHOLD_MS + "ms";
    }

    public static String holdDurationLabel() { return HOLD_LABEL; }

    public interface Actions {
        void wakeDisplay();
        void refreshTelemetry();
        void toggleSmartCharging(boolean nextEnableSc);
        void setDeskChargePreset(String deskPreset);
        void setTopUpEnabled(boolean enabled);
        void cycleThermalProfile(String nextProfile);
        void toggleTailscale(boolean nextEnable);
        void executeModemReset();
        void executeReboot();
        void retryConnect();
        void startSignalFinder(int durationS);
        void stopSignalFinder();
        default void clearRfLocks() {}
        default void switchSimSlot(int nextSlot) {}
    }

    private final LcdState state;
    private final Actions actions;

    private int pressedKey = 0;
    private long pressDownMs = 0L;
    private int ignoreNextUpKey = 0;
    private long armedFireAtMs = 0L;
    private long lastOneSecTickMs = 0L;
    private long feedbackClearAtMs = 0L;
    private long pendingSingleTapAtMs = 0L;

    public KeyStateMachine(LcdState state, Actions actions) {
        this.state = state;
        this.actions = actions;
    }

    boolean needsFastTick() {
        return pressedKey != 0 || state.armedAction != LcdState.ARMED_NONE || pendingSingleTapAtMs > 0L;
    }

    public void onCustomKey(int ktecode, String status, boolean interactive, long nowMs) {
        if (ktecode != KEY_VOL_UP && ktecode != KEY_VOL_DN) return;
        if (!interactive) {
            resetHold();
            if ("up".equals(status)) actions.wakeDisplay();
            return;
        }
        if ("down".equals(status)) {
            if (state.armedAction != LcdState.ARMED_NONE) {
                cancelArmed(nowMs);
                ignoreNextUpKey = ktecode;
                return;
            }
            if (pressedKey == 0) {
                pressedKey = ktecode;
                pressDownMs = nowMs;
                state.holdActive = true;
                state.holdProgress = 0.0f;
                state.actionFeedback = "";
            }
            return;
        }
        if ("up".equals(status)) {
            if (ignoreNextUpKey == ktecode) { ignoreNextUpKey = 0; return; }
            if (pressedKey != ktecode) return;
            long heldMs = Math.max(0L, nowMs - pressDownMs);
            long downAtMs = pressDownMs;
            resetHold();
            if (heldMs >= HOLD_THRESHOLD_MS) {
                pendingSingleTapAtMs = 0L;
                handleHoldAction(nowMs);
            } else if (ktecode == KEY_VOL_DN && !state.controlsTwoButton && state.stockDoubleTapBack && canDeferSingleTap()) {
                if (pendingSingleTapAtMs > 0L && downAtMs <= pendingSingleTapAtMs) {
                    pendingSingleTapAtMs = 0L;
                    handleShortPress(KEY_VOL_UP, nowMs);
                } else {
                    pendingSingleTapAtMs = nowMs + LcdControlsSupport.clampDoubleTapMs(state.controlsDoubleTapMs);
                }
            } else {
                pendingSingleTapAtMs = 0L;
                handleShortPress(ktecode, nowMs);
            }
        }
    }

    public void onControlCommand(
            String kind, String command, String feedback,
            String preset, boolean interceptPower, long nowMs) {
        if (preset != null && !preset.trim().isEmpty()) {
            state.controlsPreset = LcdControlsSupport.normalizePreset(preset, state.controlsPreset);
        }
        state.controlsTwoButton = interceptPower;
        if (state.controlsTwoButton) state.stockDoubleTapBack = false;
        pendingSingleTapAtMs = 0L;
        LcdControlsSupport.clampPage5Cursor(state);
        if (feedback != null && !feedback.trim().isEmpty()) setFeedback(feedback.trim(), nowMs);
        if (!"lcd_command".equals(kind) || command == null || command.isEmpty()) return;
        switch (command) {
            case "nav_next":
                if (state.armedAction != LcdState.ARMED_NONE) cancelArmed(nowMs);
                else handleShortPress(KEY_VOL_DN, nowMs);
                break;
            case "nav_prev":
                if (state.armedAction != LcdState.ARMED_NONE) cancelArmed(nowMs);
                else handleShortPress(KEY_VOL_UP, nowMs);
                break;
            case "confirm":
                if (state.armedAction != LcdState.ARMED_NONE) return;
                resetHold();
                handleHoldAction(nowMs);
                break;
            case "nav_home":
                dismissActiveModes(nowMs);
                state.pageIndex = LcdState.PAGE_SIGNAL;
                state.page5Cursor = LcdState.OPS_MODEM_RESET;
                break;
            case "cycle_wifi_qr":
                if (isOffline()) return;
                dismissActiveModes(nowMs);
                state.pageIndex = 1;
                cycleWifiMode();
                break;
            case "toggle_signal_finder":
                if (isOffline()) return;
                boolean wasActive = isFinderActive();
                dismissActiveModes(nowMs);
                if (wasActive) setFeedback("FINDER OFF", nowMs);
                else startFinder(nowMs);
                break;
            case "screen_sleep":
                onScreenOff();
                break;
            default:
                break;
        }
    }

    public boolean tick(long nowMs) {
        boolean dirty = false;
        if (pressedKey != 0) {
            float next = Math.min(1.0f, Math.max(0.0f, (nowMs - pressDownMs) / (float) HOLD_THRESHOLD_MS));
            if (Math.abs(next - state.holdProgress) >= 0.02f || (next >= 1.0f && state.holdProgress < 1.0f)) {
                state.holdProgress = next;
                dirty = true;
            }
        }
        if (pendingSingleTapAtMs > 0L && pressedKey == 0 && nowMs >= pendingSingleTapAtMs) {
            pendingSingleTapAtMs = 0L;
            handleShortPress(KEY_VOL_DN, nowMs);
            dirty = true;
        }
        if (state.armedAction != LcdState.ARMED_NONE) {
            long rem = armedFireAtMs - nowMs;
            if (rem <= 0L) {
                int op = state.armedAction;
                state.armedAction = LcdState.ARMED_NONE;
                state.armedCountdownS = 0;
                if (op == LcdState.ARMED_MODEM_RESET) {
                    setFeedback("MODEM RESETTING", nowMs);
                    actions.executeModemReset();
                } else if (op == LcdState.ARMED_REBOOT) {
                    setFeedback("REBOOTING...", nowMs);
                    actions.executeReboot();
                }
                dirty = true;
            } else {
                int nextSec = (int) ((rem + 999L) / 1000L);
                if (nextSec != state.armedCountdownS) {
                    state.armedCountdownS = nextSec;
                    dirty = true;
                }
            }
        }
        if (lastOneSecTickMs == 0L) {
            lastOneSecTickMs = nowMs;
        } else if (nowMs - lastOneSecTickMs >= 1000L) {
            int elapsedS = (int) ((nowMs - lastOneSecTickMs) / 1000L);
            lastOneSecTickMs += elapsedS * 1000L;
            if (state.otpOverlayActive) {
                state.otpRemainingS -= elapsedS;
                if (state.otpRemainingS <= 0) {
                    state.otpOverlayActive = false;
                    state.otpRemainingS = 0;
                }
                dirty = true;
            }
            if (state.pageIndex == 1 && state.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL) {
                state.pskRevealRemainingS -= elapsedS;
                if (state.pskRevealRemainingS <= 0) {
                    state.wifiQrMode = LcdState.WIFI_MODE_JOIN_QR;
                    state.pskRevealRemainingS = 0;
                }
                dirty = true;
            }
            if (isFinderActive()) {
                if (state.signalFinder.tickElapsedSeconds(elapsedS)) {
                    setFeedback("FINDER DONE", nowMs);
                    actions.stopSignalFinder();
                }
                dirty = true;
            }
            if (state.topUpActive && state.topUpRemainingS > 0L) {
                state.topUpRemainingS = Math.max(0L, state.topUpRemainingS - elapsedS);
                if (state.pageIndex == LcdState.PAGE_POWER) dirty = true;
            }
        }
        if (!state.actionFeedback.isEmpty() && feedbackClearAtMs > 0L && nowMs >= feedbackClearAtMs) {
            state.actionFeedback = "";
            feedbackClearAtMs = 0L;
            dirty = true;
        }
        return dirty;
    }

    public void onScreenOff() {
        resetHold();
        ignoreNextUpKey = 0;
        pendingSingleTapAtMs = 0L;
        if (state.armedAction != LcdState.ARMED_NONE) {
            state.armedAction = LcdState.ARMED_NONE;
            state.armedCountdownS = 0;
        }
        if (state.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL) {
            state.wifiQrMode = LcdState.WIFI_MODE_JOIN_QR;
            state.pskRevealRemainingS = 0;
        }
        if (isFinderActive()) {
            state.signalFinder.stop();
            actions.stopSignalFinder();
        }
    }

    private void handleShortPress(int ktecode, long nowMs) {
        if (state.otpOverlayActive) {
            state.otpOverlayActive = false;
            state.otpRemainingS = 0;
            setFeedback("OTP DISMISSED", nowMs);
            return;
        }
        if (isOffline()) return;
        if (isFinderActive()) {
            state.signalFinder.stop();
            setFeedback("FINDER OFF", nowMs);
            actions.stopSignalFinder();
            return;
        }
        if (ktecode == KEY_VOL_DN) {
            if (state.pageIndex == LcdState.PAGE_SYSTEM) {
                if (state.page5Cursor + 1 < state.page5OpsCount()) {
                    state.page5Cursor++;
                } else {
                    state.pageIndex = LcdState.PAGE_SIGNAL;
                    state.page5Cursor = LcdState.OPS_MODEM_RESET;
                }
            } else if (state.pageIndex < LcdState.PAGE_COUNT - 1) {
                state.pageIndex++;
            } else {
                state.pageIndex = 0;
                state.page5Cursor = LcdState.OPS_MODEM_RESET;
            }
        } else {
            if (state.pageIndex == LcdState.PAGE_SYSTEM && state.page5Cursor > 0) {
                state.page5Cursor--;
            } else {
                state.pageIndex = (state.pageIndex + LcdState.PAGE_COUNT - 1) % LcdState.PAGE_COUNT;
                state.page5Cursor = LcdState.OPS_MODEM_RESET;
            }
        }
    }

    private void handleHoldAction(long nowMs) {
        if (state.otpOverlayActive) {
            state.otpOverlayActive = false;
            state.otpRemainingS = 0;
            return;
        }
        if (isOffline()) {
            setFeedback("RETRYING...", nowMs);
            actions.retryConnect();
            return;
        }
        if (isFinderActive()) {
            state.signalFinder.resetPeak(LcdState.SIGNAL_FINDER_DURATION_S, state.rsrp, state.sinr);
            lastOneSecTickMs = nowMs;
            setFeedback("PEAK RESET", nowMs);
            actions.startSignalFinder(LcdState.SIGNAL_FINDER_DURATION_S);
            return;
        }
        switch (state.pageIndex) {
            case 0: startFinder(nowMs); break;
            case 1: cycleWifiMode(); break;
            case 2: executePage3PowerCycle(nowMs); break;
            case 3:
                setFeedback(state.tailscaleConnected ? "TS STOPPING" : "TS STARTING", nowMs);
                actions.toggleTailscale(!state.tailscaleConnected);
                break;
            case 4: executePage5Op(nowMs); break;
            default: break;
        }
    }

    public static String nextPage3CycleTarget(LcdState state) {
        if (state == null || state.topUpActive) return "desk_50";
        String preset = state.getEffectiveDeskPreset();
        if ("desk_50".equals(preset)) return "desk_60";
        if ("desk_60".equals(preset)) return "daily_80";
        if ("daily_80".equals(preset)) return "top_up";
        return "desk_50";
    }

    private void executePage3PowerCycle(long nowMs) {
        String target = nextPage3CycleTarget(state);
        if ("top_up".equals(target)) {
            setFeedback("TOP-UP 100%", nowMs);
            actions.setTopUpEnabled(true);
            return;
        }
        setFeedback("desk_50".equals(target) ? "DESK 50%" : ("desk_60".equals(target) ? "DESK 60%" : "CAP 80%"), nowMs);
        actions.setDeskChargePreset(target);
    }

    private void executePage5Op(long nowMs) {
        switch (state.page5OpAt(state.page5Cursor)) {
            case LcdState.OPS_MODEM_RESET:
                armOp(LcdState.ARMED_MODEM_RESET, nowMs);
                break;
            case LcdState.OPS_CLEAR_RF:
                setFeedback("RF LOCKS CLEARED", nowMs);
                actions.clearRfLocks();
                break;
            case LcdState.OPS_SWITCH_SIM:
                int nextSlot = (state.simSlot == 0) ? 1 : 0;
                setFeedback(nextSlot == 0 ? "SIM -> S1" : "SIM -> eSIM", nowMs);
                actions.switchSimSlot(nextSlot);
                break;
            case LcdState.OPS_REBOOT:
                armOp(LcdState.ARMED_REBOOT, nowMs);
                break;
            case LcdState.OPS_NEXT_PAGE:
                state.pageIndex = LcdState.PAGE_SIGNAL;
                state.page5Cursor = LcdState.OPS_MODEM_RESET;
                break;
            default:
                break;
        }
    }

    private void armOp(int op, long nowMs) {
        state.armedAction = op;
        state.armedCountdownS = (int) ((ARMED_COUNTDOWN_MS + 999L) / 1000L);
        armedFireAtMs = nowMs + ARMED_COUNTDOWN_MS;
    }

    private void startFinder(long nowMs) {
        if (state.signalFinder == null) state.signalFinder = new SignalFinderState();
        state.signalFinder.start(LcdState.SIGNAL_FINDER_DURATION_S, state.rsrp, state.sinr);
        lastOneSecTickMs = nowMs;
        setFeedback("FINDER " + LcdState.SIGNAL_FINDER_DURATION_S + "s", nowMs);
        actions.startSignalFinder(LcdState.SIGNAL_FINDER_DURATION_S);
    }

    private void cycleWifiMode() {
        state.wifiQrMode = (state.wifiQrMode + 1) % 3;
        state.pskRevealRemainingS = (state.wifiQrMode == LcdState.WIFI_MODE_PSK_REVEAL) ? PSK_TIMEOUT_S : 0;
    }

    private void dismissActiveModes(long nowMs) {
        if (state.armedAction != LcdState.ARMED_NONE) cancelArmed(nowMs);
        state.otpOverlayActive = false;
        state.otpRemainingS = 0;
        if (isFinderActive()) {
            state.signalFinder.stop();
            actions.stopSignalFinder();
        }
    }

    private boolean isOffline() {
        return state.linkState == LcdState.LINK_OFFLINE || state.linkState == LcdState.LINK_RESTARTING;
    }

    private boolean isFinderActive() {
        return state.signalFinder != null && state.signalFinder.active;
    }

    private boolean canDeferSingleTap() {
        return !state.otpOverlayActive && !isOffline() && !isFinderActive();
    }

    private void cancelArmed(long nowMs) {
        state.armedAction = LcdState.ARMED_NONE;
        state.armedCountdownS = 0;
        setFeedback("ABORTED", nowMs);
    }

    private void resetHold() {
        pressedKey = 0;
        state.holdActive = false;
        state.holdProgress = 0.0f;
    }

    private void setFeedback(String msg, long nowMs) {
        state.actionFeedback = msg;
        feedbackClearAtMs = nowMs + 2500L;
    }
}
