package com.openlinklan.lcd;

/**
 * Zero-DOM single-pass RFC 8259 JSON scanner for ART.
 * Matches keys in-place, parses ASCII numbers without String allocation,
 * reuses unchanged String values, and validates-skips ignored subtrees with zero heap churn.
 */
final class JsonScan {
    static final int T_NULL = 0, T_BOOL = 1, T_NUM = 2, T_STR = 3, T_OBJ = 4, T_ARR = 5;
    private static final double[] POW10 = {
        1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15
    };

    static final class BadJson extends RuntimeException {
        BadJson(String msg) { super(msg); }
        @Override public Throwable fillInStackTrace() { return this; }
    }

    final String s;
    final int len;
    int pos, keyStart, keyEnd, valType, valStart, valEnd;
    boolean keyEscaped, valEscaped, boolVal, numIsInt;
    long numLong;
    double numDouble;
    private boolean atStart;

    JsonScan(String json) {
        this(json, 0, json == null ? 0 : json.length());
    }

    JsonScan(String json, int start, int end) {
        if (json == null) throw new BadJson("null");
        this.s = json;
        this.pos = start;
        this.len = end;
    }

    char keyFirst() {
        if (keyStart >= keyEnd) return 0;
        return !keyEscaped ? s.charAt(keyStart) : unescape(keyStart, keyEnd).charAt(0);
    }

    void skipWs() {
        while (pos < len) {
            char c = s.charAt(pos);
            if (c == ' ' || c == '\t' || c == '\r' || c == '\n') pos++;
            else break;
        }
    }

    private void expectChar(char expected) {
        skipWs();
        if (pos >= len || s.charAt(pos) != expected) throw new BadJson("expected " + expected);
        pos++;
    }

    void expectEof() {
        skipWs();
        if (pos != len) throw new BadJson("trailing");
    }

    void openObj() { expectChar('{'); atStart = true; }
    void openArr() { expectChar('['); atStart = true; }

    boolean nextKey() {
        skipWs();
        if (pos >= len) throw new BadJson("eof");
        char c = s.charAt(pos);
        if (atStart) {
            atStart = false;
            if (c == '}') { pos++; return false; }
        } else {
            if (c == '}') { pos++; return false; }
            if (c != ',') throw new BadJson("expected ,");
            pos++;
            skipWs();
        }
        if (pos >= len || s.charAt(pos) != '"') throw new BadJson("expected key");
        scanStringSpan(true);
        expectChar(':');
        skipWs();
        return true;
    }

    boolean nextScalar() {
        if (!nextKey()) return false;
        readScalarOrSkip();
        return true;
    }

    boolean nextElem() {
        skipWs();
        if (pos >= len) throw new BadJson("eof");
        char c = s.charAt(pos);
        if (atStart) {
            atStart = false;
            if (c == ']') { pos++; return false; }
        } else {
            if (c == ']') { pos++; return false; }
            if (c != ',') throw new BadJson("expected ,");
            pos++;
            skipWs();
        }
        return true;
    }

    int peekType() {
        skipWs();
        if (pos >= len) throw new BadJson("eof");
        char c = s.charAt(pos);
        if (c == '"') return T_STR;
        if (c == '{') return T_OBJ;
        if (c == '[') return T_ARR;
        if (c == 't' || c == 'f') return T_BOOL;
        if (c == 'n') return T_NULL;
        if (c == '-' || (c >= '0' && c <= '9')) return T_NUM;
        throw new BadJson("bad token");
    }

    void readScalarOrSkip() {
        int t = peekType();
        valType = t;
        if (t == T_OBJ || t == T_ARR) { skipComposite(0); return; }
        if (t == T_STR) scanStringSpan(false);
        else if (t == T_NUM) scanNumber();
        else if (t == T_BOOL) {
            if (s.regionMatches(pos, "true", 0, 4)) { boolVal = true; pos += 4; }
            else if (s.regionMatches(pos, "false", 0, 5)) { boolVal = false; pos += 5; }
            else throw new BadJson("bad bool");
        } else {
            if (s.regionMatches(pos, "null", 0, 4)) pos += 4;
            else throw new BadJson("bad null");
        }
    }

    void skipValue() { skipDepth(0); }

    private void skipDepth(int depth) {
        int t = peekType();
        if (t == T_OBJ || t == T_ARR) skipComposite(depth);
        else if (t == T_STR) scanStringSpan(false);
        else if (t == T_NUM) scanNumber();
        else readScalarOrSkip();
    }

    private void skipComposite(int depth) {
        if (depth > 64) throw new BadJson("deep");
        char open = s.charAt(pos++), close = (open == '{') ? '}' : ']';
        skipWs();
        if (pos < len && s.charAt(pos) == close) { pos++; return; }
        while (true) {
            if (open == '{') {
                skipWs();
                if (pos >= len || s.charAt(pos) != '"') throw new BadJson("key");
                scanStringSpan(false);
                expectChar(':');
            }
            skipDepth(depth + 1);
            skipWs();
            if (pos >= len) throw new BadJson("eof");
            char c = s.charAt(pos++);
            if (c == close) return;
            if (c != ',') throw new BadJson(",");
        }
    }

    private void scanStringSpan(boolean isKey) {
        int start = ++pos;
        boolean esc = false;
        while (pos < len) {
            char c = s.charAt(pos++);
            if (c == '"') {
                if (isKey) { keyStart = start; keyEnd = pos - 1; keyEscaped = esc; }
                else { valStart = start; valEnd = pos - 1; valEscaped = esc; }
                return;
            }
            if (c == '\\') {
                esc = true;
                if (pos >= len) throw new BadJson("esc");
                char e = s.charAt(pos++);
                if (e == 'u') {
                    if (pos + 4 > len) throw new BadJson("u");
                    for (int k = 0; k < 4; k++) if (hexVal(s.charAt(pos++)) < 0) throw new BadJson("hex");
                } else if (e != '"' && e != '\\' && e != '/' && e != 'b' && e != 'f' && e != 'n' && e != 'r' && e != 't') {
                    throw new BadJson("esc");
                }
            } else if (c < 0x20) throw new BadJson("ctrl");
        }
        throw new BadJson("str");
    }

    private void scanNumber() {
        int start = pos, digits = 0, fracDigits = 0;
        boolean neg = false, hasFrac = false, hasExp = false;
        long mant = 0L;
        if (s.charAt(pos) == '-') { neg = true; pos++; }
        if (pos >= len) throw new BadJson("num");
        char c = s.charAt(pos);
        if (c == '0') { pos++; digits = 1; }
        else if (c >= '1' && c <= '9') {
            while (pos < len) {
                char d = s.charAt(pos);
                if (d < '0' || d > '9') break;
                if (digits < 18) mant = mant * 10L + (d - '0');
                digits++; pos++;
            }
        } else throw new BadJson("num");
        if (pos < len && s.charAt(pos) == '.') {
            hasFrac = true; int fStart = ++pos;
            while (pos < len) {
                char d = s.charAt(pos);
                if (d < '0' || d > '9') break;
                if (digits + fracDigits < 18) mant = mant * 10L + (d - '0');
                fracDigits++; pos++;
            }
            if (pos == fStart) throw new BadJson("frac");
        }
        if (pos < len && (s.charAt(pos) == 'e' || s.charAt(pos) == 'E')) {
            hasExp = true; pos++;
            if (pos < len && (s.charAt(pos) == '+' || s.charAt(pos) == '-')) pos++;
            int eStart = pos;
            while (pos < len && s.charAt(pos) >= '0' && s.charAt(pos) <= '9') pos++;
            if (pos == eStart) throw new BadJson("exp");
        }
        if (!hasFrac && !hasExp && digits <= 18) {
            numLong = neg ? -mant : mant; numDouble = (double) numLong; numIsInt = true;
        } else if (!hasExp && digits + fracDigits <= 15 && fracDigits < POW10.length) {
            double d = mant / POW10[fracDigits];
            numDouble = neg ? -d : d; numLong = (long) numDouble; numIsInt = false;
        } else {
            double d = Double.parseDouble(s.substring(start, pos));
            if (!Double.isFinite(d)) throw new BadJson("inf");
            numDouble = d; numLong = (long) d; numIsInt = false;
        }
    }

    boolean key(String lit) {
        if (!keyEscaped) {
            int n = keyEnd - keyStart;
            return n == lit.length() && s.regionMatches(keyStart, lit, 0, n);
        }
        return unescape(keyStart, keyEnd).equals(lit);
    }

    String str(String fallback) { return valType != T_STR ? fallback : reuseSpan(fallback); }
    String nullStr(String fallback) { return valType == T_NULL ? null : (valType != T_STR ? fallback : reuseSpan(fallback)); }
    boolean isNum() { return valType == T_NUM; }
    boolean isBool() { return valType == T_BOOL; }
    boolean isNull() { return valType == T_NULL; }
    boolean isStr() { return valType == T_STR; }
    boolean b(boolean fb) { return valType == T_BOOL ? boolVal : fb; }
    int i(int fb) { return valType == T_NUM ? (numIsInt ? (int) numLong : (int) numDouble) : fb; }
    long l(long fb) { return valType == T_NUM ? (numIsInt ? numLong : (long) numDouble) : fb; }
    double d(double fb) { return valType == T_NUM ? numDouble : fb; }

    private String reuseSpan(String current) {
        if (!valEscaped) {
            int n = valEnd - valStart;
            if (current != null && current.length() == n && s.regionMatches(valStart, current, 0, n)) return current;
            return n == 0 ? "" : s.substring(valStart, valEnd);
        }
        String decoded = unescape(valStart, valEnd);
        return decoded.equals(current) ? current : decoded;
    }

    boolean valEquals(String lit) {
        if (valType != T_STR) return false;
        if (!valEscaped) return (valEnd - valStart) == lit.length() && s.regionMatches(valStart, lit, 0, lit.length());
        return unescape(valStart, valEnd).equals(lit);
    }

    String enumVal(String fallback, String... allowed) {
        if (valType != T_STR) return fallback;
        return valEscaped ? normalizeEnum(unescape(valStart, valEnd), fallback, allowed)
                : normalizeSlice(s, valStart, valEnd, fallback, allowed);
    }

    static String normalizeEnum(String raw, String fallback, String... allowed) {
        return raw == null ? fallback : normalizeSlice(raw, 0, raw.length(), fallback, allowed);
    }

    private static String normalizeSlice(String raw, int start, int end, String fallback, String... allowed) {
        while (start < end && raw.charAt(start) <= ' ') start++;
        while (end > start && raw.charAt(end - 1) <= ' ') end--;
        int n = end - start;
        for (String a : allowed) {
            if (a.length() == n && raw.regionMatches(true, start, a, 0, n)) return a;
        }
        return fallback;
    }

    private String unescape(int start, int end) {
        StringBuilder sb = new StringBuilder(end - start);
        for (int i = start; i < end; i++) {
            char c = s.charAt(i);
            if (c != '\\') { sb.append(c); continue; }
            char e = s.charAt(++i);
            switch (e) {
                case '"': case '\\': case '/': sb.append(e); break;
                case 'b': sb.append('\b'); break;
                case 'f': sb.append('\f'); break;
                case 'n': sb.append('\n'); break;
                case 'r': sb.append('\r'); break;
                case 't': sb.append('\t'); break;
                case 'u':
                    sb.append((char) ((hexVal(s.charAt(i + 1)) << 12) | (hexVal(s.charAt(i + 2)) << 8)
                            | (hexVal(s.charAt(i + 3)) << 4) | hexVal(s.charAt(i + 4))));
                    i += 4;
                    break;
                default: throw new BadJson("esc");
            }
        }
        return sb.toString();
    }

    private static int hexVal(char c) {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
        if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
        return -1;
    }

    static long parseLongTrimmed(String s, long fallback) {
        if (s == null) return fallback;
        int i = 0, end = s.length();
        while (i < end && s.charAt(i) <= ' ') i++;
        while (end > i && s.charAt(end - 1) <= ' ') end--;
        if (i >= end) return fallback;
        boolean neg = false;
        char c0 = s.charAt(i);
        if (c0 == '-') { neg = true; i++; } else if (c0 == '+') i++;
        if (i >= end) return fallback;
        long acc = 0L;
        int digits = 0;
        while (i < end) {
            char c = s.charAt(i++);
            if (c < '0' || c > '9') return fallback;
            if (++digits > 18) {
                try { return Long.parseLong(s.trim()); } catch (NumberFormatException e) { return fallback; }
            }
            acc = acc * 10L + (c - '0');
        }
        return neg ? -acc : acc;
    }

    static String trimSlice(String s, int from, int to) {
        while (from < to && s.charAt(from) <= ' ') from++;
        while (to > from && s.charAt(to - 1) <= ' ') to--;
        return from >= to ? "" : (from == 0 && to == s.length() ? s : s.substring(from, to));
    }
}
