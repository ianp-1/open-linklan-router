package com.openlinklan.lcd;

import android.app.Activity;
import android.app.ActivityManager;
import android.content.BroadcastReceiver;
import android.content.ComponentCallbacks2;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.graphics.Canvas;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

import java.io.File;
import java.lang.reflect.Method;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Full-screen [0,0][240,320] HOME launcher bypassing the 20px top DisplayCutout/StatusBar,
 * driven by cn.kte.mifi.CUSTOM_KEY_PRESS (24/25) with 0% SSE polling while screen is off.
 */
public final class LcdActivity extends Activity implements LcdClient.Listener, KeyStateMachine.Actions {
    private static final String TAG = "LinklanLcd";
    private static final String ACTION_CUSTOM_KEY_PRESS = "cn.kte.mifi.CUSTOM_KEY_PRESS";
    private static final String PREFS_NAME = "lcd_prefs";
    private static final String PREF_LAST_CRASH = "last_crash";
    private static final int IMMERSIVE_FLAGS_0X1706 = 0x1706;
    private static final long FAST_TICK_MS = 50L;
    private static final long IDLE_TICK_MS = 250L;
    private static final Object CRASH_LOCK = new Object();
    private static boolean crashHandlerInstalled = false;
    private static volatile LcdCrashReporter.CrashStore activeCrashStore;
    private static volatile LcdTelemetry activeTelemetry;
    private static volatile Method cachedWakeUp3;
    private static volatile Method cachedWakeUp1;
    private static volatile Method cachedUserActivity3;
    private static volatile Method cachedUserActivity2;

    private final LcdState state = new LcdState();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ActivityManager.MemoryInfo memInfo = new ActivityManager.MemoryInfo();
    private final AtomicBoolean invalidatePending = new AtomicBoolean(false);
    private KeyStateMachine keyMachine;
    private LcdClient client;
    private PowerManager powerManager;
    private ActivityManager activityManager;
    private long lastFreeRamRefreshMs = 0L;
    private boolean hasFreeRamRefresh = false;
    private long lastPowerPageRefreshMs = 0L;
    private boolean hasPowerPageRefresh = false;
    private long lastTier3RefreshMs = 0L;
    private boolean hasTier3Refresh = false;
    private int lastTier3RefreshPage = -1;
    private long lastSignalFinderDiagMs = 0L;
    private boolean hasSignalFinderDiag = false;
    private int lastLoggedPageIndex = -1;
    private LcdView lcdView;
    private boolean receiversRegistered = false;

    private final Runnable tickRunnable = this::onTick;
    private final Runnable invalidateRunnable = () -> {
        invalidatePending.set(false);
        if (lcdView != null) lcdView.invalidate();
    };
    private final BroadcastReceiver systemReceiver = new SystemKeyReceiver(this);

    private static final class SystemKeyReceiver extends BroadcastReceiver {
        private final LcdActivity activity;
        SystemKeyReceiver(LcdActivity activity) { this.activity = activity; }
        @Override public void onReceive(Context context, Intent intent) { activity.handleBroadcast(intent); }
    }

    private static final class PrefsOtpStore implements LcdClient.OtpStore {
        private final SharedPreferences prefs;
        PrefsOtpStore(SharedPreferences prefs) { this.prefs = prefs; }
        @Override public boolean isEnabled() { return prefs.getBoolean(LcdClient.PREF_OTP_OVERLAY_ENABLED, true); }
        @Override public void setEnabled(boolean enabled) { prefs.edit().putBoolean(LcdClient.PREF_OTP_OVERLAY_ENABLED, enabled).apply(); }
    }

    private static final class PrefsCrashStore implements LcdCrashReporter.CrashStore {
        private final SharedPreferences prefs;
        PrefsCrashStore(SharedPreferences prefs) { this.prefs = prefs; }
        @Override public String load() { return prefs.getString(PREF_LAST_CRASH, null); }
        @Override public void save(String summary) { prefs.edit().putString(PREF_LAST_CRASH, summary).commit(); }
        @Override public void clear() { prefs.edit().remove(PREF_LAST_CRASH).commit(); }
    }

    void onTick() {
        boolean dirty = false, triggerSfDiag = false, triggerPower = false, triggerTier3 = false, fast = false;
        int pageIndex;
        try {
            long nowMs = SystemClock.uptimeMillis();
            synchronized (state) {
                dirty = keyMachine.tick(nowMs);
                fast = keyMachine.needsFastTick();
                if (LcdState.shouldRefreshFreeRam(state.pageIndex, nowMs, lastFreeRamRefreshMs, hasFreeRamRefresh)
                        && updateFreeRamLocked(nowMs)) {
                    dirty = true;
                }
                boolean sfActive = state.signalFinder != null && state.signalFinder.active;
                if (LcdState.shouldRefreshSignalFinderDiag(sfActive, nowMs, lastSignalFinderDiagMs, hasSignalFinderDiag)) {
                    lastSignalFinderDiagMs = nowMs;
                    hasSignalFinderDiag = true;
                    triggerSfDiag = true;
                } else if (!sfActive) {
                    hasSignalFinderDiag = false;
                }
                boolean online = !sfActive && state.linkState != LcdState.LINK_OFFLINE && state.linkState != LcdState.LINK_RESTARTING;
                if (online && state.pageIndex == LcdState.PAGE_POWER) {
                    if (LcdState.shouldRefreshPowerPage(state.pageIndex, nowMs, lastPowerPageRefreshMs, hasPowerPageRefresh)) {
                        lastPowerPageRefreshMs = nowMs;
                        hasPowerPageRefresh = true;
                        triggerPower = true;
                    }
                } else {
                    hasPowerPageRefresh = false;
                }
                boolean tier3View = online && (state.pageIndex == LcdState.PAGE_NETWORK
                        || state.pageIndex == LcdState.PAGE_SIGNAL);
                if (tier3View) {
                    if (lastTier3RefreshPage != state.pageIndex) {
                        lastTier3RefreshPage = state.pageIndex;
                        hasTier3Refresh = (state.pageIndex == LcdState.PAGE_SIGNAL);
                        if (hasTier3Refresh) lastTier3RefreshMs = nowMs;
                    }
                    if (LcdState.shouldRefreshTier3View(state.pageIndex, nowMs, lastTier3RefreshMs, hasTier3Refresh)) {
                        lastTier3RefreshMs = nowMs;
                        hasTier3Refresh = true;
                        triggerTier3 = true;
                    }
                } else {
                    hasTier3Refresh = false;
                    lastTier3RefreshPage = -1;
                }
                pageIndex = state.pageIndex;
            }
            if (client != null) {
                if (triggerSfDiag) client.fetchRfDiagnosticsAsync();
                if (triggerPower) client.fetchPowerTelemetryAsync();
                if (triggerTier3) client.fetchTier3TelemetryAsync();
            }
            logPageChangeIfNeeded(pageIndex);
            if (dirty && lcdView != null) lcdView.invalidate();
        } catch (Throwable t) {
            if (client != null) {
                client.recordLog("error", "tick failed: " + t.getClass().getSimpleName()
                        + (t.getMessage() != null ? ": " + t.getMessage() : ""), "render");
            }
        } finally {
            try {
                if (isInteractiveNow()) {
                    mainHandler.postDelayed(tickRunnable, fast ? FAST_TICK_MS : IDLE_TICK_MS);
                }
            } catch (Throwable ignored) {}
        }
    }

    void handleBroadcast(Intent intent) {
        if (intent == null || intent.getAction() == null) return;
        String action = intent.getAction();
        if (ACTION_CUSTOM_KEY_PRESS.equals(action)) {
            int ktecode = intent.getIntExtra("ktecode", -1);
            String status = intent.getStringExtra("status");
            boolean interactive = intent.getBooleanExtra("interactive", isInteractiveNow());
            if (interactive && (ktecode == KeyStateMachine.KEY_VOL_UP || ktecode == KeyStateMachine.KEY_VOL_DN)) {
                notifyUserActivity();
            }
            int pageIndex;
            boolean needsFast;
            synchronized (state) {
                keyMachine.onCustomKey(ktecode, status, interactive, SystemClock.uptimeMillis());
                pageIndex = state.pageIndex;
                needsFast = keyMachine.needsFastTick();
            }
            if (needsFast && isInteractiveNow()) {
                mainHandler.removeCallbacks(tickRunnable);
                mainHandler.postDelayed(tickRunnable, FAST_TICK_MS);
            }
            logPageChangeIfNeeded(pageIndex);
            if (lcdView != null) lcdView.invalidate();
        } else if (Intent.ACTION_SCREEN_OFF.equals(action)) {
            synchronized (state) { keyMachine.onScreenOff(); }
            logLifecycle("debug", "screen off");
            stopInteractiveLoops();
            releaseRenderCaches();
        } else if (Intent.ACTION_SCREEN_ON.equals(action)) {
            logLifecycle("info", "screen on");
            startInteractiveLoops();
            if (lcdView != null) lcdView.invalidate();
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        applyImmersiveCutout(getWindow());
        powerManager = (PowerManager) getSystemService(Context.POWER_SERVICE);
        activityManager = (ActivityManager) getSystemService(Context.ACTIVITY_SERVICE);
        SharedPreferences prefs = createDeviceProtectedStorageContext().getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        LcdClient.OtpStore otpStore = new PrefsOtpStore(prefs);
        synchronized (state) {
            state.otpOverlayEnabled = otpStore.isEnabled();
            updateFreeRamLocked(SystemClock.uptimeMillis());
            lastLoggedPageIndex = state.pageIndex;
        }
        keyMachine = new KeyStateMachine(state, this);
        client = new LcdClient(state, otpStore, this, LcdClient.DEFAULT_BASE_URL,
                new File(LcdClient.DEFAULT_DATA_DIR), resolveAppVersion());
        LcdCrashReporter.CrashStore crashStore = new PrefsCrashStore(prefs);
        LcdCrashReporter.shipPendingCrash(crashStore, client.telemetry);
        installCrashHandler(crashStore, client.telemetry);
        logLifecycle("info", "LCD activity created");
        lcdView = new LcdView(this, state, client);
        setContentView(lcdView);
        if (!receiversRegistered) {
            IntentFilter filter = new IntentFilter();
            filter.addAction(ACTION_CUSTOM_KEY_PRESS);
            filter.addAction(Intent.ACTION_SCREEN_OFF);
            filter.addAction(Intent.ACTION_SCREEN_ON);
            registerReceiver(systemReceiver, filter);
            receiversRegistered = true;
        }
    }

    @Override
    protected void onStart() {
        super.onStart();
        if (isInteractiveNow() && lcdView != null) lcdView.invalidate();
    }

    @Override
    protected void onResume() {
        super.onResume();
        applyImmersiveCutout(getWindow());
        logLifecycle("debug", "LCD activity resumed");
        if (isInteractiveNow()) {
            startInteractiveLoops();
            if (lcdView != null) lcdView.invalidate();
        } else {
            stopInteractiveLoops();
            releaseRenderCaches();
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        logLifecycle("debug", "LCD activity paused");
        stopInteractiveLoops();
    }

    @Override
    protected void onStop() {
        stopInteractiveLoops();
        releaseRenderCaches();
        logLifecycle("debug", "LCD activity stopped; caches released");
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        logLifecycle("info", "LCD activity destroyed");
        stopInteractiveLoops();
        releaseRenderCaches();
        if (client != null) {
            Thread flush = new Thread(client.telemetry::flushSync, "linklan-lcd-destroy-flush");
            flush.setDaemon(true);
            flush.start();
            try { flush.join(500L); } catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
        }
        if (receiversRegistered) {
            try { unregisterReceiver(systemReceiver); } catch (Throwable ignored) {}
            receiversRegistered = false;
        }
        super.onDestroy();
    }

    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) releaseRenderCaches();
        if (level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW
                || level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL
                || level == ComponentCallbacks2.TRIM_MEMORY_COMPLETE) {
            logMemoryWarning("trim memory level=" + level);
        }
    }

    @Override
    public void onLowMemory() {
        super.onLowMemory();
        releaseRenderCaches();
        logMemoryWarning("low memory");
    }

    private void logMemoryWarning(String prefix) {
        if (client == null) return;
        long freeMb;
        synchronized (state) {
            updateFreeRamLocked(SystemClock.uptimeMillis());
            freeMb = state.freeRamMb;
        }
        client.recordLog("warn", prefix + " free_ram_mb=" + freeMb, "memory");
    }

    private void releaseRenderCaches() {
        QrMatrix.clearCache();
        if (lcdView != null) lcdView.releaseRenderBuffers();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) applyImmersiveCutout(getWindow());
    }

    @Override
    public void onStateUpdated() {
        if (invalidatePending.compareAndSet(false, true)) {
            mainHandler.post(invalidateRunnable);
        }
    }

    @Override
    public void onControlsEvent(String kind, String command, String feedback, String preset, boolean interceptPower) {
        mainHandler.post(() -> {
            if ("lcd_command".equals(kind) && !"screen_sleep".equals(command)) notifyUserActivity();
            int pageIndex;
            synchronized (state) {
                keyMachine.onControlCommand(kind, command, feedback, preset, interceptPower, SystemClock.uptimeMillis());
                pageIndex = state.pageIndex;
            }
            logPageChangeIfNeeded(pageIndex);
            if (lcdView != null) lcdView.invalidate();
        });
    }

    @Override
    public void wakeDisplay() {
        if (powerManager == null) return;
        long now = SystemClock.uptimeMillis();
        try {
            Method m = cachedWakeUp3;
            if (m == null) {
                m = PowerManager.class.getMethod("wakeUp", long.class, int.class, String.class);
                cachedWakeUp3 = m;
            }
            m.invoke(powerManager, now, 6 /* WAKE_REASON_WAKE_KEY */, "com.openlinklan.lcd:key");
            return;
        } catch (Throwable ignored) {
            logLifecycle("warn", "PowerManager.wakeUp 3-arg failed, trying 1-arg fallback");
        }
        try {
            Method m = cachedWakeUp1;
            if (m == null) {
                m = PowerManager.class.getMethod("wakeUp", long.class);
                cachedWakeUp1 = m;
            }
            m.invoke(powerManager, now);
        } catch (Throwable t) {
            Log.w(TAG, "PowerManager.wakeUp reflection failed", t);
            logLifecycle("warn", "PowerManager.wakeUp reflection failed: " + t.getMessage());
        }
    }

    private void notifyUserActivity() {
        if (powerManager == null) return;
        long now = SystemClock.uptimeMillis();
        try {
            Method m = cachedUserActivity3;
            if (m == null) {
                m = PowerManager.class.getMethod("userActivity", long.class, int.class, int.class);
                cachedUserActivity3 = m;
            }
            m.invoke(powerManager, now, 1 /* USER_ACTIVITY_EVENT_BUTTON */, 0);
            return;
        } catch (Throwable ignored) {}
        try {
            Method m = cachedUserActivity2;
            if (m == null) {
                m = PowerManager.class.getMethod("userActivity", long.class, boolean.class);
                cachedUserActivity2 = m;
            }
            m.invoke(powerManager, now, false);
        } catch (Throwable t) {
            Log.w(TAG, "PowerManager.userActivity reflection failed", t);
            logLifecycle("warn", "PowerManager.userActivity reflection failed: " + t.getMessage());
        }
    }

    @Override public void refreshTelemetry() { client.refreshAllAsync(); }
    @Override public void toggleSmartCharging(boolean v) { logAct("toggleSmartCharging=" + v); client.putSmartChargingAsync(v); }
    @Override public void setDeskChargePreset(String p) { logAct("setDeskChargePreset=" + p); client.putDeskPresetAsync(p); }
    @Override public void setTopUpEnabled(boolean v) { client.recordLog("info", "button action: top-up " + v, "action"); client.postPowerTopUpAsync(v); }
    @Override public void cycleThermalProfile(String p) { logAct("cycleThermalProfile=" + p); client.putThermalGovernorProfileAsync(p); }
    @Override public void toggleTailscale(boolean v) { logAct("toggleTailscale=" + v); client.toggleTailscaleAsync(v); }
    @Override public void executeModemReset() { logAct("executeModemReset"); client.postModemResetAsync(); }
    @Override public void executeReboot() { logAct("executeReboot"); client.postSystemRebootAsync(); }
    @Override public void clearRfLocks() { logAct("clearRfLocks"); client.clearRfLocksAsync(); }
    @Override public void switchSimSlot(int slot) { logAct("switchSimSlot=" + slot); client.putSimSlotAsync(slot); }

    @Override
    public void retryConnect() {
        logAct("retryConnect");
        client.stopSse();
        if (isInteractiveNow()) client.startSse();
        else client.refreshAllAsync();
    }

    @Override
    public void startSignalFinder(int durationS) {
        logAct("startSignalFinder duration_s=" + durationS);
        synchronized (state) {
            lastSignalFinderDiagMs = SystemClock.uptimeMillis();
            hasSignalFinderDiag = true;
        }
        client.postSignalFinderAsync(true, durationS);
    }

    @Override
    public void stopSignalFinder() {
        logAct("stopSignalFinder");
        synchronized (state) { hasSignalFinderDiag = false; }
        client.postSignalFinderAsync(false, 0);
    }

    private void logAct(String msg) { client.recordLog("info", "key action: " + msg, "action"); }
    private void logLifecycle(String sev, String msg) { if (client != null) client.recordLog(sev, msg, "lifecycle"); }

    private void startInteractiveLoops() {
        if (client != null) client.startSse();
        mainHandler.removeCallbacks(tickRunnable);
        mainHandler.post(tickRunnable);
    }

    private void stopInteractiveLoops() {
        mainHandler.removeCallbacks(tickRunnable);
        boolean shouldStopFinder = false;
        synchronized (state) {
            if (state.signalFinder != null && state.signalFinder.active) {
                state.signalFinder.stop();
                hasSignalFinderDiag = false;
                shouldStopFinder = true;
            }
        }
        if (shouldStopFinder && client != null) client.postSignalFinderAsync(false, 0);
        if (client != null) client.stopSse();
    }

    private String resolveAppVersion() {
        try {
            PackageInfo info = getPackageManager().getPackageInfo(getPackageName(), 0);
            if (info != null && info.versionName != null && !info.versionName.trim().isEmpty()) {
                return info.versionName.trim();
            }
        } catch (Throwable ignored) {}
        return LcdTelemetry.DEFAULT_APP_VERSION;
    }

    private boolean isInteractiveNow() { return powerManager == null || powerManager.isInteractive(); }

    private void logPageChangeIfNeeded(int nextPage) {
        if (nextPage != lastLoggedPageIndex) {
            int prev = lastLoggedPageIndex;
            lastLoggedPageIndex = nextPage;
            if (client != null) client.recordLog("debug", "page " + prev + " -> " + nextPage, "nav");
        }
    }

    private static void installCrashHandler(LcdCrashReporter.CrashStore store, LcdTelemetry telemetry) {
        synchronized (CRASH_LOCK) {
            activeCrashStore = store;
            activeTelemetry = telemetry;
            if (crashHandlerInstalled) return;
            final Thread.UncaughtExceptionHandler previous = Thread.getDefaultUncaughtExceptionHandler();
            Thread.setDefaultUncaughtExceptionHandler((t, err) -> {
                try {
                    LcdCrashReporter.recordAndPersist(activeCrashStore, activeTelemetry, t, err);
                } catch (Throwable ignored) {
                } finally {
                    if (previous != null) previous.uncaughtException(t, err);
                }
            });
            crashHandlerInstalled = true;
        }
    }

    private boolean updateFreeRamLocked(long nowMs) {
        lastFreeRamRefreshMs = nowMs;
        hasFreeRamRefresh = true;
        if (activityManager == null) return false;
        activityManager.getMemoryInfo(memInfo);
        long nextMb = memInfo.availMem / (1024L * 1024L);
        if (nextMb != state.freeRamMb) {
            state.freeRamMb = nextMb;
            return true;
        }
        return false;
    }

    @SuppressWarnings("deprecation")
    private static void applyImmersiveCutout(Window window) {
        if (window == null) return;
        WindowManager.LayoutParams lp = window.getAttributes();
        lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        window.setAttributes(lp);
        window.addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN
                | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS);
        window.getDecorView().setSystemUiVisibility(IMMERSIVE_FLAGS_0X1706);
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
            WindowInsetsController ctrl = window.getInsetsController();
            if (ctrl != null) {
                ctrl.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                ctrl.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        }
    }

    private static final class LcdView extends View {
        private final LcdState state;
        private final LcdClient client;
        private final LcdState drawSnapshot = new LcdState();
        private AndroidSurface renderSurface;

        LcdView(Context context, LcdState state, LcdClient client) {
            super(context);
            this.state = state;
            this.client = client;
            setKeepScreenOn(false);
        }

        void releaseRenderBuffers() {
            if (renderSurface != null) {
                renderSurface.releaseBuffers();
                renderSurface = null;
            }
        }

        @Override
        protected void onDraw(Canvas canvas) {
            AndroidSurface surface = renderSurface;
            if (surface == null) {
                surface = new AndroidSurface();
                renderSurface = surface;
            }
            surface.bind(canvas);
            try {
                synchronized (state) { state.copyInto(drawSnapshot); }
                int w = getWidth();
                int h = getHeight();
                if (w > 0 && h > 0 && (w != LcdRenderer.WIDTH || h != LcdRenderer.HEIGHT)) {
                    canvas.save();
                    try {
                        canvas.scale(w / (float) LcdRenderer.WIDTH, h / (float) LcdRenderer.HEIGHT);
                        LcdRenderer.render(surface, drawSnapshot);
                    } finally {
                        canvas.restore();
                    }
                } else {
                    LcdRenderer.render(surface, drawSnapshot);
                }
            } catch (Throwable t) {
                if (client != null) {
                    client.recordLog("error", "draw failed: " + t.getClass().getSimpleName()
                            + (t.getMessage() != null ? ": " + t.getMessage() : ""), "render");
                }
            } finally {
                surface.unbind();
            }
        }
    }
}
