package com.openlinklan.bootstub;

import java.util.ArrayList;
import java.util.List;
import java.util.Objects;

public final class SoftApIntentMapperTest {
    private static final int BAND_2G = 1;
    private static final int BAND_5G = 2;
    private static final int SEC_OPEN = 0;
    private static final int SEC_WPA2 = 1;
    private static final int SEC_WPA3_TRANSITION = 2;
    private static final int SEC_WPA3 = 3;

    private static final SoftApIntentMapper.Constants CONSTANTS = new SoftApIntentMapper.Constants(
            BAND_2G, BAND_5G, SEC_OPEN, SEC_WPA2, SEC_WPA3_TRANSITION, SEC_WPA3);

    private static final class RecordingBuilder implements SoftApIntentMapper.BuilderTarget {
        String ssid;
        boolean setBandCalled;
        int band;
        boolean setChannelCalled;
        int channel;
        int channelBand;
        boolean hidden;
        int maxClients;
        String passphrase;
        int securityType = -1;
        boolean autoShutdownEnabled;
        long shutdownTimeoutMillis = -1L;
        boolean apIsolate;

        boolean throwNoSetChannel;
        boolean throwNoAutoShutdown;
        boolean throwNoTimeout;
        boolean throwNoApIsolate;
        boolean rejectWpa3;

        @Override
        public void setSsid(String ssid) {
            this.ssid = ssid;
        }

        @Override
        public void setBand(int band) {
            this.setBandCalled = true;
            this.band = band;
        }

        @Override
        public void setChannel(int channel, int band) throws Exception {
            if (throwNoSetChannel) {
                throw new NoSuchMethodException("setChannel");
            }
            this.setChannelCalled = true;
            this.channel = channel;
            this.channelBand = band;
        }

        @Override
        public void setHiddenSsid(boolean hidden) {
            this.hidden = hidden;
        }

        @Override
        public void setMaxNumberOfClients(int maxClients) {
            this.maxClients = maxClients;
        }

        @Override
        public void setPassphrase(String passphrase, int securityType) {
            if (rejectWpa3 && (securityType == SEC_WPA3 || securityType == SEC_WPA3_TRANSITION)) {
                throw new IllegalArgumentException("WPA3 unsupported");
            }
            this.passphrase = passphrase;
            this.securityType = securityType;
        }

        @Override
        public void setClientIsolationEnabled(boolean enabled) throws Exception {
            if (throwNoApIsolate) {
                throw new NoSuchMethodException("setClientIsolationEnabled");
            }
            this.apIsolate = enabled;
        }

        @Override
        public void setAutoShutdownEnabled(boolean enabled) throws Exception {
            if (throwNoAutoShutdown) {
                throw new NoSuchMethodException("setAutoShutdownEnabled");
            }
            this.autoShutdownEnabled = enabled;
        }

        @Override
        public void setShutdownTimeoutMillis(long timeoutMillis) throws Exception {
            if (throwNoTimeout) {
                throw new NoSuchMethodException("setShutdownTimeoutMillis");
            }
            this.shutdownTimeoutMillis = timeoutMillis;
        }
    }

    private static final class RecordingWifi implements SoftApIntentMapper.WifiTarget {
        boolean setCountryCodeCalled;
        String countryCode;
        boolean throwNoMethod;

        @Override
        public void setCountryCode(String countryCode) throws Exception {
            if (throwNoMethod) {
                throw new NoSuchMethodException("setCountryCode");
            }
            this.setCountryCodeCalled = true;
            this.countryCode = countryCode;
        }
    }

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

    private static void testChannelSelection() throws Exception {
        // 2.4 GHz channel 6 -> setChannel(6, BAND_2G), setBand NOT called
        SoftApIntentMapper.Spec s2g = SoftApIntentMapper.fromExtras(
                CONSTANTS, "TestAP", "Secret1234", "wpa2", "dual", 6, false, 10, 0, null);
        RecordingBuilder b2g = new RecordingBuilder();
        RecordingWifi w2g = new RecordingWifi();
        List<String> warns2g = new ArrayList<>();
        SoftApIntentMapper.apply(s2g, b2g, w2g, warns2g::add);
        assertTrue(b2g.setChannelCalled, "ch 6 should call setChannel");
        assertTrue(!b2g.setBandCalled, "ch 6 should not call setBand");
        assertEq(6, b2g.channel, "ch 6 channel");
        assertEq(BAND_2G, b2g.channelBand, "ch 6 band2g");
        assertTrue(warns2g.isEmpty(), "ch 6 should emit no warnings");

        // Boundary 2.4 GHz channel 14
        SoftApIntentMapper.Spec s14 = SoftApIntentMapper.fromExtras(
                CONSTANTS, "TestAP", "Secret1234", "wpa2", "5ghz", 14, false, 10, 0, null);
        assertEq(BAND_2G, s14.channelBand, "ch 14 band2g");

        // 5 GHz channel 149 -> setChannel(149, BAND_5G), setBand NOT called
        SoftApIntentMapper.Spec s5g = SoftApIntentMapper.fromExtras(
                CONSTANTS, "TestAP", "Secret1234", "wpa2", "5ghz", 149, true, 16, 0, null);
        RecordingBuilder b5g = new RecordingBuilder();
        SoftApIntentMapper.apply(s5g, b5g, new RecordingWifi(), msg -> { });
        assertTrue(b5g.setChannelCalled, "ch 149 should call setChannel");
        assertTrue(!b5g.setBandCalled, "ch 149 should not call setBand");
        assertEq(149, b5g.channel, "ch 149 channel");
        assertEq(BAND_5G, b5g.channelBand, "ch 149 band5g");
        assertTrue(b5g.hidden, "hidden flag");
        assertEq(16, b5g.maxClients, "maxClients");

        // Auto channel (0) -> setBand called, setChannel NOT called
        for (String[] pair : new String[][]{{"2.4ghz", "1"}, {"5ghz", "2"}, {"dual", "3"}}) {
            SoftApIntentMapper.Spec sa = SoftApIntentMapper.fromExtras(
                    CONSTANTS, "AutoAP", "Secret1234", "wpa2", pair[0], 0, false, 8, 0, null);
            RecordingBuilder ba = new RecordingBuilder();
            SoftApIntentMapper.apply(sa, ba, new RecordingWifi(), msg -> { });
            assertTrue(!ba.setChannelCalled, "ch 0 should not call setChannel for " + pair[0]);
            assertTrue(ba.setBandCalled, "ch 0 should call setBand for " + pair[0]);
            assertEq(Integer.parseInt(pair[1]), ba.band, "band for " + pair[0]);
        }

        // NoSuchMethodException fallback from setChannel -> setBand + warning
        RecordingBuilder bfb = new RecordingBuilder();
        bfb.throwNoSetChannel = true;
        List<String> warnsFb = new ArrayList<>();
        SoftApIntentMapper.apply(s5g, bfb, new RecordingWifi(), warnsFb::add);
        assertTrue(!bfb.setChannelCalled, "fallback should not record setChannel");
        assertTrue(bfb.setBandCalled, "fallback should call setBand");
        assertEq(BAND_5G, bfb.band, "fallback band");
        assertEq(1, warnsFb.size(), "fallback must log warning");
        assertTrue(warnsFb.get(0).contains("setChannel"), "warning should mention setChannel");
    }

    private static void testSecurityModes() throws Exception {
        // open -> null passphrase even when non-empty string supplied
        SoftApIntentMapper.Spec sOpen = SoftApIntentMapper.fromExtras(
                CONSTANTS, "OpenAP", "IgnoredPass123", "open", "5ghz", 0, false, 10, 0, null);
        RecordingBuilder bOpen = new RecordingBuilder();
        SoftApIntentMapper.apply(sOpen, bOpen, new RecordingWifi(), msg -> { });
        assertEq(SEC_OPEN, bOpen.securityType, "open security type");
        assertEq(null, bOpen.passphrase, "open passphrase must be null");

        // wpa2
        SoftApIntentMapper.Spec sWpa2 = SoftApIntentMapper.fromExtras(
                CONSTANTS, "Wpa2AP", "Secret1234", "wpa2", "5ghz", 0, false, 10, 0, null);
        RecordingBuilder bWpa2 = new RecordingBuilder();
        SoftApIntentMapper.apply(sWpa2, bWpa2, new RecordingWifi(), msg -> { });
        assertEq(SEC_WPA2, bWpa2.securityType, "wpa2 security type");
        assertEq("Secret1234", bWpa2.passphrase, "wpa2 passphrase");

        // wpa2_wpa3 -> SECURITY_TYPE_WPA3_SAE_TRANSITION
        SoftApIntentMapper.Spec sTrans = SoftApIntentMapper.fromExtras(
                CONSTANTS, "TransAP", "Secret1234", "wpa2_wpa3", "5ghz", 0, false, 10, 0, null);
        RecordingBuilder bTrans = new RecordingBuilder();
        SoftApIntentMapper.apply(sTrans, bTrans, new RecordingWifi(), msg -> { });
        assertEq(SEC_WPA3_TRANSITION, bTrans.securityType, "wpa2_wpa3 security type");
        assertEq("Secret1234", bTrans.passphrase, "wpa2_wpa3 passphrase");

        // wpa3 -> SECURITY_TYPE_WPA3_SAE
        SoftApIntentMapper.Spec sWpa3 = SoftApIntentMapper.fromExtras(
                CONSTANTS, "Wpa3AP", "Secret1234", "wpa3", "5ghz", 0, false, 10, 0, null);
        RecordingBuilder bWpa3 = new RecordingBuilder();
        SoftApIntentMapper.apply(sWpa3, bWpa3, new RecordingWifi(), msg -> { });
        assertEq(SEC_WPA3, bWpa3.securityType, "wpa3 security type");
        assertEq("Secret1234", bWpa3.passphrase, "wpa3 passphrase");

        // legacy null security_type infers from passphrase length
        SoftApIntentMapper.Spec sLegWpa2 = SoftApIntentMapper.fromExtras(
                CONSTANTS, "LegAP", "Secret1234", null, "5ghz", 0, false, 10, 0, null);
        assertEq(SEC_WPA2, sLegWpa2.securityTypeConst, "legacy wpa2 inferred");
        assertEq("Secret1234", sLegWpa2.effectivePassphrase, "legacy wpa2 pass");

        SoftApIntentMapper.Spec sLegOpen = SoftApIntentMapper.fromExtras(
                CONSTANTS, "LegAP", "short", null, "5ghz", 0, false, 10, 0, null);
        assertEq(SEC_OPEN, sLegOpen.securityTypeConst, "legacy open inferred");
        assertEq(null, sLegOpen.effectivePassphrase, "legacy open pass null");

        // non-open with short passphrase downgrades safely with warning
        SoftApIntentMapper.Spec sDown = SoftApIntentMapper.fromExtras(
                CONSTANTS, "DownAP", "1234", "wpa3", "5ghz", 0, false, 10, 0, null);
        RecordingBuilder bDown = new RecordingBuilder();
        List<String> warnsDown = new ArrayList<>();
        SoftApIntentMapper.apply(sDown, bDown, new RecordingWifi(), warnsDown::add);
        assertEq(SEC_OPEN, bDown.securityType, "short wpa3 downgraded to open");
        assertEq(null, bDown.passphrase, "downgraded pass null");
        assertEq(1, warnsDown.size(), "downgrade logs warning");
    }

    private static void testAutoShutdown() throws Exception {
        SoftApIntentMapper.Spec s0 = SoftApIntentMapper.fromExtras(
                CONSTANTS, "AP", "Secret1234", "wpa2", "5ghz", 0, false, 10, 0, null);
        RecordingBuilder b0 = new RecordingBuilder();
        SoftApIntentMapper.apply(s0, b0, new RecordingWifi(), msg -> { });
        assertEq(false, b0.autoShutdownEnabled, "0 min disables auto shutdown");
        assertEq(0L, b0.shutdownTimeoutMillis, "0 min timeout millis");

        SoftApIntentMapper.Spec s30 = SoftApIntentMapper.fromExtras(
                CONSTANTS, "AP", "Secret1234", "wpa2", "5ghz", 0, false, 10, 30, null);
        RecordingBuilder b30 = new RecordingBuilder();
        SoftApIntentMapper.apply(s30, b30, new RecordingWifi(), msg -> { });
        assertEq(true, b30.autoShutdownEnabled, "30 min enables auto shutdown");
        assertEq(1_800_000L, b30.shutdownTimeoutMillis, "30 min timeout millis");

        SoftApIntentMapper.Spec sNeg = SoftApIntentMapper.fromExtras(
                CONSTANTS, "AP", "Secret1234", "wpa2", "5ghz", 0, false, 10, -5, null);
        assertEq(false, sNeg.autoShutdownEnabled, "negative clamped to disabled");
        assertEq(0L, sNeg.shutdownTimeoutMillis, "negative clamped to 0ms");

        RecordingBuilder bMissing = new RecordingBuilder();
        bMissing.throwNoAutoShutdown = true;
        bMissing.throwNoTimeout = true;
        List<String> warns = new ArrayList<>();
        SoftApIntentMapper.apply(s30, bMissing, new RecordingWifi(), warns::add);
        assertEq(2, warns.size(), "missing auto shutdown methods log warnings");
    }

    private static void testCountryCodeAndClamping() throws Exception {
        SoftApIntentMapper.Spec sValid = SoftApIntentMapper.fromExtras(
                CONSTANTS, "AP", "Secret1234", "wpa2", "5ghz", 0, false, 0, 0, "US");
        RecordingBuilder bValid = new RecordingBuilder();
        RecordingWifi wValid = new RecordingWifi();
        SoftApIntentMapper.apply(sValid, bValid, wValid, msg -> { });
        assertTrue(wValid.setCountryCodeCalled, "US should call setCountryCode");
        assertEq("US", wValid.countryCode, "country code US");
        assertEq(1, bValid.maxClients, "maxClients clamped min 1");

        for (String invalid : new String[]{"us!", "us", "USA", "U", "", null, "U1", " US"}) {
            SoftApIntentMapper.Spec sInv = SoftApIntentMapper.fromExtras(
                    CONSTANTS, "AP", "Secret1234", "wpa2", "5ghz", 0, false, 99, 0, invalid);
            RecordingBuilder bInv = new RecordingBuilder();
            RecordingWifi wInv = new RecordingWifi();
            SoftApIntentMapper.apply(sInv, bInv, wInv, msg -> { });
            assertTrue(!wInv.setCountryCodeCalled, "invalid country code must skip: " + invalid);
            assertEq(32, bInv.maxClients, "maxClients clamped max 32");
        }

        RecordingWifi wMissing = new RecordingWifi();
        wMissing.throwNoMethod = true;
        List<String> warns = new ArrayList<>();
        SoftApIntentMapper.applyCountryCode(sValid, wMissing, warns::add);
        assertEq(1, warns.size(), "missing setCountryCode logs warning");
    }

    private static void testApIsolateAndWpa3Fallback() throws Exception {
        SoftApIntentMapper.Spec sIso = SoftApIntentMapper.fromExtras(
                CONSTANTS, "GuestAP", "Secret1234", "wpa3", "5ghz", 149, false, 8, 0, "US", true);
        RecordingBuilder bIso = new RecordingBuilder();
        bIso.rejectWpa3 = true;
        List<String> warns = new ArrayList<>();
        SoftApIntentMapper.apply(sIso, bIso, new RecordingWifi(), warns::add);
        assertTrue(bIso.apIsolate, "ap_isolate should be forwarded");
        assertEq(SEC_WPA2, bIso.securityType, "unsupported WPA3 should fall back to WPA2");
        assertEq(1, warns.size(), "WPA3 fallback should log warning");

        RecordingBuilder bNoIso = new RecordingBuilder();
        bNoIso.throwNoApIsolate = true;
        List<String> isoWarns = new ArrayList<>();
        SoftApIntentMapper.apply(sIso, bNoIso, new RecordingWifi(), isoWarns::add);
        assertEq(1, isoWarns.size(), "missing client isolation setter should warn gracefully");
    }

    public static void main(String[] args) throws Exception {
        testChannelSelection();
        testSecurityModes();
        testAutoShutdown();
        testCountryCodeAndClamping();
        testApIsolateAndWpa3Fallback();
        System.out.println("SoftApIntentMapperTest: ALL PASSED");
    }
}
