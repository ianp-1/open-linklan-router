package android.util;

/**
 * Minimal JVM test stub for android.util.Log so LcdClient compiles and runs off-device.
 */
public final class Log {
    private Log() {}

    public static int v(String tag, String msg) { return 0; }
    public static int d(String tag, String msg) { return 0; }
    public static int i(String tag, String msg) { return 0; }
    public static int w(String tag, String msg) { return log("W", tag, msg, null); }
    public static int w(String tag, String msg, Throwable tr) { return log("W", tag, msg, tr); }
    public static int e(String tag, String msg) { return log("E", tag, msg, null); }
    public static int e(String tag, String msg, Throwable tr) { return log("E", tag, msg, tr); }

    private static int log(String level, String tag, String msg, Throwable tr) {
        System.err.println(level + "/" + tag + ": " + msg);
        if (tr != null) {
            tr.printStackTrace(System.err);
        }
        return 0;
    }
}
