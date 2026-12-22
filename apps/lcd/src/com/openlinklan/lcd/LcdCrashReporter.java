package com.openlinklan.lcd;

/**
 * Pure Java 8 crash formatter and synchronous CrashStore handoff (no Android SDK imports).
 */
final class LcdCrashReporter {
    static final int MAX_CRASH_CHARS = 1800;
    private static final int MAX_MSG_CHARS = 400;
    private static final int MAX_CAUSE_MSG_CHARS = 200;
    private static final int MAX_STACK_FRAMES = 8;

    interface CrashStore {
        String load();
        void save(String summary);
        void clear();
    }

    private LcdCrashReporter() {}

    static String formatCrash(Thread t, Throwable err) {
        String threadName = (t != null && t.getName() != null && !t.getName().isEmpty()) ? t.getName() : "unknown";
        String errClass = (err != null) ? err.getClass().getName() : "Throwable";
        String msg = (err != null) ? redactAndCap(err.getMessage(), MAX_MSG_CHARS) : "";
        StringBuilder sb = new StringBuilder(512);
        sb.append("crash thread=").append(threadName).append(' ').append(errClass);
        if (!msg.isEmpty()) sb.append(": ").append(msg);
        if (err != null) {
            StackTraceElement[] frames = err.getStackTrace();
            for (int i = 0, limit = Math.min(frames.length, MAX_STACK_FRAMES); i < limit; i++) {
                sb.append("\n  at ").append(frames[i]);
            }
            Throwable cause = err.getCause();
            if (cause != null && cause != err) {
                sb.append("\n  caused by: ").append(cause.getClass().getName());
                String causeMsg = redactAndCap(cause.getMessage(), MAX_CAUSE_MSG_CHARS);
                if (!causeMsg.isEmpty()) sb.append(": ").append(causeMsg);
            }
        }
        String redacted = LcdTelemetry.redact(sb.toString());
        return redacted.length() > MAX_CRASH_CHARS ? redacted.substring(0, MAX_CRASH_CHARS) : redacted;
    }

    private static String redactAndCap(String raw, int maxChars) {
        if (raw == null || raw.isEmpty()) return "";
        String redacted = LcdTelemetry.redact(raw);
        return redacted.length() > maxChars ? redacted.substring(0, maxChars) : redacted;
    }

    static void recordAndPersist(CrashStore store, LcdTelemetry telemetry, Thread t, Throwable err) {
        String summary = formatCrash(t, err);
        if (store != null) {
            try { store.save(summary); } catch (Throwable ignored) {}
        }
        if (telemetry != null) {
            try {
                telemetry.recordLog("error", summary, "log.source", "crash", null, null);
                telemetry.flushSync();
            } catch (Throwable ignored) {}
        }
    }

    static void shipPendingCrash(CrashStore store, LcdTelemetry telemetry) {
        if (store == null || telemetry == null) return;
        try {
            String pending = store.load();
            if (pending == null || pending.trim().isEmpty()) return;
            telemetry.recordLog("error", "Previous crash: " + pending, "log.source", "crash", null, null);
            store.clear();
        } catch (Throwable ignored) {}
    }
}
