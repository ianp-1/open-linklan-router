package com.openlinklan.lcd;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.MultiFormatReader;
import com.google.zxing.Result;
import com.google.zxing.client.j2se.BufferedImageLuminanceSource;
import com.google.zxing.common.HybridBinarizer;

import java.awt.image.BufferedImage;

/**
 * Shared assertions, wait loops, QR decoding, and in-memory preference shim for LCD JVM tests.
 */
final class LcdTestSupport {
    private LcdTestSupport() {}

    interface Condition {
        boolean met();
    }

    static void assertTrue(boolean cond, String msg) {
        if (!cond) {
            throw new AssertionError(msg);
        }
    }

    static void waitUntil(String label, long timeoutMs, Condition cond) throws Exception {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline) {
            if (cond.met()) {
                return;
            }
            Thread.sleep(25L);
        }
        throw new AssertionError("Timed out after " + timeoutMs + "ms waiting for: " + label);
    }

    static void waitUntil(Object waitLock, Object stateLock, String label, long timeoutMs, Condition cond)
            throws Exception {
        long deadline = System.currentTimeMillis() + timeoutMs;
        synchronized (waitLock) {
            while (System.currentTimeMillis() < deadline) {
                synchronized (stateLock) {
                    if (cond.met()) {
                        return;
                    }
                }
                long rem = deadline - System.currentTimeMillis();
                if (rem > 0) {
                    waitLock.wait(Math.min(200L, rem));
                }
            }
        }
        throw new AssertionError("Timed out after " + timeoutMs + "ms waiting for: " + label);
    }

    static String decodeQr(BufferedImage img) throws Exception {
        BufferedImageLuminanceSource src = new BufferedImageLuminanceSource(img);
        Result res = new MultiFormatReader().decode(new BinaryBitmap(new HybridBinarizer(src)));
        return res.getText();
    }

    static void assertQrEquals(BufferedImage img, String expectedText) throws Exception {
        String decoded = decodeQr(img);
        assertTrue(expectedText.equals(decoded),
                "QR mismatch: expected '" + expectedText + "', got '" + decoded + "'");
    }

    static LcdClient.OtpStore memoryOtpStore() {
        return new LcdClient.OtpStore() {
            private boolean enabled = true;

            @Override
            public boolean isEnabled() {
                return enabled;
            }

            @Override
            public void setEnabled(boolean enabled) {
                this.enabled = enabled;
            }
        };
    }
}
