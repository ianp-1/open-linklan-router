package com.openlinklan.bootstub;

import java.util.Objects;

public final class ModemApnIntentHelperTest {
    private static void assertEq(Object expected, Object actual, String msg) {
        if (!Objects.equals(expected, actual)) {
            throw new AssertionError(msg + ": expected=" + expected + " actual=" + actual);
        }
    }

    private static void assertTrue(boolean cond, String msg) {
        if (!cond) {
            throw new AssertionError(msg);
        }
    }

    private static void assertThrows(Runnable action, String msg) {
        try {
            action.run();
        } catch (IllegalArgumentException expected) {
            return;
        }
        throw new AssertionError("expected IllegalArgumentException: " + msg);
    }

    private static void testParseSlotJson() {
        assertEq(0, ModemApnIntentHelper.parseSlotJson("{\"slot\":0}"), "slot 0");
        assertEq(1, ModemApnIntentHelper.parseSlotJson(" { \"slot\" : 1 } "), "slot 1 with ws");
        assertEq(1, ModemApnIntentHelper.parseSlotJson("{\"note\":\"a,b\",\"slot\":1,\"extra\":{}}"), "slot with extras");
        assertEq(0, ModemApnIntentHelper.parseSlotJson("{\"nested\":{\"slot\":1},\"slot\":0}"), "nested ignored");

        for (String bad : new String[]{
                null,
                "",
                "[]",
                "{}",
                "{\"slot\":-1}",
                "{\"slot\":2}",
                "{\"slot\":1.5}",
                "{\"slot\":\"1\"}",
                "{\"slot\":null}",
                "{\"slot\":0,}",
                "{\"slot\":0,\"slot\":1}",
                "{\"slot\":0",
                "{\"other\":1}"
        }) {
            assertThrows(() -> ModemApnIntentHelper.parseSlotJson(bad), "bad slot json: " + bad);
        }
    }

    private static void testParseApnIdJson() {
        assertEq(1L, ModemApnIntentHelper.parseApnIdJson("{\"id\":1}"), "id 1");
        assertEq(42L, ModemApnIntentHelper.parseApnIdJson("{\"id\": 42, \"label\":\"x\"}"), "id 42");
        assertEq(9876543210L, ModemApnIntentHelper.parseApnIdJson("{\"id\":9876543210}"), "large id");

        for (String bad : new String[]{
                null,
                "{}",
                "{\"id\":0}",
                "{\"id\":-3}",
                "{\"id\":\"5\"}",
                "{\"id\":1.0}",
                "{\"id\":999999999999999999999}",
                "not-json"
        }) {
            assertThrows(() -> ModemApnIntentHelper.parseApnIdJson(bad), "bad id json: " + bad);
        }
    }

    private static void testAuthPasswordAndPort() {
        assertTrue(!ModemApnIntentHelper.hasPassword(null), "null password");
        assertTrue(!ModemApnIntentHelper.hasPassword(""), "empty password");
        assertTrue(ModemApnIntentHelper.hasPassword("s"), "non-empty password");

        for (int ok = 0; ok <= 3; ok++) {
            assertEq(Integer.valueOf(ok), ModemApnIntentHelper.normalizeAuthTypeOrNull(ok), "valid auth " + ok);
            assertEq(ok, ModemApnIntentHelper.requireValidAuthType(ok), "require auth " + ok);
        }
        for (int bad : new int[]{-1, 4, 99, 255}) {
            assertEq(null, ModemApnIntentHelper.normalizeAuthTypeOrNull(bad), "invalid auth null " + bad);
            final int b = bad;
            assertThrows(() -> ModemApnIntentHelper.requireValidAuthType(b), "invalid auth throws " + b);
        }

        assertEq(Integer.valueOf(1), ModemApnIntentHelper.parseApnPort("1"), "port min");
        assertEq(Integer.valueOf(8080), ModemApnIntentHelper.parseApnPort(" 8080 "), "port trimmed");
        assertEq(Integer.valueOf(65535), ModemApnIntentHelper.parseApnPort("65535"), "port max");
        for (String bad : new String[]{null, "", "  ", "0", "65536", "-1", "80a", "99999999999"}) {
            assertEq(null, ModemApnIntentHelper.parseApnPort(bad), "bad port: " + bad);
        }

        assertEq("8080", ModemApnIntentHelper.formatPortForColumn(8080), "format port");
        assertThrows(() -> ModemApnIntentHelper.formatPortForColumn(0), "port 0 rejected");
        assertThrows(() -> ModemApnIntentHelper.formatPortForColumn(65536), "port 65536 rejected");

        assertEq(null, ModemApnIntentHelper.emptyToNull(null), "emptyToNull null");
        assertEq(null, ModemApnIntentHelper.emptyToNull(""), "emptyToNull empty");
        assertEq("user", ModemApnIntentHelper.emptyToNull("user"), "emptyToNull value");
    }

    private static void testNumericOverride() {
        ModemApnIntentHelper.NumericParts over3 = ModemApnIntentHelper.resolveNumericOverride("310", "410", "00101");
        assertTrue(over3 != null, "override 3+3");
        assertEq("310410", over3.numeric, "numeric 310410");
        assertEq("310", over3.mcc, "mcc 310");
        assertEq("410", over3.mnc, "mnc 410");

        ModemApnIntentHelper.NumericParts over2 = ModemApnIntentHelper.resolveNumericOverride("001", "01", "310260");
        assertTrue(over2 != null, "override 3+2");
        assertEq("00101", over2.numeric, "numeric 00101");
        assertEq("001", over2.mcc, "mcc 001");
        assertEq("01", over2.mnc, "mnc 01");

        ModemApnIntentHelper.NumericParts fbOnlyMcc = ModemApnIntentHelper.resolveNumericOverride("310", null, "00101");
        assertTrue(fbOnlyMcc != null, "fallback when mnc missing");
        assertEq("00101", fbOnlyMcc.numeric, "fallback numeric");

        ModemApnIntentHelper.NumericParts fbBad = ModemApnIntentHelper.resolveNumericOverride("31a", "410", "310260");
        assertTrue(fbBad != null, "fallback when mcc invalid");
        assertEq("310260", fbBad.numeric, "fallback numeric on bad mcc");

        assertEq(null, ModemApnIntentHelper.resolveNumericOverride("31", "4", "123"), "null when both invalid");
    }

    public static void main(String[] args) {
        testParseSlotJson();
        testParseApnIdJson();
        testAuthPasswordAndPort();
        testNumericOverride();
        System.out.println("ModemApnIntentHelperTest: ALL PASSED");
    }
}
