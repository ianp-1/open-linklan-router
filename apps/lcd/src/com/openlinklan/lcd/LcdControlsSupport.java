package com.openlinklan.lcd;

/**
 * Hardware controls remapping: ControlsState/ControlsEvent parsing,
 * two-button footer hints, and unified Page 5 Quick Ops rendering.
 */
public final class LcdControlsSupport {
    private static final String[] PRESETS = {"stock", "two_button_nav", "field_shortcuts", "custom"};

    private LcdControlsSupport() {}

    public static final class ControlsEventData {
        public final String kind, command, trigger, action, feedback, preset;
        public final boolean interceptPowerButton;

        public ControlsEventData(
                String kind, String command, String trigger, String action,
                String feedback, String preset, boolean interceptPowerButton) {
            this.kind = kind; this.command = command; this.trigger = trigger; this.action = action;
            this.feedback = feedback; this.preset = preset; this.interceptPowerButton = interceptPowerButton;
        }
    }

    public static ControlsEventData parseControlsEvent(String eventName, String jsonData) {
        if (jsonData == null || jsonData.isEmpty()) return null;
        ControlsEventData[] out = new ControlsEventData[1];
        return SseParser.dispatchSseFrame(null, eventName, jsonData, null, out) == SseParser.SSE_CONTROLS ? out[0] : null;
    }

    static ControlsEventData readControlsEventObj(JsonScan sc) {
        String kind = "", command = null, trigger = null, action = null, feedback = null, preset = "stock";
        boolean interceptPower = false;
        sc.openObj();
        while (sc.nextScalar()) {
            if (sc.key("kind")) kind = sc.str("");
            else if (sc.key("command")) command = sc.nullStr(null);
            else if (sc.key("trigger")) trigger = sc.nullStr(null);
            else if (sc.key("action")) action = sc.nullStr(null);
            else if (sc.key("feedback")) feedback = sc.nullStr(null);
            else if (sc.key("preset")) preset = sc.enumVal("stock", PRESETS);
            else if (sc.key("intercept_power_button")) interceptPower = sc.b(false);
        }
        return new ControlsEventData(kind, command, trigger, action, feedback, preset, interceptPower);
    }

    public static void applyControlsJson(String json, LcdState state) {
        SseParser.tryApplyEndpoint(SseParser.EP_CONTROLS, json, state);
    }

    static void readControlsObj(JsonScan sc, LcdState state) {
        String sideDouble = null;
        sc.openObj();
        while (sc.nextKey()) {
            if (sc.key("timing") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) {
                    if (sc.key("double_tap_ms") && sc.isNum()) state.controlsDoubleTapMs = clampDoubleTapMs(sc.i(state.controlsDoubleTapMs));
                }
            } else if (sc.key("runtime") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) if (sc.key("grab_active") && sc.isBool()) state.controlsGrabActive = sc.boolVal;
            } else if (sc.key("bindings") && sc.peekType() == JsonScan.T_OBJ) {
                sc.openObj();
                while (sc.nextScalar()) if (sc.key("side_double")) sideDouble = sc.str(null);
            } else {
                sc.readScalarOrSkip();
                if (sc.key("preset")) state.controlsPreset = sc.enumVal(state.controlsPreset, PRESETS);
                else if (sc.key("intercept_power_button") && sc.isBool()) state.controlsTwoButton = sc.boolVal;
            }
        }
        state.stockDoubleTapBack = !state.controlsTwoButton && !state.controlsGrabActive && "nav_prev".equals(sideDouble);
        clampPage5Cursor(state);
    }

    public static void clampPage5Cursor(LcdState state) {
        if (state != null && (state.page5Cursor < 0 || state.page5Cursor >= state.page5OpsCount())) {
            state.page5Cursor = LcdState.OPS_MODEM_RESET;
        }
    }

    public static String normalizePreset(String raw, String fallback) { return JsonScan.normalizeEnum(raw, fallback, PRESETS); }
    public static int clampDoubleTapMs(int ms) { return Math.max(180, Math.min(600, ms)); }
    public static String twoButtonSignalFinderHint() { return "UP/DN: EXIT | BOTH: RST"; }

    public static String twoButtonFooterHint(LcdState s, boolean pagesActive) {
        if (!pagesActive) return "BOTH: RETRY :" + s.getApiPort();
        switch (s.pageIndex) {
            case 0: return "UP/DN | BOTH: FINDER";
            case 1: return "UP/DN | BOTH: QR/PSK";
            case 2: return "UP/DN | BOTH: " + LcdRenderer.page3CycleShortLabel(s);
            case 3: return "UP/DN | BOTH: TS";
            default: return "UP/DN | BOTH: RUN OP";
        }
    }

    static void drawPageSystemOps(PixelSurface g, LcdState s, boolean twoButton) {
        int count = twoButton ? LcdState.TWO_BUTTON_OPS.length : LcdState.OPS_COUNT;
        int cursor = (s.page5Cursor >= 0 && s.page5Cursor < count) ? s.page5Cursor : 0;
        int startY = twoButton ? 134 : 136, step = twoButton ? 40 : 52, cardH = twoButton ? 36 : 44;
        int barOff = twoButton ? 7 : 9, barH = twoButton ? 22 : 26, textOff = twoButton ? 22 : 26, pillOff = twoButton ? 9 : 13;
        for (int i = 0; i < count; i++) {
            int op = twoButton ? LcdState.TWO_BUTTON_OPS[i] : i;
            int ry = startY + i * step;
            boolean sel = (i == cursor);
            boolean destructive = (op == LcdState.OPS_MODEM_RESET || op == LcdState.OPS_REBOOT);
            g.fillRoundRect(8, ry, 224, cardH, 8, sel ? LcdRenderer.COBALT_BG : LcdRenderer.SURFACE);
            g.strokeRect(8, ry, 224, cardH, sel ? 2 : 1, sel ? LcdRenderer.COBALT : LcdRenderer.BORDER);
            if (sel) g.fillRoundRect(12, ry + barOff, 3, barH, 1, destructive ? LcdRenderer.AMBER : LcdRenderer.COBALT);
            g.drawText(opLabel(op), 22, ry + textOff, 12,
                    destructive && sel ? LcdRenderer.AMBER : LcdRenderer.INK, sel, false, PixelSurface.ALIGN_LEFT);
            if (destructive && sel) {
                int w = twoButton ? Math.max(36, g.measureText("ARM", 9, true, false) + 12) : 38;
                LcdRenderer.drawPill(g, twoButton ? 224 - w : 184, ry + pillOff, w, 18, "ARM", LcdRenderer.AMBER_BG, LcdRenderer.AMBER);
            } else if (op == LcdState.OPS_CLEAR_RF && sel) {
                int w = Math.max(36, g.measureText("RUN", 9, true, false) + 12);
                LcdRenderer.drawPill(g, 224 - w, ry + pillOff, w, 18, "RUN", LcdRenderer.SURFACE_ALT, LcdRenderer.COBALT_TEXT);
            } else if (op == LcdState.OPS_SWITCH_SIM) {
                g.drawText(s.simSlot == 0 ? "-> eSIM" : "-> S1", 222, ry + textOff, 10,
                        sel ? LcdRenderer.COBALT_TEXT : LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_RIGHT);
            } else if (op == LcdState.OPS_NEXT_PAGE) {
                g.drawText("HOME >", 222, ry + textOff, 10,
                        sel ? LcdRenderer.COBALT_TEXT : LcdRenderer.MUTED, true, false, PixelSurface.ALIGN_RIGHT);
            }
        }
    }

    private static String opLabel(int op) {
        switch (op) {
            case LcdState.OPS_MODEM_RESET: return "Modem Reset";
            case LcdState.OPS_CLEAR_RF: return "Clear RF Locks";
            case LcdState.OPS_SWITCH_SIM: return "Switch SIM";
            case LcdState.OPS_REBOOT: return "Reboot Device";
            default: return "Next Page";
        }
    }
}
