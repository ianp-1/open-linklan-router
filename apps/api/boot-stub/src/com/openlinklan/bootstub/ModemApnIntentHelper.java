package com.openlinklan.bootstub;

final class ModemApnIntentHelper {
    static final int MIN_AUTH_TYPE = 0;
    static final int MAX_AUTH_TYPE = 3;
    static final int MIN_PORT = 1;
    static final int MAX_PORT = 65535;
    static final int MCC_LEN = 3;
    static final int MIN_MNC_LEN = 2;
    static final int MAX_MNC_LEN = 3;

    static final class NumericParts {
        final String numeric, mcc, mnc;
        NumericParts(String numeric, String mcc, String mnc) { this.numeric = numeric; this.mcc = mcc; this.mnc = mnc; }
    }

    private ModemApnIntentHelper() {}

    static int parseSlotJson(String json) {
        long slot = parseRequiredNonNegativeIntField(json, "slot");
        if (slot != 0L && slot != 1L) throw new IllegalArgumentException("slot must be 0 or 1");
        return (int) slot;
    }

    static long parseApnIdJson(String json) {
        long id = parseRequiredNonNegativeIntField(json, "id");
        if (id <= 0L) throw new IllegalArgumentException("id must be positive");
        return id;
    }

    static boolean hasPassword(String password) { return password != null && !password.isEmpty(); }
    static boolean isValidAuthType(int authType) { return authType >= MIN_AUTH_TYPE && authType <= MAX_AUTH_TYPE; }
    static Integer normalizeAuthTypeOrNull(int authType) { return isValidAuthType(authType) ? Integer.valueOf(authType) : null; }
    static boolean isValidPort(int port) { return port >= MIN_PORT && port <= MAX_PORT; }
    static String emptyToNull(String value) { return (value == null || value.isEmpty()) ? null : value; }
    static boolean isValidMcc(String mcc) { return mcc != null && mcc.length() == MCC_LEN && isAsciiDigits(mcc); }
    static boolean isValidMnc(String mnc) { return mnc != null && mnc.length() >= MIN_MNC_LEN && mnc.length() <= MAX_MNC_LEN && isAsciiDigits(mnc); }

    static int requireValidAuthType(int authType) {
        if (!isValidAuthType(authType)) throw new IllegalArgumentException("auth_type must be 0..3");
        return authType;
    }

    static Integer parseApnPort(String raw) {
        if (raw == null) return null;
        String trimmed = raw.trim();
        if (!isAsciiDigits(trimmed)) return null;
        try {
            int val = Integer.parseInt(trimmed);
            return isValidPort(val) ? Integer.valueOf(val) : null;
        } catch (NumberFormatException ignored) {
            return null;
        }
    }

    static String formatPortForColumn(int port) {
        if (!isValidPort(port)) throw new IllegalArgumentException("port must be 1..65535");
        return Integer.toString(port);
    }

    static NumericParts resolveNumericOverride(String mccRaw, String mncRaw, String fallbackNumeric) {
        String mcc = mccRaw == null ? "" : mccRaw.trim();
        String mnc = mncRaw == null ? "" : mncRaw.trim();
        if (isValidMcc(mcc) && isValidMnc(mnc)) return new NumericParts(mcc + mnc, mcc, mnc);
        if (fallbackNumeric != null) {
            String fb = fallbackNumeric.trim();
            if (fb.length() >= MCC_LEN + MIN_MNC_LEN && fb.length() <= MCC_LEN + MAX_MNC_LEN && isAsciiDigits(fb)) {
                return new NumericParts(fb, fb.substring(0, MCC_LEN), fb.substring(MCC_LEN));
            }
        }
        return null;
    }

    static boolean isAsciiDigits(String s) {
        if (s == null || s.isEmpty()) return false;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c < '0' || c > '9') return false;
        }
        return true;
    }

    private static long parseRequiredNonNegativeIntField(String json, String fieldName) {
        if (json == null) throw new IllegalArgumentException("json must not be null");
        String s = json.trim();
        if (s.length() < 2 || s.charAt(0) != '{' || s.charAt(s.length() - 1) != '}') {
            throw new IllegalArgumentException("json must be an object");
        }
        int idx = 1, end = s.length() - 1;
        boolean found = false;
        long result = 0L;
        while (true) {
            idx = skipWs(s, idx, end);
            if (idx >= end) break;
            if (s.charAt(idx) != '"') throw new IllegalArgumentException("expected JSON key string");
            int keyEnd = findStringEnd(s, idx + 1, end);
            String key = unescapeSimple(s.substring(idx + 1, keyEnd));
            idx = skipWs(s, keyEnd + 1, end);
            if (idx >= end || s.charAt(idx) != ':') throw new IllegalArgumentException("expected ':' after key");
            idx = skipWs(s, idx + 1, end);
            int valEnd = findValueEnd(s, idx, end);
            if (fieldName.equals(key)) {
                if (found) throw new IllegalArgumentException("duplicate field: " + fieldName);
                String rawVal = s.substring(idx, valEnd).trim();
                if (!isAsciiDigits(rawVal)) throw new IllegalArgumentException(fieldName + " must be a non-negative integer");
                try { result = Long.parseLong(rawVal); }
                catch (NumberFormatException e) { throw new IllegalArgumentException(fieldName + " out of range"); }
                found = true;
            }
            idx = skipWs(s, valEnd, end);
            if (idx >= end) break;
            if (s.charAt(idx) != ',') throw new IllegalArgumentException("expected ',' between JSON fields");
            idx = skipWs(s, idx + 1, end);
            if (idx >= end) throw new IllegalArgumentException("trailing comma in JSON object");
        }
        if (!found) throw new IllegalArgumentException("missing field: " + fieldName);
        return result;
    }

    private static int skipWs(String s, int idx, int end) {
        while (idx < end) {
            char c = s.charAt(idx);
            if (c == ' ' || c == '\t' || c == '\r' || c == '\n') idx++;
            else break;
        }
        return idx;
    }

    private static int findStringEnd(String s, int i, int end) {
        while (i < end) {
            char c = s.charAt(i);
            if (c == '\\') i += 2;
            else if (c == '"') return i;
            else i++;
        }
        throw new IllegalArgumentException("unterminated JSON string");
    }

    private static String unescapeSimple(String raw) {
        if (raw.indexOf('\\') < 0) return raw;
        StringBuilder sb = new StringBuilder(raw.length());
        for (int i = 0; i < raw.length(); i++) {
            char c = raw.charAt(i);
            sb.append((c == '\\' && i + 1 < raw.length()) ? raw.charAt(++i) : c);
        }
        return sb.toString();
    }

    private static int findValueEnd(String s, int start, int end) {
        if (start >= end) throw new IllegalArgumentException("missing JSON value");
        char first = s.charAt(start);
        if (first == '"') return findStringEnd(s, start + 1, end) + 1;
        if (first == '{' || first == '[') {
            int depth = 0, i = start;
            while (i < end) {
                char c = s.charAt(i);
                if (c == '"') { i = findStringEnd(s, i + 1, end) + 1; continue; }
                if (c == '{' || c == '[') depth++;
                else if (c == '}' || c == ']') { if (--depth == 0) return i + 1; }
                i++;
            }
            throw new IllegalArgumentException("unterminated nested JSON value");
        }
        int i = start;
        while (i < end && s.charAt(i) != ',') i++;
        return i;
    }
}
