package com.openlinklan.lcd;

import com.sun.net.httpserver.HttpServer;
import org.json.JSONObject;

import javax.imageio.ImageIO;
import java.io.File;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

import static com.openlinklan.lcd.LcdTestSupport.assertTrue;

/**
 * JVM tests for Wave 2 Desk Battery Care, Real USB-C Router Wattage, Thermal Governor
 * Profile/Stage parsing, Page 3 hold cycling, loopback HTTP actions, and Page 3 HUD rendering.
 */
final class LcdPowerThermalTests {
    private LcdPowerThermalTests() {}

    static void runAll(File fixturesDir, File outDir) throws Exception {
        testAdditiveStatusChargingAndThermalParsing(fixturesDir);
        testPage3HoldCycleAndPreservedOtherPageActions();
        testLoopbackPowerAndThermalHttpActions(outDir);
        testPage3PowerThermalRendering(outDir);
    }

    private static void testAdditiveStatusChargingAndThermalParsing(File fixturesDir) throws Exception {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        assertTrue(!s.hasRouterWatts(), "routerWatts must start unset (NaN)");
        assertTrue("auto".equals(s.getDisplayPowerProfile()), "default display power profile must be auto");
        assertTrue(!s.isThermalThrottled(), "default thermalStage must not be throttled");

        // Additive /api/status fields
        SseParser.applyStatusJson("{\"router_watts\":6.35,\"thermal_stage\":\"stage2\",\"power_profile\":\"balanced\"}", s);
        assertTrue(s.hasRouterWatts() && Math.abs(s.routerWatts - 6.35) < 0.01,
                "expected routerWatts=6.35, got " + s.routerWatts);
        assertTrue("stage2".equals(s.thermalStage) && s.isThermalThrottled(),
                "expected thermalStage=stage2, got " + s.thermalStage);
        assertTrue("balanced".equals(s.powerProfile) && "balanced".equals(s.getDisplayPowerProfile()),
                "expected powerProfile=balanced, got " + s.powerProfile);

        // Omitted and unknown enums preserve existing state safely
        SseParser.applyStatusJson("{\"version\":\"1.2.0\",\"thermal_stage\":\"stage99\",\"power_profile\":\"turbo\"}", s);
        assertTrue(Math.abs(s.routerWatts - 6.35) < 0.01, "omitted router_watts must preserve existing value");
        assertTrue("stage2".equals(s.thermalStage), "unknown thermal_stage must preserve existing value");
        assertTrue("balanced".equals(s.powerProfile), "unknown power_profile must preserve existing value");

        // Extended /api/power/charging fields
        SseParser.applyChargingJson("{\"enable_sc\":true,\"sc_tuisoc\":50,\"battery_pct\":50,"
                + "\"charging_state\":\"Capped\",\"charging_watts\":0.0,\"desk_preset\":\"desk_50\","
                + "\"top_up_active\":false,\"top_up_remaining_s\":0,\"router_watts\":5.8,"
                + "\"underpowered_hub\":true,\"pd_ready\":false}", s);
        assertTrue(s.enableSc && s.scTuisoc == 50 && "desk_50".equals(s.deskPreset)
                        && "desk_50".equals(s.getEffectiveDeskPreset()),
                "expected desk_50 preset");
        assertTrue(!s.topUpActive && s.topUpRemainingS == 0L, "expected topUpActive=false");
        assertTrue(Math.abs(s.getDisplayPowerWatts() - 5.8) < 0.01,
                "display watts must prefer router_watts even when battery is capped at 0.0W");
        assertTrue(s.underpoweredHub && !s.pdReady, "expected underpoweredHub=true, pdReady=false");

        // Top-up active payload
        SseParser.applyChargingJson("{\"enable_sc\":false,\"sc_tuisoc\":100,\"battery_pct\":72,"
                + "\"charging_state\":\"Charging\",\"charging_watts\":4.1,\"desk_preset\":\"off\","
                + "\"top_up_active\":true,\"top_up_remaining_s\":3240,\"router_watts\":9.2,"
                + "\"underpowered_hub\":false,\"pd_ready\":true}", s);
        assertTrue(!s.enableSc && s.topUpActive && s.topUpRemainingS == 3240L, "expected top-up active with 3240s");
        assertTrue(!s.underpoweredHub && s.pdReady, "expected pdReady=true, underpoweredHub=false");

        // Golden REST fixtures from contracts/fixtures/
        File chgFixture = new File(fixturesDir, "power-charging.json");
        File govFixture = new File(fixturesDir, "power-thermal-governor.json");
        File thermalsFixture = new File(fixturesDir, "power-thermals.json");
        assertTrue(chgFixture.isFile(), "missing power-charging.json fixture");
        assertTrue(govFixture.isFile(), "missing power-thermal-governor.json fixture");
        assertTrue(thermalsFixture.isFile(), "missing power-thermals.json fixture");

        LcdState fromFixtures = new LcdState();
        SseParser.applyThermalsJson(readUtf8(thermalsFixture), fromFixtures);
        assertTrue(Math.abs(fromFixtures.getThermalElevatedC() - 65.0) < 0.01
                        && Math.abs(fromFixtures.getThermalHotC() - 80.0) < 0.01
                        && fromFixtures.thermals.size() == 8
                        && Math.abs(fromFixtures.highestTempC - 53.6) < 0.01,
                "power-thermals.json fixture parse mismatch");
        assertTrue(Math.abs(LcdState.thermalBarScaleC(80.0) - 90.0) < 0.01,
                "default hot_c=80.0 bar scale must stay 90.0");
        assertTrue(Math.abs(LcdState.thermalBarScaleC(96.0) - 108.0) < 0.01,
                "custom hot_c=96.0 bar scale must scale dynamically to 108.0");

        // Dynamic thresholds & per-zone overrides from /api/power/thermals
        LcdState customTherm = new LcdState();
        SseParser.applyThermalsJson("{\"thresholds\":{\"elevated_c\":55.0,\"hot_c\":70.0},"
                + "\"highest_temp_c\":62.0,\"zones\":["
                + "{\"key\":\"mtktscpu\",\"label\":\"CPU\",\"temp_c\":62.0,\"elevated_c\":58.0,\"hot_c\":74.0,\"severity\":\"elevated\"},"
                + "{\"key\":\"mtktsbattery\",\"label\":\"Battery\",\"temp_c\":42.0,\"severity\":\"normal\"}]}",
                customTherm);
        assertTrue(Math.abs(customTherm.getThermalElevatedC() - 55.0) < 0.01
                        && Math.abs(customTherm.getThermalHotC() - 70.0) < 0.01,
                "global thermal thresholds must update from /api/power/thermals");
        assertTrue(Math.abs(customTherm.thermals.get(0).resolveElevatedC(55.0) - 58.0) < 0.01
                        && Math.abs(customTherm.thermals.get(0).resolveHotC(70.0, 58.0) - 74.0) < 0.01,
                "per-zone thermal thresholds must override global thresholds");
        assertTrue(Math.abs(customTherm.thermals.get(1).resolveElevatedC(55.0) - 55.0) < 0.01
                        && Math.abs(customTherm.thermals.get(1).resolveHotC(70.0, 55.0) - 70.0) < 0.01,
                "zones omitting thresholds must fall back to state thresholds");
        // Verify Power SSE frame seeds thresholds from first valid zone when top-level thresholds omitted
        LcdState sseTherm = new LcdState();
        SseParser.applySseFrame("77", "Power",
                "{\"type\":\"Power\",\"data\":{\"highest_temp_c\":72.0,\"thermals\":["
                        + "{\"key\":\"cpu\",\"label\":\"CPU\",\"temp_c\":72.0,\"elevated_c\":70.0,\"hot_c\":88.0,\"severity\":\"elevated\"},"
                        + "{\"key\":\"bat\",\"label\":\"Battery\",\"temp_c\":40.0,\"elevated_c\":45.0,\"hot_c\":55.0,\"severity\":\"normal\"}]}}",
                sseTherm);
        assertTrue(Math.abs(sseTherm.getThermalElevatedC() - 70.0) < 0.01
                        && Math.abs(sseTherm.getThermalHotC() - 88.0) < 0.01,
                "SSE Power frame must seed state thresholds from first valid zone, not overwrite with last zone");
        // M39: Inverted, equal, or non-positive thermal thresholds must be rejected (REST + Power SSE)
        SseParser.applyThermalsJson("{\"thresholds\":{\"elevated_c\":85.0,\"hot_c\":70.0},"
                + "\"zones\":[{\"key\":\"cpu\",\"label\":\"CPU\",\"temp_c\":60.0,\"elevated_c\":80.0,\"hot_c\":80.0,\"severity\":\"normal\"}]}",
                customTherm);
        assertTrue(Math.abs(customTherm.getThermalElevatedC() - 55.0) < 0.01
                        && Math.abs(customTherm.getThermalHotC() - 70.0) < 0.01,
                "inverted/equal REST thermal thresholds must not overwrite valid thresholds");
        SseParser.applySseFrame("78", "Power",
                "{\"type\":\"Power\",\"data\":{\"thresholds\":{\"elevated_c\":90.0,\"hot_c\":75.0},"
                        + "\"thermals\":[{\"key\":\"cpu\",\"label\":\"CPU\",\"temp_c\":60.0,\"elevated_c\":0.0,\"hot_c\":75.0,\"severity\":\"normal\"}]}}",
                sseTherm);
        assertTrue(Math.abs(sseTherm.getThermalElevatedC() - 70.0) < 0.01
                        && Math.abs(sseTherm.getThermalHotC() - 88.0) < 0.01,
                "inverted/non-positive Power SSE thermal thresholds must be rejected");
        // M40: Power SSE frame with enable_sc=true and omitted top_up_active must clear stale topUpActive
        LcdState topUpClear = new LcdState();
        topUpClear.topUpActive = true;
        topUpClear.topUpRemainingS = 1800L;
        topUpClear.enableSc = false;
        SseParser.applySseFrame("79", "Power",
                "{\"type\":\"Power\",\"data\":{\"enable_sc\":true,\"sc_tuisoc\":80}}",
                topUpClear);
        assertTrue(topUpClear.enableSc && !topUpClear.topUpActive && topUpClear.topUpRemainingS == 0L,
                "Power SSE enable_sc=true without top_up_active must clear topUpActive and topUpRemainingS");
        LcdState customThermCopy = customTherm.copy();
        assertTrue(Math.abs(customThermCopy.getThermalElevatedC() - 55.0) < 0.01
                        && Math.abs(customThermCopy.getThermalHotC() - 70.0) < 0.01,
                "LcdState.copy() must preserve thermal thresholds");
        SseParser.applyChargingJson(readUtf8(chgFixture), fromFixtures);
        assertTrue(fromFixtures.enableSc && fromFixtures.scTuisoc == 80
                        && "daily_80".equals(fromFixtures.getEffectiveDeskPreset()),
                "power-charging.json should map to daily_80");
        SseParser.applyThermalGovernorJson(readUtf8(govFixture), fromFixtures);
        assertTrue("auto".equals(fromFixtures.configuredPowerProfile),
                "expected configured_profile=auto, got " + fromFixtures.configuredPowerProfile);
        assertTrue("performance".equals(fromFixtures.powerProfile),
                "expected effective_profile=performance, got " + fromFixtures.powerProfile);
        assertTrue("auto".equals(fromFixtures.getDisplayPowerProfile()),
                "configured auto must display AUTO badge");
        assertTrue("normal".equals(fromFixtures.thermalStage) && !fromFixtures.isThermalThrottled()
                        && !fromFixtures.nrScgShed && !fromFixtures.chargingPaused,
                "power-thermal-governor.json fixture stage/flags mismatch");

        // Stage 2 with nr_scg_shed + charging_paused
        SseParser.applyThermalGovernorJson("{\"configured_profile\":\"eco\",\"effective_profile\":\"eco\","
                + "\"stage\":\"stage2\",\"nr_scg_shed\":true,\"charging_paused\":true}", fromFixtures);
        assertTrue("eco".equals(fromFixtures.configuredPowerProfile)
                        && "eco".equals(fromFixtures.powerProfile)
                        && "stage2".equals(fromFixtures.thermalStage)
                        && fromFixtures.isThermalThrottled()
                        && fromFixtures.nrScgShed && fromFixtures.chargingPaused,
                "stage2 thermal governor update mismatch");

        // LcdState.copy() must preserve all Wave 2 fields
        LcdState copy = fromFixtures.copy();
        assertTrue("eco".equals(copy.configuredPowerProfile) && "stage2".equals(copy.thermalStage)
                        && copy.nrScgShed && copy.chargingPaused,
                "LcdState.copy() must preserve Wave 2 thermal governor fields");

        // Power page refresh throttle policy
        assertTrue(!LcdState.shouldRefreshPowerPage(0, 10_000L, 0L, false),
                "non-power page must not trigger power page refresh");
        assertTrue(LcdState.shouldRefreshPowerPage(LcdState.PAGE_POWER, 100L, 0L, false),
                "first power page tick must allow refresh");
        assertTrue(!LcdState.shouldRefreshPowerPage(LcdState.PAGE_POWER, 4099L, 100L, true),
                "power page refresh under 4000ms must throttle");
        assertTrue(LcdState.shouldRefreshPowerPage(LcdState.PAGE_POWER, 4100L, 100L, true),
                "power page refresh at 4000ms must allow refresh");
    }

    private static void testPage3HoldCycleAndPreservedOtherPageActions() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        s.pageIndex = LcdState.PAGE_POWER;
        s.enableSc = false;
        s.scTuisoc = 80;
        s.topUpActive = false;

        RecordingPowerActions actions = new RecordingPowerActions();
        KeyStateMachine km = new KeyStateMachine(s, actions);

        // Step 1: off -> desk_50
        longPress(km, 1000L);
        assertTrue(actions.presets.size() == 1 && "desk_50".equals(actions.presets.get(0)),
                "hold from off must request desk_50, got " + actions.presets);
        assertTrue("DESK 50%".equals(s.actionFeedback), "unexpected feedback: " + s.actionFeedback);
        s.enableSc = true;
        s.scTuisoc = 50;
        s.deskPreset = "desk_50";
        s.topUpActive = false;

        // Step 2: desk_50 -> desk_60
        longPress(km, 4000L);
        assertTrue(actions.presets.size() == 2 && "desk_60".equals(actions.presets.get(1)),
                "hold from desk_50 must request desk_60, got " + actions.presets);
        assertTrue("DESK 60%".equals(s.actionFeedback), "unexpected feedback: " + s.actionFeedback);
        s.scTuisoc = 60;
        s.deskPreset = "desk_60";

        // Step 3: desk_60 -> daily_80
        longPress(km, 7000L);
        assertTrue(actions.presets.size() == 3 && "daily_80".equals(actions.presets.get(2)),
                "hold from desk_60 must request daily_80, got " + actions.presets);
        assertTrue("CAP 80%".equals(s.actionFeedback), "unexpected feedback: " + s.actionFeedback);
        s.scTuisoc = 80;
        s.deskPreset = "daily_80";

        // Step 4: daily_80 -> Top-Up 100%
        longPress(km, 10000L);
        assertTrue(actions.topUps.size() == 1 && Boolean.TRUE.equals(actions.topUps.get(0)),
                "hold from daily_80 must enable top-up, got " + actions.topUps);
        assertTrue("TOP-UP 100%".equals(s.actionFeedback), "unexpected feedback: " + s.actionFeedback);
        s.enableSc = false;
        s.scTuisoc = 100;
        s.deskPreset = "off";
        s.topUpActive = true;
        s.topUpRemainingS = 120L;

        // Local 1s tick counts down topUpRemainingS on Page 3 (last tick inside longPress was at 10_800ms)
        boolean dirty = km.tick(15_800L);
        assertTrue(dirty && s.topUpRemainingS == 115L,
                "expected 5s countdown on topUpRemainingS, got " + s.topUpRemainingS);

        // Step 5: Top-Up 100% -> desk_50 (wraps cleanly)
        longPress(km, 17000L);
        assertTrue(actions.presets.size() == 4 && "desk_50".equals(actions.presets.get(3)),
                "hold from top-up must wrap back to desk_50, got " + actions.presets);

        // Verify Page 1 (Signal-Finder), Page 2 (QR/PSK), Page 4 (Tailscale), Page 5 (Arm op) are preserved!
        s.pageIndex = 0;
        longPress(km, 20000L);
        assertTrue(s.signalFinder.active && actions.signalFinderStarts == 1,
                "Page 1 hold must still start Signal-Finder");
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, 22000L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, 22100L);
        assertTrue(!s.signalFinder.active && actions.signalFinderStops == 1,
                "Short press must still exit Signal-Finder");

        s.pageIndex = 1;
        s.wifiQrMode = LcdState.WIFI_MODE_JOIN_QR;
        longPress(km, 24000L);
        assertTrue(s.wifiQrMode == LcdState.WIFI_MODE_WEB_QR, "Page 2 hold must still cycle QR mode");

        s.pageIndex = 3;
        s.tailscaleConnected = false;
        longPress(km, 27000L);
        assertTrue(actions.tailscaleToggles == 1, "Page 4 hold must still toggle Tailscale");

        s.pageIndex = 4;
        s.page5Cursor = LcdState.OPS_REBOOT;
        longPress(km, 30000L);
        assertTrue(s.armedAction == LcdState.ARMED_REBOOT, "Page 5 hold must still arm Reboot");
    }

    private static void testLoopbackPowerAndThermalHttpActions(File outDir) throws Exception {
        final List<String> requests = Collections.synchronizedList(new ArrayList<String>());
        final List<String> bodies = Collections.synchronizedList(new ArrayList<String>());
        HttpServer srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = srv.getAddress().getPort();
        srv.createContext("/api/", ex -> {
            String path = ex.getRequestURI().getPath();
            String method = ex.getRequestMethod();
            String body = LcdRegressionTests.readStreamUtf8(ex.getRequestBody());
            if ("/api/telemetry/ingest".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
                return;
            }
            requests.add(method + " " + path);
            bodies.add(body);
            if ("/api/power/charging".equals(path)) {
                if ("PUT".equals(method)) {
                    JSONObject req = new JSONObject(body);
                    String preset = req.optString("desk_preset", "off");
                    boolean en = !"off".equals(preset);
                    int cap = "desk_50".equals(preset) ? 50 : ("desk_60".equals(preset) ? 60 : ("daily_80".equals(preset) ? 80 : 100));
                    LcdRegressionTests.writeJson(ex, 200,
                            "{\"enable_sc\":" + en + ",\"sc_tuisoc\":" + cap
                                    + ",\"battery_pct\":50,\"charging_state\":\"" + (en ? "Capped" : "Charging") + "\""
                                    + ",\"charging_watts\":0.0,\"desk_preset\":\"" + preset + "\""
                                    + ",\"top_up_active\":false,\"top_up_remaining_s\":0"
                                    + ",\"router_watts\":6.4,\"underpowered_hub\":false,\"pd_ready\":true}");
                } else {
                    LcdRegressionTests.writeJson(ex, 200,
                            "{\"enable_sc\":true,\"sc_tuisoc\":50,\"battery_pct\":50,"
                                    + "\"charging_state\":\"Capped\",\"charging_watts\":0.0,"
                                    + "\"desk_preset\":\"desk_50\",\"top_up_active\":false,"
                                    + "\"router_watts\":6.2,\"underpowered_hub\":false,\"pd_ready\":true}");
                }
            } else if ("/api/power/top-up".equals(path)) {
                JSONObject req = new JSONObject(body);
                boolean en = req.optBoolean("enabled", false);
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"enable_sc\":" + (!en) + ",\"sc_tuisoc\":" + (en ? 100 : 50)
                                + ",\"battery_pct\":62,\"charging_state\":\"" + (en ? "Charging" : "Capped") + "\""
                                + ",\"charging_watts\":" + (en ? "6.0" : "0.0")
                                + ",\"desk_preset\":\"" + (en ? "off" : "desk_50") + "\""
                                + ",\"top_up_active\":" + en + ",\"top_up_remaining_s\":" + (en ? 3600 : 0)
                                + ",\"router_watts\":9.8,\"underpowered_hub\":false,\"pd_ready\":true}");
            } else if ("/api/power/thermals".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"thresholds\":{\"elevated_c\":60.0,\"hot_c\":75.0},"
                                + "\"highest_temp_c\":61.5,\"zones\":["
                                + "{\"key\":\"mtktscpu\",\"label\":\"CPU\",\"temp_c\":61.5,\"elevated_c\":60.0,\"hot_c\":75.0,\"severity\":\"elevated\"}]}");
            } else if ("/api/power/thermal-governor".equals(path)) {
                String prof = "PUT".equals(method)
                        ? new JSONObject(body).optString("profile", "auto")
                        : "auto";
                String eff = "auto".equals(prof) ? "performance" : prof;
                LcdRegressionTests.writeJson(ex, 200,
                        "{\"configured_profile\":\"" + prof + "\",\"effective_profile\":\"" + eff + "\","
                                + "\"stage\":\"stage1\",\"nr_scg_shed\":false,\"charging_paused\":true}");
            } else if ("/api/telemetry/ingest".equals(path)) {
                LcdRegressionTests.writeJson(ex, 200, "{\"enabled\":true,\"accepted_spans\":0,\"accepted_logs\":0,\"dropped\":0}");
            } else {
                LcdRegressionTests.writeJson(ex, 200, "{}");
            }
        });
        srv.start();

        try {
            File dir = new File(outDir, ".power-http-test");
            dir.mkdirs();
            Files.write(new File(dir, "lcd.token").toPath(), "lcd-pwr-tok".getBytes(StandardCharsets.UTF_8));
            LcdState st = new LcdState();
            LcdClient client = new LcdClient(st, LcdTestSupport.memoryOtpStore(), () -> {},
                    "http://127.0.0.1:" + port, dir);

            // refreshAllSync fetches /api/power/thermals, /api/power/thermal-governor, and /api/power/charging
            client.refreshAllSync();
            assertTrue(requests.contains("GET /api/power/thermals"),
                    "refreshAllSync must fetch /api/power/thermals");
            assertTrue(Math.abs(st.getThermalElevatedC() - 60.0) < 0.01
                            && Math.abs(st.getThermalHotC() - 75.0) < 0.01
                            && st.thermals.size() == 1,
                    "refreshAllSync must hydrate thermal thresholds and zones");
            assertTrue(requests.contains("GET /api/power/thermal-governor"),
                    "refreshAllSync must fetch /api/power/thermal-governor");
            assertTrue("auto".equals(st.configuredPowerProfile) && "stage1".equals(st.thermalStage)
                            && st.chargingPaused && Math.abs(st.routerWatts - 6.2) < 0.01,
                    "refreshAllSync must hydrate thermal governor and router_watts");

            // PUT /api/power/charging with desk_preset
            assertTrue(client.putDeskPresetSync("desk_50"), "putDeskPresetSync(desk_50) failed");
            assertTrue(st.enableSc && st.scTuisoc == 50 && "desk_50".equals(st.deskPreset)
                            && Math.abs(st.routerWatts - 6.4) < 0.01,
                    "desk_50 state sync mismatch");
            assertTrue(client.putDeskPresetSync("desk_60"), "putDeskPresetSync(desk_60) failed");
            assertTrue(st.scTuisoc == 60 && "desk_60".equals(st.deskPreset), "desk_60 state sync mismatch");
            assertTrue(client.putDeskPresetSync("daily_80"), "putDeskPresetSync(daily_80) failed");
            assertTrue(st.scTuisoc == 80 && "daily_80".equals(st.deskPreset), "daily_80 state sync mismatch");
            assertTrue(client.putDeskPresetSync("off"), "putDeskPresetSync(off) failed");
            assertTrue(!st.enableSc && "off".equals(st.deskPreset), "off state sync mismatch");
            assertTrue(!client.putDeskPresetSync("invalid_preset"), "invalid desk preset must be rejected locally");

            // POST /api/power/top-up enabled=true & enabled=false
            assertTrue(client.postPowerTopUpSync(true), "postPowerTopUpSync(true) failed");
            assertTrue(st.topUpActive && st.topUpRemainingS == 3600L && !st.enableSc
                            && Math.abs(st.routerWatts - 9.8) < 0.01,
                    "top-up enable state sync mismatch");
            assertTrue(client.postPowerTopUpSync(false), "postPowerTopUpSync(false) failed");
            assertTrue(!st.topUpActive && st.topUpRemainingS == 0L && st.enableSc && st.scTuisoc == 50,
                    "top-up cancel state sync mismatch");

            // PUT /api/power/thermal-governor cycling auto -> performance -> balanced -> eco -> auto
            String[] expectedCycle = {"performance", "balanced", "eco", "auto"};
            for (String expected : expectedCycle) {
                assertTrue(client.cycleThermalGovernorProfileSync(),
                        "cycleThermalGovernorProfileSync failed for " + expected);
                assertTrue(expected.equals(st.configuredPowerProfile),
                        "expected configuredPowerProfile=" + expected + ", got " + st.configuredPowerProfile);
            }
            assertTrue(!client.putThermalGovernorProfileSync("ludicrous"),
                    "invalid thermal profile must be rejected locally");

            assertTrue(bodies.contains("{\"desk_preset\":\"desk_50\"}"), "missing desk_50 JSON payload");
            assertTrue(bodies.contains("{\"enabled\":true}"), "missing top-up enabled=true JSON payload");
            assertTrue(bodies.contains("{\"enabled\":false}"), "missing top-up enabled=false JSON payload");
            assertTrue(bodies.contains("{\"profile\":\"performance\"}"), "missing profile=performance JSON payload");
            assertTrue(bodies.contains("{\"profile\":\"balanced\"}"), "missing profile=balanced JSON payload");
            assertTrue(bodies.contains("{\"profile\":\"eco\"}"), "missing profile=eco JSON payload");
            assertTrue(bodies.contains("{\"profile\":\"auto\"}"), "missing profile=auto JSON payload");
        } finally {
            srv.stop(0);
        }
    }

    private static void testPage3PowerThermalRendering(File outDir) throws Exception {
        // Case A: Desk 50% capped at 0.0W battery charge, but 6.4W real router draw + PD + ECO
        LcdState desk50 = basePowerState();
        desk50.batteryPct = 50;
        desk50.chargingState = "Capped";
        desk50.chargingWatts = 0.0;
        desk50.routerWatts = 6.4;
        desk50.enableSc = true;
        desk50.scTuisoc = 50;
        desk50.deskPreset = "desk_50";
        desk50.topUpActive = false;
        desk50.underpoweredHub = false;
        desk50.pdReady = true;
        desk50.configuredPowerProfile = "eco";
        desk50.powerProfile = "eco";
        desk50.thermalStage = "normal";

        List<String> deskTexts = new ArrayList<>();
        JvmSurface deskBack = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new TextCapturingSurface(deskBack, deskTexts), desk50);
        assertTrue(deskTexts.contains("6.4 W"), "expected real router watts 6.4 W, got " + deskTexts);
        assertTrue(deskTexts.contains("ROUTER DRAW"), "expected ROUTER DRAW label, got " + deskTexts);
        assertTrue(deskTexts.contains("DESK 50%"), "expected DESK 50% badge, got " + deskTexts);
        assertTrue(deskTexts.contains("PD"), "expected PD badge, got " + deskTexts);
        assertTrue(deskTexts.contains("ECO"), "expected ECO thermal profile badge, got " + deskTexts);
        assertTrue(deskTexts.contains("NEXT | HOLD: DESK 60%"), "expected dynamic footer hint, got " + deskTexts);
        ImageIO.write(deskBack.getImage(), "PNG", new File(outDir, "check-page3-desk50.png"));

        // Case B: Top-Up 100% + Underpowered Hub amber warning + Thermal Stage 2 throttle badge
        LcdState topUpThrottle = basePowerState();
        topUpThrottle.batteryPct = 74;
        topUpThrottle.chargingState = "Charging";
        topUpThrottle.chargingWatts = 2.4;
        topUpThrottle.routerWatts = 9.2;
        topUpThrottle.enableSc = false;
        topUpThrottle.scTuisoc = 100;
        topUpThrottle.deskPreset = "off";
        topUpThrottle.topUpActive = true;
        topUpThrottle.topUpRemainingS = 3240L;
        topUpThrottle.underpoweredHub = true;
        topUpThrottle.pdReady = false;
        topUpThrottle.configuredPowerProfile = "performance";
        topUpThrottle.powerProfile = "performance";
        topUpThrottle.thermalStage = "stage2";
        topUpThrottle.nrScgShed = true;
        topUpThrottle.highestTempC = 76.4;

        List<String> thTexts = new ArrayList<>();
        JvmSurface thBack = new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT);
        LcdRenderer.render(new TextCapturingSurface(thBack, thTexts), topUpThrottle);
        assertTrue(thTexts.contains("9.2 W"), "expected 9.2 W router draw, got " + thTexts);
        assertTrue(thTexts.contains("CHG +2.4 W"), "expected CHG +2.4 W charging speed, got " + thTexts);
        assertTrue(thTexts.contains("TOP-UP 100%"), "expected TOP-UP 100% badge, got " + thTexts);
        assertTrue(thTexts.contains("LOW HUB") && thTexts.contains("UNDERPOWERED"),
                "expected amber underpowered hub warning badges, got " + thTexts);
        assertTrue(thTexts.contains("PERF"), "expected PERF thermal profile badge, got " + thTexts);
        assertTrue(thTexts.contains("THROTTLE S2"), "expected THROTTLE S2 badge, got " + thTexts);
        assertTrue(thTexts.contains("NEXT | HOLD: DESK 50%"), "expected wrap footer hint, got " + thTexts);
        ImageIO.write(thBack.getImage(), "PNG", new File(outDir, "check-page3-topup-throttle.png"));

        // Case C: Desk 60% + BAL + THROTTLE S3
        LcdState s3 = basePowerState();
        s3.enableSc = true;
        s3.scTuisoc = 60;
        s3.deskPreset = "desk_60";
        s3.configuredPowerProfile = "balanced";
        s3.powerProfile = "balanced";
        s3.thermalStage = "stage3";
        List<String> s3Texts = new ArrayList<>();
        LcdRenderer.render(new TextCapturingSurface(new JvmSurface(LcdRenderer.WIDTH, LcdRenderer.HEIGHT), s3Texts), s3);
        assertTrue(s3Texts.contains("DESK 60%"), "expected DESK 60% badge, got " + s3Texts);
        assertTrue(s3Texts.contains("BAL"), "expected BAL profile badge, got " + s3Texts);
        assertTrue(s3Texts.contains("THROTTLE S3"), "expected THROTTLE S3 badge, got " + s3Texts);
    }

    private static LcdState basePowerState() {
        LcdState s = new LcdState();
        s.linkState = LcdState.LINK_LIVE;
        s.pageIndex = LcdState.PAGE_POWER;
        s.networkMode = "5G NR SA";
        s.signalQuality = "strong";
        s.simSlot = 1;
        s.wifiClients = 1;
        s.highestTempC = 53.6;
        s.thermals.add(new LcdState.ThermalEntry("mtktsbtsnrpa", "5G NR PA", 53.6, "normal"));
        s.thermals.add(new LcdState.ThermalEntry("mtktscpu", "CPU", 48.2, "normal"));
        s.thermals.add(new LcdState.ThermalEntry("mtktsbtsmdpa", "Modem PA", 46.1, "normal"));
        return s;
    }

    private static void longPress(KeyStateMachine km, long downMs) {
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "down", true, downMs);
        km.tick(downMs + 800L);
        km.onCustomKey(KeyStateMachine.KEY_VOL_DN, "up", true, downMs + 1600L);
    }

    private static String readUtf8(File f) throws Exception {
        return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
    }

    private static final class RecordingPowerActions implements KeyStateMachine.Actions {
        final List<String> presets = new ArrayList<>();
        final List<Boolean> topUps = new ArrayList<>();
        final List<String> profiles = new ArrayList<>();
        int signalFinderStarts = 0;
        int signalFinderStops = 0;
        int tailscaleToggles = 0;

        @Override public void wakeDisplay() {}
        @Override public void refreshTelemetry() {}
        @Override public void toggleSmartCharging(boolean nextEnableSc) {}
        @Override public void setDeskChargePreset(String deskPreset) { presets.add(deskPreset); }
        @Override public void setTopUpEnabled(boolean enabled) { topUps.add(enabled); }
        @Override public void cycleThermalProfile(String nextProfile) { profiles.add(nextProfile); }
        @Override public void toggleTailscale(boolean nextEnable) { tailscaleToggles++; }
        @Override public void executeModemReset() {}
        @Override public void executeReboot() {}
        @Override public void retryConnect() {}
        @Override public void startSignalFinder(int durationS) { signalFinderStarts++; }
        @Override public void stopSignalFinder() { signalFinderStops++; }
    }

    private static final class TextCapturingSurface implements PixelSurface {
        private final PixelSurface delegate;
        private final List<String> texts;

        TextCapturingSurface(PixelSurface delegate, List<String> texts) {
            this.delegate = delegate;
            this.texts = texts;
        }

        @Override public void clear(int argb) { delegate.clear(argb); }
        @Override public void fillRect(int x, int y, int w, int h, int argb) { delegate.fillRect(x, y, w, h, argb); }
        @Override public void fillRoundRect(int x, int y, int w, int h, int r, int argb) { delegate.fillRoundRect(x, y, w, h, r, argb); }
        @Override public void strokeRect(int x, int y, int w, int h, int sw, int argb) { delegate.strokeRect(x, y, w, h, sw, argb); }
        @Override public void drawLine(int x1, int y1, int x2, int y2, int sw, int argb) { delegate.drawLine(x1, y1, x2, y2, sw, argb); }
        @Override public int measureText(String text, int px, boolean bold, boolean mono) { return delegate.measureText(text, px, bold, mono); }

        @Override
        public void drawText(String text, int x, int y, int px, int argb, boolean bold, boolean mono, int align) {
            texts.add(text);
            delegate.drawText(text, x, y, px, argb, bold, mono, align);
        }
    }
}
