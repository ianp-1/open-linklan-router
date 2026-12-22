package com.openlinklan.lcd;

import java.awt.BasicStroke;
import java.awt.Color;
import java.awt.Font;
import java.awt.FontMetrics;
import java.awt.Graphics2D;
import java.awt.RenderingHints;
import java.awt.image.BufferedImage;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Headless JVM BufferedImage implementation of PixelSurface for 240x320 golden PNG rendering.
 */
public final class JvmSurface implements PixelSurface {
    private final BufferedImage image;
    private final Graphics2D g;

    public JvmSurface(int width, int height) {
        this.image = new BufferedImage(width, height, BufferedImage.TYPE_INT_ARGB);
        this.g = this.image.createGraphics();
        this.g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON);
        this.g.setRenderingHint(RenderingHints.KEY_TEXT_ANTIALIASING, RenderingHints.VALUE_TEXT_ANTIALIAS_ON);
    }

    public BufferedImage getImage() {
        return image;
    }

    @Override
    public void clear(int argb) {
        g.setColor(new Color(argb, true));
        g.fillRect(0, 0, image.getWidth(), image.getHeight());
    }

    @Override
    public void fillRect(int x, int y, int w, int h, int argb) {
        g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_OFF);
        g.setColor(new Color(argb, true));
        g.fillRect(x, y, w, h);
        g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON);
    }

    @Override
    public void fillRoundRect(int x, int y, int w, int h, int radius, int argb) {
        g.setColor(new Color(argb, true));
        g.fillRoundRect(x, y, w, h, radius * 2, radius * 2);
    }

    @Override
    public void strokeRect(int x, int y, int w, int h, int strokePx, int argb) {
        g.setColor(new Color(argb, true));
        g.setStroke(new BasicStroke(strokePx));
        g.drawRoundRect(x, y, w - 1, h - 1, 16, 16);
    }

    @Override
    public void drawLine(int x1, int y1, int x2, int y2, int strokePx, int argb) {
        g.setColor(new Color(argb, true));
        g.setStroke(new BasicStroke(strokePx));
        g.drawLine(x1, y1, x2, y2);
    }

    @Override
    public void drawText(String text, int x, int yBaseline, int sizePx, int argb, boolean bold, boolean mono, int align) {
        if (text == null || text.isEmpty()) {
            return;
        }
        g.setFont(makeFont(sizePx, bold, mono));
        g.setColor(new Color(argb, true));
        FontMetrics fm = g.getFontMetrics();
        int textW = fm.stringWidth(text);
        int drawX = x;
        if (align == ALIGN_CENTER) {
            drawX = x - textW / 2;
        } else if (align == ALIGN_RIGHT) {
            drawX = x - textW;
        }
        g.drawString(text, drawX, yBaseline);
    }

    @Override
    public int measureText(String text, int sizePx, boolean bold, boolean mono) {
        if (text == null || text.isEmpty()) {
            return 0;
        }
        g.setFont(makeFont(sizePx, bold, mono));
        return g.getFontMetrics().stringWidth(text);
    }

    private static final ConcurrentHashMap<Integer, Font> FONT_CACHE = new ConcurrentHashMap<>();

    private static Font makeFont(int sizePx, boolean bold, boolean mono) {
        int key = (sizePx << 2) | (bold ? 2 : 0) | (mono ? 1 : 0);
        return FONT_CACHE.computeIfAbsent(key, k -> {
            String family = mono ? Font.MONOSPACED : Font.SANS_SERIF;
            return new Font(family, bold ? Font.BOLD : Font.PLAIN, sizePx);
        });
    }
}
