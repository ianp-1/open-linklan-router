package com.openlinklan.bootstub;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.IBinder;
import android.os.Parcel;
import android.util.Log;

import java.io.File;
import java.lang.reflect.Method;

public final class BootReceiver extends BroadcastReceiver {
    private static final String TAG = "LinklanBootStub";
    private static final String START_SCRIPT = "/data/local/linklan-agent/start.sh";
    private static final String KTE_SERVICE = "kte.nativeserver";
    private static final String KTE_DESCRIPTOR = "com.kte.aidl.kteserver.INativeServer";
    private static final int TRANSACTION_EXEC_SHELL = IBinder.FIRST_CALL_TRANSACTION + 4;
    private static final String PROP_KEY = "sys.kte.exec.su";
    // Must stay strictly below Android PROP_VALUE_MAX (91 bytes).
    private static final String PROP_CMD = "-shcmd=/data/local/linklan-agent/start.sh --daemon";

    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null) return;
        String action = intent.getAction();
        if (!Intent.ACTION_LOCKED_BOOT_COMPLETED.equals(action)
                && !Intent.ACTION_BOOT_COMPLETED.equals(action)) return;
        if (!new File(START_SCRIPT).isFile()) {
            Log.i(TAG, "start.sh absent; skipping launch");
            return;
        }
        final PendingResult pending = goAsync();
        new Thread(() -> {
            try {
                if (!tryKteNativeServer()) triggerKteCmdExec();
            } finally {
                pending.finish();
            }
        }, "linklan-boot").start();
    }

    private static boolean tryKteNativeServer() {
        Parcel data = Parcel.obtain();
        Parcel reply = Parcel.obtain();
        try {
            Class<?> sm = Class.forName("android.os.ServiceManager");
            Method getService = sm.getMethod("getService", String.class);
            IBinder binder = (IBinder) getService.invoke(null, KTE_SERVICE);
            if (binder == null) {
                Log.w(TAG, "kte.nativeserver unavailable, falling back to ktecmdexec");
                return false;
            }
            data.writeInterfaceToken(KTE_DESCRIPTOR);
            data.writeString(START_SCRIPT + " --daemon </dev/null >/dev/null 2>&1");
            if (!binder.transact(TRANSACTION_EXEC_SHELL, data, reply, 0)) {
                Log.w(TAG, "kte.nativeserver transact failed, falling back to ktecmdexec");
                return false;
            }
            reply.readException();
            String result = reply.readString();
            Log.i(TAG, "kte.nativeserver launched start.sh: " + (result == null ? "ok" : result));
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "kte.nativeserver binder launch failed, falling back to ktecmdexec", t);
            return false;
        } finally {
            reply.recycle();
            data.recycle();
        }
    }

    private static void triggerKteCmdExec() {
        try {
            Class<?> sp = Class.forName("android.os.SystemProperties");
            Method set = sp.getMethod("set", String.class, String.class);
            set.invoke(null, PROP_KEY, "");
            set.invoke(null, PROP_KEY, PROP_CMD);
        } catch (Throwable t) {
            Log.e(TAG, "ktecmdexec property launch failed", t);
        }
    }
}
