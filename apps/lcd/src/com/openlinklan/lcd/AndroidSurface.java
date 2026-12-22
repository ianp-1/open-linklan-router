package com.openlinklan.lcd;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Typeface;

/**
 * Reusable Android Canvas implementation of PixelSurface using tabular monospace numerals
 * and a lazily allocated QR Bitmap cache that can be released when the screen turns off.
 */
public final class AndroidSurface implements PixelSurface {
    private Canvas canvas;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint bitmapPaint = new Paint();
    private final RectF rect = new RectF();
    private Typeface sansNormal;
    private Typeface sansBold;
    private Typeface monoNormal;
    private Typeface monoBold;
    private QrMatrix cachedQrMatrix;
    private int cachedQrBoxSize;
    private int cachedQrFgArgb;
    private Bitmap cachedQrBitmap;

    public AndroidSurface() {
        this(null);
    }

    public AndroidSurface(Canvas canvas) {
        this.canvas = canvas;
        bitmapPaint.setAntiAlias(false);
        bitmapPaint.setFilterBitmap(false);
    }

    public void bind(Canvas canvas) {
        this.canvas = canvas;
    }

    public void unbind() {
        this.canvas = null;
    }

    /** Releases cached QR Bitmap and Typeface/Canvas references for screen-off / trim memory. */
    public void releaseBuffers() {
        this.canvas = null;
        if (cachedQrBitmap != null) {
            if (!cachedQrBitmap.isRecycled()) {
                cachedQrBitmap.recycle();
            }
            cachedQrBitmap = null;
        }
        cachedQrMatrix = null;
        cachedQrBoxSize = 0;
        cachedQrFgArgb = 0;
        sansNormal = null;
        sansBold = null;
        monoNormal = null;
        monoBold = null;
    }

    @Override
    public void clear(int argb) {
        canvas.drawColor(argb);
    }

    @Override
    public void fillRect(int x, int y, int w, int h, int argb) {
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(argb);
        paint.setAntiAlias(false);
        canvas.drawRect(x, y, x + w, y + h, paint);
        paint.setAntiAlias(true);
    }

    @Override
    public void fillRoundRect(int x, int y, int w, int h, int radius, int argb) {
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(argb);
        rect.set(x, y, x + w, y + h);
        canvas.drawRoundRect(rect, radius, radius, paint);
    }

    @Override
    public void strokeRect(int x, int y, int w, int h, int strokePx, int argb) {
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(strokePx);
        paint.setColor(argb);
        float half = strokePx * 0.5f;
        rect.set(x + half, y + half, x + w - half, y + h - half);
        canvas.drawRoundRect(rect, 8, 8, paint);
    }

    @Override
    public void drawLine(int x1, int y1, int x2, int y2, int strokePx, int argb) {
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(strokePx);
        paint.setColor(argb);
        canvas.drawLine(x1, y1, x2, y2, paint);
    }

    @Override
    public void drawText(String text, int x, int yBaseline, int sizePx, int argb, boolean bold, boolean mono, int align) {
        if (text == null || text.isEmpty()) {
            return;
        }
        configureTextPaint(sizePx, bold, mono);
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(argb);
        paint.setTextAlign(toAlign(align));
        canvas.drawText(text, x, yBaseline, paint);
    }

    @Override
    public int measureText(String text, int sizePx, boolean bold, boolean mono) {
        if (text == null || text.isEmpty()) {
            return 0;
        }
        configureTextPaint(sizePx, bold, mono);
        return Math.round(paint.measureText(text));
    }

    @Override
    public void drawQrMatrix(QrMatrix qr, int boxX, int boxY, int boxSize, int fgArgb) {
        int cell = Math.max(1, boxSize / (qr.size + 8));
        int qrPx = qr.size * cell;
        int ox = boxX + (boxSize - qrPx) / 2;
        int oy = boxY + (boxSize - qrPx) / 2;
        Bitmap bmp = ensureQrBitmap(qr, boxSize, fgArgb, cell, qrPx);
        if (bmp != null && !bmp.isRecycled()) {
            canvas.drawBitmap(bmp, ox, oy, bitmapPaint);
            return;
        }
        PixelSurface.super.drawQrMatrix(qr, boxX, boxY, boxSize, fgArgb);
    }

    private Bitmap ensureQrBitmap(QrMatrix qr, int boxSize, int fgArgb, int cell, int qrPx) {
        if (cachedQrBitmap != null
                && !cachedQrBitmap.isRecycled()
                && cachedQrMatrix == qr
                && cachedQrBoxSize == boxSize
                && cachedQrFgArgb == fgArgb) {
            return cachedQrBitmap;
        }
        if (cachedQrBitmap != null) {
            if (!cachedQrBitmap.isRecycled()) {
                cachedQrBitmap.recycle();
            }
            cachedQrBitmap = null;
        }
        if (qrPx <= 0) {
            return null;
        }
        try {
            Bitmap bmp = Bitmap.createBitmap(qrPx, qrPx, Bitmap.Config.RGB_565);
            Canvas c = new Canvas(bmp);
            c.drawColor(LcdRenderer.WHITE);
            Paint qrPaint = new Paint();
            qrPaint.setAntiAlias(false);
            qrPaint.setStyle(Paint.Style.FILL);
            qrPaint.setColor(fgArgb);
            for (int my = 0; my < qr.size; my++) {
                int py = my * cell;
                for (int mx = 0; mx < qr.size; mx++) {
                    if (qr.get(mx, my)) {
                        int px = mx * cell;
                        c.drawRect(px, py, px + cell, py + cell, qrPaint);
                    }
                }
            }
            cachedQrBitmap = bmp;
            cachedQrMatrix = qr;
            cachedQrBoxSize = boxSize;
            cachedQrFgArgb = fgArgb;
            return bmp;
        } catch (OutOfMemoryError oom) {
            cachedQrMatrix = null;
            return null;
        }
    }

    private void configureTextPaint(int sizePx, boolean bold, boolean mono) {
        paint.setTypeface(resolveTypeface(bold, mono));
        paint.setTextSize(sizePx);
        paint.setFontFeatureSettings("tnum");
    }

    private Typeface resolveTypeface(boolean bold, boolean mono) {
        if (mono) {
            if (bold) {
                if (monoBold == null) monoBold = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD);
                return monoBold;
            }
            if (monoNormal == null) monoNormal = Typeface.create(Typeface.MONOSPACE, Typeface.NORMAL);
            return monoNormal;
        }
        if (bold) {
            if (sansBold == null) sansBold = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD);
            return sansBold;
        }
        if (sansNormal == null) sansNormal = Typeface.create(Typeface.SANS_SERIF, Typeface.NORMAL);
        return sansNormal;
    }

    private static Paint.Align toAlign(int align) {
        if (align == ALIGN_CENTER) return Paint.Align.CENTER;
        if (align == ALIGN_RIGHT) return Paint.Align.RIGHT;
        return Paint.Align.LEFT;
    }
}
