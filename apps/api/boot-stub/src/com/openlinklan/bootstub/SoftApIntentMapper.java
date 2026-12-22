package com.openlinklan.bootstub;

final class SoftApIntentMapper {
    static final int MIN_MAX_CLIENTS = 1;
    static final int MAX_MAX_CLIENTS = 32;
    static final int MAX_2GHZ_CHANNEL = 14;
    static final int MIN_PASSPHRASE_LEN = 8;

    static final class Constants {
        final int band2g, band5g, secOpen, secWpa2, secWpa3Transition, secWpa3;

        Constants(int band2g, int band5g, int secOpen, int secWpa2, int secWpa3Transition, int secWpa3) {
            this.band2g = band2g;
            this.band5g = band5g;
            this.secOpen = secOpen;
            this.secWpa2 = secWpa2;
            this.secWpa3Transition = secWpa3Transition;
            this.secWpa3 = secWpa3;
        }
    }

    static final class Spec {
        final String ssid, bandStr, effectivePassphrase, countryCode;
        final int band, securityTypeConst, channel, channelBand, maxClients, secWpa2Const;
        final boolean securityDowngraded, useSetChannel, hidden, autoShutdownEnabled, apIsolate;
        final long shutdownTimeoutMillis;

        Spec(
                String ssid, String bandStr, int band, int securityTypeConst, String effectivePassphrase,
                boolean securityDowngraded, boolean useSetChannel, int channel, int channelBand,
                boolean hidden, int maxClients, boolean autoShutdownEnabled, long shutdownTimeoutMillis,
                String countryCode, boolean apIsolate, int secWpa2Const) {
            this.ssid = ssid;
            this.bandStr = bandStr;
            this.band = band;
            this.securityTypeConst = securityTypeConst;
            this.effectivePassphrase = effectivePassphrase;
            this.securityDowngraded = securityDowngraded;
            this.useSetChannel = useSetChannel;
            this.channel = channel;
            this.channelBand = channelBand;
            this.hidden = hidden;
            this.maxClients = maxClients;
            this.autoShutdownEnabled = autoShutdownEnabled;
            this.shutdownTimeoutMillis = shutdownTimeoutMillis;
            this.countryCode = countryCode;
            this.apIsolate = apIsolate;
            this.secWpa2Const = secWpa2Const;
        }
    }

    interface BuilderTarget {
        void setSsid(String ssid) throws Exception;
        void setBand(int band) throws Exception;
        void setChannel(int channel, int band) throws Exception;
        void setHiddenSsid(boolean hidden) throws Exception;
        void setMaxNumberOfClients(int maxClients) throws Exception;
        void setPassphrase(String passphrase, int securityType) throws Exception;
        void setAutoShutdownEnabled(boolean enabled) throws Exception;
        void setShutdownTimeoutMillis(long timeoutMillis) throws Exception;
        default void setClientIsolationEnabled(boolean enabled) throws Exception {}
    }

    interface WifiTarget { void setCountryCode(String countryCode) throws Exception; }
    interface WarningLogger { void warn(String message); }
    private interface OptionalCall { void run() throws Exception; }

    private SoftApIntentMapper() {}

    static Spec fromExtras(
            Constants c, String ssid, String passphrase, String securityTypeStr, String bandStr,
            int channel, boolean hidden, int maxClients, int autoShutdownMinutes, String countryCodeRaw) {
        return fromExtras(c, ssid, passphrase, securityTypeStr, bandStr, channel, hidden,
                maxClients, autoShutdownMinutes, countryCodeRaw, false);
    }

    static Spec fromExtras(
            Constants c, String ssid, String passphrase, String securityTypeStr, String bandStr,
            int channel, boolean hidden, int maxClients, int autoShutdownMinutes,
            String countryCodeRaw, boolean apIsolate) {
        int band = resolveBand(c, bandStr);
        int requestedSec = resolveSecurityType(c, securityTypeStr, passphrase);
        String effectivePassphrase = null;
        int securityTypeConst = c.secOpen;
        boolean securityDowngraded = false;
        if (requestedSec != c.secOpen) {
            if (passphrase != null && passphrase.length() >= MIN_PASSPHRASE_LEN) {
                securityTypeConst = requestedSec;
                effectivePassphrase = passphrase;
            } else {
                securityDowngraded = true;
            }
        }
        boolean useSetChannel = channel > 0;
        int safeChannel = useSetChannel ? channel : 0;
        int safeMinutes = Math.max(0, autoShutdownMinutes);
        return new Spec(
                ssid, bandStr, band, securityTypeConst, effectivePassphrase, securityDowngraded,
                useSetChannel, safeChannel, safeChannel <= MAX_2GHZ_CHANNEL ? c.band2g : c.band5g,
                hidden, Math.max(MIN_MAX_CLIENTS, Math.min(MAX_MAX_CLIENTS, maxClients)),
                safeMinutes > 0, safeMinutes * 60_000L,
                isValidCountryCode(countryCodeRaw) ? countryCodeRaw : null, apIsolate, c.secWpa2);
    }

    static void applyBuilder(Spec spec, BuilderTarget builder, WarningLogger logger) throws Exception {
        if (spec.securityDowngraded && logger != null) {
            logger.warn("non-open security_type missing valid 8+ char passphrase; falling back to open");
        }
        builder.setSsid(spec.ssid);
        if (spec.useSetChannel) {
            try {
                builder.setChannel(spec.channel, spec.channelBand);
            } catch (NoSuchMethodException e) {
                if (logger != null) logger.warn("SoftApConfiguration.Builder.setChannel unavailable; falling back to setBand");
                builder.setBand(spec.band);
            }
        } else {
            builder.setBand(spec.band);
        }
        builder.setHiddenSsid(spec.hidden);
        builder.setMaxNumberOfClients(spec.maxClients);
        try {
            builder.setPassphrase(spec.effectivePassphrase, spec.securityTypeConst);
        } catch (IllegalArgumentException e) {
            if (spec.effectivePassphrase != null && spec.securityTypeConst != spec.secWpa2Const) {
                if (logger != null) logger.warn("security_type=" + spec.securityTypeConst + " unsupported on API 30; falling back to WPA2");
                builder.setPassphrase(spec.effectivePassphrase, spec.secWpa2Const);
            } else {
                throw e;
            }
        }
        tryOptional(() -> builder.setClientIsolationEnabled(spec.apIsolate), logger, "SoftApConfiguration.Builder client isolation setter unavailable");
        tryOptional(() -> builder.setAutoShutdownEnabled(spec.autoShutdownEnabled), logger, "SoftApConfiguration.Builder.setAutoShutdownEnabled unavailable");
        tryOptional(() -> builder.setShutdownTimeoutMillis(spec.shutdownTimeoutMillis), logger, "SoftApConfiguration.Builder.setShutdownTimeoutMillis unavailable");
    }

    private static void tryOptional(OptionalCall call, WarningLogger logger, String warnMsg) throws Exception {
        try {
            call.run();
        } catch (NoSuchMethodException e) {
            if (logger != null) logger.warn(warnMsg);
        }
    }

    static void applyCountryCode(Spec spec, WifiTarget wifi, WarningLogger logger) {
        if (spec.countryCode == null || wifi == null) return;
        try {
            wifi.setCountryCode(spec.countryCode);
        } catch (NoSuchMethodException e) {
            if (logger != null) logger.warn("WifiManager.setCountryCode unavailable");
        } catch (Exception e) {
            if (logger != null) logger.warn("WifiManager.setCountryCode(" + spec.countryCode + ") failed: " + e.getMessage());
        }
    }

    static void apply(Spec spec, BuilderTarget builder, WifiTarget wifi, WarningLogger logger) throws Exception {
        applyBuilder(spec, builder, logger);
        applyCountryCode(spec, wifi, logger);
    }

    static int resolveBand(Constants c, String bandStr) {
        if ("2.4ghz".equalsIgnoreCase(bandStr)) return c.band2g;
        if ("dual".equalsIgnoreCase(bandStr)) return c.band2g | c.band5g;
        return c.band5g;
    }

    static int resolveSecurityType(Constants c, String securityTypeStr, String passphrase) {
        if (securityTypeStr != null) {
            String normalized = securityTypeStr.trim().toLowerCase();
            if ("open".equals(normalized)) return c.secOpen;
            if ("wpa2".equals(normalized)) return c.secWpa2;
            if ("wpa2_wpa3".equals(normalized)) return c.secWpa3Transition;
            if ("wpa3".equals(normalized)) return c.secWpa3;
        }
        return (passphrase != null && passphrase.length() >= MIN_PASSPHRASE_LEN) ? c.secWpa2 : c.secOpen;
    }

    static boolean isValidCountryCode(String code) {
        if (code == null || code.length() != 2) return false;
        char a = code.charAt(0), b = code.charAt(1);
        return a >= 'A' && a <= 'Z' && b >= 'A' && b <= 'Z';
    }
}
