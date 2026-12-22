package com.openlinklan.lcd;

/**
 * Minimal 240x320 pixel-drawing abstraction shared by Android Canvas and JVM PNG tests.
 */
public interface PixelSurface {
    int ALIGN_LEFT = 0;
    int ALIGN_CENTER = 1;
    int ALIGN_RIGHT = 2;

    void clear(int argb);

    void fillRect(int x, int y, int w, int h, int argb);

    void fillRoundRect(int x, int y, int w, int h, int radius, int argb);

    void strokeRect(int x, int y, int w, int h, int strokePx, int argb);

    void drawLine(int x1, int y1, int x2, int y2, int strokePx, int argb);

    void drawText(String text, int x, int yBaseline, int sizePx, int argb, boolean bold, boolean mono, int align);

    int measureText(String text, int sizePx, boolean bold, boolean mono);

    default void drawQrMatrix(QrMatrix qr, int boxX, int boxY, int boxSize, int fgArgb) {
        int cell = Math.max(1, boxSize / (qr.size + 8));
        int qrPx = qr.size * cell;
        int ox = boxX + (boxSize - qrPx) / 2;
        int oy = boxY + (boxSize - qrPx) / 2;
        for (int my = 0; my < qr.size; my++) {
            for (int mx = 0; mx < qr.size; mx++) {
                if (qr.get(mx, my)) {
                    fillRect(ox + mx * cell, oy + my * cell, cell, cell, fgArgb);
                }
            }
        }
    }
}
