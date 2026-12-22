package com.openlinklan.lcd;

import java.nio.charset.StandardCharsets;

/**
 * Minimal pure-Java Model 2 QR Code encoder (Versions 1..7, Byte mode, EC M/L)
 * using flat module arrays and single-buffer mask evaluation for low ART heap churn.
 */
public final class QrMatrix {
    // Columns: [version, ecLevel(0=M,1=L), maxBytes, totalCodewords, ecPerBlock, blocks, dataPerBlock]
    private static final int[][] SPECS = {
        {1, 0, 14, 26, 10, 1, 16}, {1, 1, 17, 26, 7, 1, 19},
        {2, 0, 26, 44, 16, 1, 28}, {2, 1, 32, 44, 10, 1, 34},
        {3, 0, 42, 70, 26, 1, 44}, {3, 1, 53, 70, 15, 1, 55},
        {4, 0, 62, 100, 18, 2, 32}, {4, 1, 78, 100, 20, 1, 80},
        {5, 0, 84, 134, 24, 2, 43}, {5, 1, 106, 134, 26, 1, 108},
        {6, 0, 106, 172, 16, 4, 27}, {6, 1, 134, 172, 18, 2, 68},
        {7, 0, 122, 196, 18, 4, 31}, {7, 1, 154, 196, 20, 2, 78},
    };

    public static final int MAX_BYTE_LENGTH = 154;

    private static final int[][] ALIGN_CENTERS = {
        {}, {}, {6, 18}, {6, 22}, {6, 26}, {6, 30}, {6, 34}, {6, 22, 38}
    };

    private static final int[] GF_EXP = new int[512];
    private static final int[] GF_LOG = new int[256];

    static {
        int x = 1;
        for (int i = 0; i < 255; i++) {
            GF_EXP[i] = x;
            GF_LOG[x] = i;
            x <<= 1;
            if ((x & 0x100) != 0) x ^= 0x11D;
        }
        for (int i = 255; i < 512; i++) GF_EXP[i] = GF_EXP[i - 255];
    }

    private static final class CacheEntry {
        final String payload;
        final QrMatrix matrix;
        CacheEntry(String payload, QrMatrix matrix) { this.payload = payload; this.matrix = matrix; }
    }

    private static volatile CacheEntry lastEncoded = null;

    public static void clearCache() { lastEncoded = null; }
    static boolean hasCachedEntry() { return lastEncoded != null; }

    public final int version;
    public final int size;
    private final boolean[] modules;

    private QrMatrix(int version, int size, boolean[] modules) {
        this.version = version;
        this.size = size;
        this.modules = modules;
    }

    public boolean get(int x, int y) { return modules[y * size + x]; }

    public static String formatWifiPayload(String ssid, String passphrase, boolean hidden) {
        String s = escapeWifiField(ssid == null ? "" : ssid);
        String p = passphrase == null ? "" : passphrase;
        if (p.isEmpty()) return "WIFI:T:nopass;S:" + s + ";H:" + (hidden ? "true" : "false") + ";;";
        return "WIFI:T:WPA;S:" + s + ";P:" + escapeWifiField(p) + ";H:" + (hidden ? "true" : "false") + ";;";
    }

    private static String escapeWifiField(String raw) {
        StringBuilder sb = null;
        int len = raw.length();
        for (int i = 0; i < len; i++) {
            char c = raw.charAt(i);
            if (c == '\\' || c == ';' || c == ',' || c == ':' || c == '"') {
                if (sb == null) {
                    sb = new StringBuilder(len + 8);
                    sb.append(raw, 0, i);
                }
                sb.append('\\').append(c);
            } else if (sb != null) {
                sb.append(c);
            }
        }
        return sb == null ? raw : sb.toString();
    }

    public static QrMatrix encode(String text) {
        String key = (text == null) ? "" : text;
        CacheEntry cached = lastEncoded;
        if (cached != null && key.equals(cached.payload)) return cached.matrix;
        byte[] payload = key.getBytes(StandardCharsets.UTF_8);
        int[] spec = selectSpec(payload.length);
        int ver = spec[0], ecLevel = spec[1], totalCw = spec[3], ecPerBlock = spec[4], blocks = spec[5], dataPerBlock = spec[6];

        byte[] dataCw = buildDataCodewords(payload, blocks * dataPerBlock);
        byte[] finalStream = interleaveBlocks(dataCw, totalCw, ecPerBlock, blocks, dataPerBlock);

        int size = 17 + 4 * ver;
        int cells = size * size;
        boolean[] isFn = new boolean[cells];
        boolean[] base = new boolean[cells];
        placeFunctionPatterns(ver, size, base, isFn);
        placeDataBits(finalStream, size, base, isFn);

        boolean[] cand = new boolean[cells];
        boolean[] bestGrid = new boolean[cells];
        int bestPenalty = Integer.MAX_VALUE;
        for (int mask = 0; mask < 8; mask++) {
            applyMaskAndFormat(size, base, isFn, ecLevel, mask, cand);
            int penalty = computePenalty(cand, size);
            if (penalty < bestPenalty) {
                bestPenalty = penalty;
                boolean[] tmp = bestGrid;
                bestGrid = cand;
                cand = tmp;
            }
        }
        QrMatrix result = new QrMatrix(ver, size, bestGrid);
        lastEncoded = new CacheEntry(key, result);
        return result;
    }

    private static int[] selectSpec(int byteLen) {
        for (int ec = 0; ec <= 1; ec++) {
            for (int[] s : SPECS) {
                if (s[1] == ec && byteLen <= s[2]) return s;
            }
        }
        throw new IllegalArgumentException("QR payload too long: " + byteLen + " bytes");
    }

    private static byte[] buildDataCodewords(byte[] payload, int totalDataCw) {
        byte[] out = new byte[totalDataCw];
        int len = payload.length;
        // 4-bit mode (0100) + 8-bit length + payload bytes + 4-bit terminator (0000)
        // Byte-aligned after nibbles: high nibble of out[0] = 0x4, low nibble = len >>> 4
        out[0] = (byte) (0x40 | ((len >>> 4) & 0x0F));
        int prevLo = len & 0x0F;
        int cwIdx = 1;
        for (int i = 0; i < len; i++) {
            int b = payload[i] & 0xFF;
            out[cwIdx++] = (byte) ((prevLo << 4) | (b >>> 4));
            prevLo = b & 0x0F;
        }
        if (cwIdx < totalDataCw) out[cwIdx++] = (byte) (prevLo << 4);
        boolean padA = true;
        while (cwIdx < totalDataCw) {
            out[cwIdx++] = (byte) (padA ? 0xEC : 0x11);
            padA = !padA;
        }
        return out;
    }

    private static byte[] interleaveBlocks(byte[] dataCw, int totalCw, int ecPerBlock, int blocks, int dataPerBlock) {
        byte[] out = new byte[totalCw];
        int[] gen = rsGenerator(ecPerBlock);
        int[] rem = new int[ecPerBlock];
        int ecBase = blocks * dataPerBlock;
        for (int b = 0; b < blocks; b++) {
            int srcOff = b * dataPerBlock;
            for (int i = 0; i < dataPerBlock; i++) {
                out[i * blocks + b] = dataCw[srcOff + i];
            }
            for (int j = 0; j < ecPerBlock; j++) rem[j] = 0;
            for (int i = 0; i < dataPerBlock; i++) {
                int factor = (dataCw[srcOff + i] & 0xFF) ^ rem[0];
                System.arraycopy(rem, 1, rem, 0, ecPerBlock - 1);
                rem[ecPerBlock - 1] = 0;
                if (factor != 0) {
                    int logF = GF_LOG[factor];
                    for (int j = 0; j < ecPerBlock; j++) {
                        int g = gen[j];
                        if (g != 0) rem[j] ^= GF_EXP[GF_LOG[g] + logF];
                    }
                }
            }
            for (int i = 0; i < ecPerBlock; i++) {
                out[ecBase + i * blocks + b] = (byte) rem[i];
            }
        }
        return out;
    }

    private static int[] rsGenerator(int degree) {
        int[] poly = new int[degree];
        poly[degree - 1] = 1;
        int root = 1;
        for (int i = 0; i < degree; i++) {
            for (int j = 0; j < degree; j++) {
                poly[j] = gfMul(poly[j], root);
                if (j + 1 < degree) poly[j] ^= poly[j + 1];
            }
            root = gfMul(root, 2);
        }
        return poly;
    }

    private static int gfMul(int a, int b) {
        return (a == 0 || b == 0) ? 0 : GF_EXP[GF_LOG[a] + GF_LOG[b]];
    }

    private static void placeFunctionPatterns(int ver, int size, boolean[] grid, boolean[] isFn) {
        placeFinder(0, 0, size, grid, isFn);
        placeFinder(size - 7, 0, size, grid, isFn);
        placeFinder(0, size - 7, size, grid, isFn);

        for (int i = 8; i < size - 8; i++) {
            boolean dark = (i & 1) == 0;
            setFn(6, i, size, dark, grid, isFn);
            setFn(i, 6, size, dark, grid, isFn);
        }
        int[] centers = ALIGN_CENTERS[ver];
        for (int cy : centers) {
            for (int cx : centers) {
                if ((cx == 6 && cy == 6) || (cx == 6 && cy == size - 7) || (cx == size - 7 && cy == 6)) continue;
                for (int dy = -2; dy <= 2; dy++) {
                    for (int dx = -2; dx <= 2; dx++) {
                        int d = Math.max(Math.abs(dx), Math.abs(dy));
                        setFn(cx + dx, cy + dy, size, d == 2 || d == 0, grid, isFn);
                    }
                }
            }
        }
        for (int i = 0; i <= 8; i++) {
            if (i != 6) { isFn[8 * size + i] = true; isFn[i * size + 8] = true; }
        }
        for (int i = size - 8; i < size; i++) isFn[8 * size + i] = true;
        for (int i = size - 7; i < size; i++) isFn[i * size + 8] = true;
        setFn(8, size - 8, size, true, grid, isFn);

        if (ver >= 7) {
            int vBits = ver << 12;
            int rem = vBits;
            for (int i = 0; i < 6; i++) {
                if (((rem >>> (17 - i)) & 1) != 0) rem ^= 0x1F25 << (5 - i);
            }
            int code = vBits | rem;
            for (int i = 0; i < 18; i++) {
                boolean dark = ((code >>> i) & 1) != 0;
                int a = size - 11 + (i % 3);
                int b = i / 3;
                setFn(b, a, size, dark, grid, isFn);
                setFn(a, b, size, dark, grid, isFn);
            }
        }
    }

    private static void placeFinder(int x0, int y0, int size, boolean[] grid, boolean[] isFn) {
        for (int dy = -1; dy <= 7; dy++) {
            int y = y0 + dy;
            if (y < 0 || y >= size) continue;
            for (int dx = -1; dx <= 7; dx++) {
                int x = x0 + dx;
                if (x < 0 || x >= size) continue;
                int dist = Math.max(Math.abs(dx - 3), Math.abs(dy - 3));
                boolean dark = (dx >= 0 && dx <= 6 && dy >= 0 && dy <= 6) && (dist == 3 || dist <= 1);
                setFn(x, y, size, dark, grid, isFn);
            }
        }
    }

    private static void setFn(int x, int y, int size, boolean dark, boolean[] grid, boolean[] isFn) {
        int idx = y * size + x;
        grid[idx] = dark;
        isFn[idx] = true;
    }

    private static void placeDataBits(byte[] stream, int size, boolean[] grid, boolean[] isFn) {
        int bitIdx = 0;
        int totalBits = stream.length * 8;
        int x = size - 1;
        boolean up = true;
        while (x > 0) {
            if (x == 6) x--;
            for (int step = 0; step < size; step++) {
                int y = up ? (size - 1 - step) : step;
                int row = y * size;
                for (int colOffset = 0; colOffset < 2; colOffset++) {
                    int idx = row + (x - colOffset);
                    if (!isFn[idx]) {
                        boolean bit = false;
                        if (bitIdx < totalBits) {
                            bit = ((stream[bitIdx >>> 3] >>> (7 - (bitIdx & 7))) & 1) != 0;
                            bitIdx++;
                        }
                        grid[idx] = bit;
                    }
                }
            }
            x -= 2;
            up = !up;
        }
    }

    private static void applyMaskAndFormat(
            int size, boolean[] base, boolean[] isFn, int ecLevel, int mask, boolean[] out) {
        for (int y = 0; y < size; y++) {
            int row = y * size;
            for (int x = 0; x < size; x++) {
                int idx = row + x;
                boolean val = base[idx];
                if (!isFn[idx] && isMaskBit(mask, x, y)) val = !val;
                out[idx] = val;
            }
        }
        int fmtData = (ecLevel << 3) | mask;
        int rem = fmtData << 10;
        for (int i = 0; i < 5; i++) {
            if (((rem >>> (14 - i)) & 1) != 0) rem ^= 0x537 << (4 - i);
        }
        int fmt = ((fmtData << 10) | rem) ^ 0x5412;
        int r8 = 8 * size;
        for (int i = 0; i <= 5; i++) out[r8 + i] = ((fmt >>> (14 - i)) & 1) != 0;
        out[r8 + 7] = ((fmt >>> 8) & 1) != 0;
        out[r8 + 8] = ((fmt >>> 7) & 1) != 0;
        out[7 * size + 8] = ((fmt >>> 6) & 1) != 0;
        for (int i = 9; i < 15; i++) out[(14 - i) * size + 8] = ((fmt >>> (14 - i)) & 1) != 0;
        for (int i = 0; i < 7; i++) out[(size - 1 - i) * size + 8] = ((fmt >>> (14 - i)) & 1) != 0;
        for (int i = 7; i < 15; i++) out[r8 + size - 15 + i] = ((fmt >>> (14 - i)) & 1) != 0;
        out[(size - 8) * size + 8] = true;
    }

    private static boolean isMaskBit(int mask, int x, int y) {
        switch (mask) {
            case 0: return ((x + y) & 1) == 0;
            case 1: return (y & 1) == 0;
            case 2: return (x % 3) == 0;
            case 3: return ((x + y) % 3) == 0;
            case 4: return (((y >> 1) + (x / 3)) & 1) == 0;
            case 5: return ((x * y) % 2 + (x * y) % 3) == 0;
            case 6: return ((((x * y) % 2) + ((x * y) % 3)) & 1) == 0;
            case 7: return ((((x + y) % 2) + ((x * y) % 3)) & 1) == 0;
            default: return false;
        }
    }

    private static int computePenalty(boolean[] g, int n) {
        int score = 0;
        int dark = 0;
        for (int y = 0, row = 0; y < n; y++, row += n) {
            int run = 1;
            boolean prev = g[row];
            if (prev) dark++;
            for (int x = 1; x < n; x++) {
                boolean cur = g[row + x];
                if (cur) dark++;
                if (cur == prev) {
                    run++;
                } else {
                    if (run >= 5) score += run - 2;
                    run = 1;
                    prev = cur;
                }
            }
            if (run >= 5) score += run - 2;
        }
        int total = n * n;
        for (int x = 0; x < n; x++) {
            int run = 1;
            boolean prev = g[x];
            for (int idx = x + n; idx < total; idx += n) {
                boolean cur = g[idx];
                if (cur == prev) {
                    run++;
                } else {
                    if (run >= 5) score += run - 2;
                    run = 1;
                    prev = cur;
                }
            }
            if (run >= 5) score += run - 2;
        }
        for (int y = 0, row = 0; y < n - 1; y++, row += n) {
            int nextRow = row + n;
            for (int x = 0; x < n - 1; x++) {
                boolean c = g[row + x];
                if (g[row + x + 1] == c && g[nextRow + x] == c && g[nextRow + x + 1] == c) score += 3;
            }
        }
        int pct = (dark * 100) / total;
        return score + (Math.abs(pct - 50) / 5) * 10;
    }
}
