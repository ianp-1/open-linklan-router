import SwiftUI
import XCTest
@testable import OpenLinklan

final class RfEngineTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()

    func testDecodeGoldenRfDiagnosticsAndRfAutoFixtures() throws {
        let diag = try decoder.decode(RfDiagnosticsResponse.self, from: TestFixtures.data("modem-rf-diagnostics.json"))
        XCTAssertEqual(diag.networkMode, "5G NSA")
        XCTAssertEqual(diag.primaryBand, "B28")
        XCTAssertEqual(diag.caSummary, "B28 + n78")
        XCTAssertEqual(diag.servingPci, 101)
        XCTAssertEqual(diag.servingArfcn, 300)
        XCTAssertEqual(diag.lteAnchor?.band, "B28")
        XCTAssertEqual(diag.lteAnchor?.rsrp, -86.0)
        XCTAssertEqual(diag.lteAnchor?.sinr, 5.75)
        XCTAssertEqual(diag.nrLeg?.band, "n78")
        XCTAssertEqual(diag.nrLeg?.rsrp, -99.5)
        XCTAssertEqual(diag.nrLeg?.rsrq, -14.25)
        XCTAssertEqual(diag.caBandwidthMhz, 30.0)
        XCTAssertTrue(diag.caActive)
        XCTAssertEqual(diag.caCarriersMhz, [10.0, 20.0])
        XCTAssertEqual(diag.caSwitchEnabled, true)
        XCTAssertNil(diag.lceKbps)
        XCTAssertFalse(diag.nrRestricted)
        XCTAssertFalse(diag.endcDeactivated)
        XCTAssertEqual(diag.rfScore, 56)
        XCTAssertEqual(diag.rttMs, 28)
        XCTAssertFalse(diag.thermalThrottle.isThrottled)
        XCTAssertEqual(diag.cells.count, 2)
        XCTAssertEqual(diag.cells[0].pci, 101)
        XCTAssertTrue(diag.cells[0].serving)
        XCTAssertEqual(diag.cells[1].band, "B7")
        XCTAssertFalse(diag.cells[1].serving)

        let auto = try decoder.decode(RfAutoResponse.self, from: TestFixtures.data("modem-rf-auto.json"))
        XCTAssertTrue(auto.config.enabled)
        XCTAssertEqual(auto.config.mode, .auto)
        XCTAssertTrue(auto.config.autoBandSweep)
        XCTAssertTrue(auto.config.autoSelfHeal)
        XCTAssertTrue(auto.config.autoCaVerify)
        XCTAssertTrue(auto.config.rfMapEnabled)
        XCTAssertEqual(auto.config.deadManRollbackS, 90)
        XCTAssertEqual(auto.config.idleThresholdKbps, 100)
        XCTAssertEqual(auto.status.state, .monitoring)
        XCTAssertNil(auto.status.arbitratorOwner)
        XCTAssertEqual(auto.status.activePreset, .auto)
        XCTAssertFalse(auto.status.rollbackArmed)
        XCTAssertNil(auto.status.rollbackDeadlineS)
        XCTAssertEqual(auto.status.selfHealStage, 0)
        XCTAssertEqual(auto.status.cfunResets1h, 0)
        XCTAssertEqual(auto.status.mobilityState, .stationary)
        XCTAssertEqual(auto.status.rfMapEntries, 1)
        XCTAssertEqual(auto.status.currentTowerHashPrefix, "9f86d081")
        XCTAssertFalse(auto.status.signalFinderActive)
        XCTAssertEqual(auto.status.recentEvents.count, 1)
        XCTAssertEqual(auto.status.recentEvents[0].kind, "ca_verify")
    }

    func testAdditiveRouterStatusAndSseTelemetryFields() throws {
        var statusObj = try XCTUnwrap(
            JSONSerialization.jsonObject(with: TestFixtures.data("status.json")) as? [String: Any]
        )
        statusObj["rf_score"] = 82
        statusObj["ca_bandwidth_mhz"] = 160.0
        statusObj["rf_auto_state"] = "rollback_pending"
        statusObj["endc_deactivated"] = true
        let statusData = try JSONSerialization.data(withJSONObject: statusObj)
        let decodedStatus = try decoder.decode(RouterStatus.self, from: statusData)
        XCTAssertEqual(decodedStatus.rfScore, 82)
        XCTAssertEqual(decodedStatus.caBandwidthMhz, 160.0)
        XCTAssertEqual(decodedStatus.rfAutoState, .rollbackPending)
        XCTAssertEqual(decodedStatus.endcDeactivated, true)

        let sseJson = """
        {
          "type": "Telemetry",
          "data": {
            "timestamp": "2026-12-20T12:00:05.000Z",
            "dl_mbps": 142.0,
            "ul_mbps": 28.5,
            "rsrp": -83.5,
            "sinr": 17.5,
            "rsrq": -9.5,
            "rssi": -55.0,
            "signal_quality": "strong",
            "ca_summary": "B28 + n78",
            "primary_band": "n78",
            "carrier_name": "TestCarrier 5G",
            "network_mode": "5G NSA",
            "event_marker": "Preset 5g_midband",
            "rf_score": 84,
            "ca_bandwidth_mhz": 100.0,
            "lte_rsrp": -85.0,
            "nr_rsrp": -83.5
          }
        }
        """
        let event = try decoder.decode(SseEvent.self, from: Data(sseJson.utf8))
        guard case .telemetry(let payload) = event else {
            return XCTFail("Expected Telemetry SSE event")
        }
        XCTAssertEqual(payload.rfScore, 84)
        XCTAssertEqual(payload.caBandwidthMhz, 100.0)
        XCTAssertEqual(payload.lteRsrp, -85.0)
        XCTAssertEqual(payload.nrRsrp, -83.5)
    }

    @MainActor
    func testTelemetryStorePropagatesAdditiveSseFields() throws {
        let store = TelemetryStore(hydrated: nil)
        let servicesStore = ServicesStore(isDemoMode: true, hydrated: nil)
        let liveActivity = LiveActivityCoordinator()
        let sample = SseTelemetryData(
            timestamp: Date(),
            dlMbps: 120,
            ulMbps: 30,
            rsrp: -82,
            sinr: 18,
            rsrq: -9,
            rssi: -58,
            signalQuality: .strong,
            caSummary: "B28 + n78",
            primaryBand: "n78",
            carrierName: "TestCarrier 5G",
            networkMode: "5G NSA",
            eventMarker: nil,
            rfScore: 88,
            caBandwidthMhz: 100.0,
            lteRsrp: -86.0,
            nrRsrp: -82.0
        )
        store.apply(event: .telemetry(sample), servicesStore: servicesStore, liveActivity: liveActivity)
        XCTAssertEqual(store.status.rfScore, 88)
        XCTAssertEqual(store.status.caBandwidthMhz, 100.0)
        XCTAssertEqual(store.latestLteRsrp, -86.0)
        XCTAssertEqual(store.latestNrRsrp, -82.0)
    }

    func testUnknownRfEnumFallbacksAndThermalThrottleHelpers() throws {
        struct EnumBox: Decodable {
            let preset: RfPreset
            let state: RfAutoState
            let mobility: RfMobilityState
        }
        let raw = #"{"preset":"ultra_mmwave","state":"calibrating","mobility":"airborne"}"#
        let box = try decoder.decode(EnumBox.self, from: Data(raw.utf8))
        XCTAssertEqual(box.preset, .unknown("ultra_mmwave"))
        XCTAssertEqual(box.state, .unknown("calibrating"))
        XCTAssertEqual(box.mobility, .unknown("airborne"))

        let throttled = ModemThermalThrottle(
            txBackoffLteDb: 3,
            txBackoffNrDb: 6,
            caThrottled: true,
            scgOff: true,
            coolerLevelLte: 2,
            coolerLevelNr: 3,
            paThrottled: true
        )
        XCTAssertTrue(throttled.isThrottled)
        XCTAssertTrue(throttled.activeReasons.contains("PA Throttled"))
        XCTAssertTrue(throttled.activeReasons.contains("5G SCG Off"))
        XCTAssertTrue(throttled.activeReasons.contains("CA Throttled"))
        XCTAssertTrue(throttled.activeReasons.contains("NR TX -6 dB"))
    }

    func testSignalFinderPeakTrackerWatermarkAndDelta() {
        var tracker = SignalFinderPeakTracker()
        XCTAssertNil(tracker.peakRsrp)
        XCTAssertNil(tracker.rsrpDelta(current: -90.0))

        tracker.record(rsrp: -92.5, sinr: 8.0, rfScore: 54)
        XCTAssertEqual(tracker.peakRsrp, -92.5)
        XCTAssertEqual(tracker.peakSinr, 8.0)
        XCTAssertEqual(tracker.peakScore, 54)
        XCTAssertEqual(tracker.rsrpDelta(current: -92.5), 0.0)

        tracker.record(rsrp: -84.0, sinr: 14.5, rfScore: 78)
        XCTAssertEqual(tracker.peakRsrp, -84.0)
        XCTAssertEqual(tracker.peakSinr, 14.5)
        XCTAssertEqual(tracker.peakScore, 78)

        tracker.record(rsrp: -89.5, sinr: 10.0, rfScore: 65)
        XCTAssertEqual(tracker.peakRsrp, -84.0)
        XCTAssertEqual(tracker.rsrpDelta(current: -89.5) ?? 0, -5.5, accuracy: 0.001)

        tracker.reset()
        XCTAssertNil(tracker.peakRsrp)
        XCTAssertNil(tracker.peakSinr)
        XCTAssertNil(tracker.peakScore)
    }

    func testDemoModeRfEngineEndpoints() async throws {
        let client = AgentClient(demoMode: true)
        let diag = try await client.fetchRfDiagnostics()
        XCTAssertEqual(diag.rfScore, 56)
        XCTAssertEqual(diag.cells.count, 2)

        let auto = try await client.fetchRfAuto()
        XCTAssertTrue(auto.config.enabled)

        let presetResp = try await client.applyRfPreset(.fiveGMidband)
        XCTAssertEqual(presetResp.status.activePreset, .fiveGMidband)
        XCTAssertTrue(presetResp.status.rollbackArmed)
        XCTAssertEqual(presetResp.status.state, .rollbackPending)

        let sweep = try await client.triggerRfSweep()
        XCTAssertTrue(sweep.ok)

        let cleared = try await client.clearRfMap()
        XCTAssertEqual(cleared.status.rfMapEntries, 0)

        let sfOn = try await client.setSignalFinder(enabled: true, durationS: 120)
        XCTAssertTrue(sfOn.active)
        XCTAssertEqual(sfOn.cadenceHz, 2)
        XCTAssertEqual(sfOn.expiresS, 120)

        let sfOff = try await client.setSignalFinder(enabled: false, durationS: nil)
        XCTAssertFalse(sfOff.active)
        XCTAssertEqual(sfOff.cadenceHz, 1)
    }

    func testLiveClientRfEngineWireEndpoints() async throws {
        let seen = Locked<[(String, String)]>([])
        let diagData = try TestFixtures.data("modem-rf-diagnostics.json")
        let autoData = try TestFixtures.data("modem-rf-auto.json")
        let sweepData = try encoder.encode(RfSweepResponse(ok: true, message: "Sweep OK", status: DemoFixtures.rfAuto.status))
        let sfData = try encoder.encode(SignalFinderResponse(active: true, expiresS: 120, cadenceHz: 2))

        MockURLProtocol.setHandler(forHost: "192.168.43.1:9090") { req in
            let path = req.url?.path ?? ""
            let method = req.httpMethod ?? "GET"
            seen.withLock { $0.append((method, path)) }
            switch (method, path) {
            case ("GET", "/api/modem/rf-diagnostics"): return (httpResponse(req.url!), diagData)
            case ("GET", "/api/modem/rf-auto"),
                 ("PUT", "/api/modem/rf-auto"),
                 ("POST", "/api/modem/rf-auto/preset"),
                 ("DELETE", "/api/modem/rf-auto/map"): return (httpResponse(req.url!), autoData)
            case ("POST", "/api/modem/rf-auto/sweep"): return (httpResponse(req.url!), sweepData)
            case ("POST", "/api/modem/signal-finder"): return (httpResponse(req.url!), sfData)
            default: return (httpResponse(req.url!, status: 404), Data())
            }
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1:9090") }

        let client = AgentClient(
            baseURL: EndpointPolicy.wifiURL,
            tokenStore: InMemoryTokenStore(initialToken: "tok"),
            protocolClasses: [MockURLProtocol.self],
            demoMode: false
        )
        _ = try await client.fetchRfDiagnostics(forceRefresh: true)
        _ = try await client.fetchRfAuto(forceRefresh: true)
        _ = try await client.updateRfAuto(DemoFixtures.rfAuto.config)
        _ = try await client.applyRfPreset(.longRange)
        _ = try await client.triggerRfSweep()
        _ = try await client.clearRfMap()
        let sf = try await client.setSignalFinder(enabled: true, durationS: 120)
        XCTAssertEqual(sf.cadenceHz, 2)

        let pairs = seen.current.map { "\($0.0) \($0.1)" }
        XCTAssertEqual(pairs, [
            "GET /api/modem/rf-diagnostics",
            "GET /api/modem/rf-auto",
            "PUT /api/modem/rf-auto",
            "POST /api/modem/rf-auto/preset",
            "POST /api/modem/rf-auto/sweep",
            "DELETE /api/modem/rf-auto/map",
            "POST /api/modem/signal-finder",
        ])
    }

    func testRfPresetAndAutoStatePlainEnglishLabelsAndActionable() {
        XCTAssertEqual(RfPreset.auto.displayLabel, "Automatic")
        XCTAssertEqual(RfPreset.auto.shortDescription, "Best balance of speed and coverage.")
        XCTAssertEqual(RfPreset.fiveGMidband.displayLabel, "Fastest 5G")
        XCTAssertEqual(RfPreset.fiveGMidband.shortDescription, "Prefers high-speed 5G bands.")
        XCTAssertEqual(RfPreset.longRange.displayLabel, "Best Range")
        XCTAssertEqual(RfPreset.longRange.shortDescription, "Better indoor and rural reach.")
        XCTAssertEqual(RfPreset.coolLte.displayLabel, "Cooler Operation")
        XCTAssertEqual(RfPreset.coolLte.shortDescription, "Uses 4G LTE to reduce heat.")

        for preset in RfPreset.allKnown {
            let combined = "\(preset.displayLabel) \(preset.shortDescription)".lowercased()
            XCTAssertFalse(combined.contains("n41"))
            XCTAssertFalse(combined.contains("n77"))
            XCTAssertFalse(combined.contains("n78"))
        }

        XCTAssertEqual(RfAutoState.disabled.displayLabel, "Off")
        XCTAssertFalse(RfAutoState.disabled.isActionable)
        XCTAssertEqual(RfAutoState.monitoring.displayLabel, "Active")
        XCTAssertFalse(RfAutoState.monitoring.isActionable)
        XCTAssertEqual(RfAutoState.healing.displayLabel, "Recovering")
        XCTAssertTrue(RfAutoState.healing.isActionable)
        XCTAssertEqual(RfAutoState.sweeping.displayLabel, "Optimizing")
        XCTAssertTrue(RfAutoState.sweeping.isActionable)
        XCTAssertEqual(RfAutoState.rollbackPending.displayLabel, "Testing Change")
        XCTAssertTrue(RfAutoState.rollbackPending.isActionable)
        XCTAssertEqual(RfAutoState.pausedMobile.displayLabel, "Paused (Moving)")
        XCTAssertFalse(RfAutoState.pausedMobile.isActionable)
        XCTAssertEqual(RfAutoState.pausedEsim.displayLabel, "Paused (eSIM)")
        XCTAssertFalse(RfAutoState.pausedEsim.isActionable)
        XCTAssertFalse(RfAutoState.unknown("calibrating").isActionable)
    }

    @MainActor
    func testRfViewsInstantiateCleanly() {
        let session = AppSession(demoMode: true)
        _ = BandsRfView(session: session)
        _ = RfLiveDiagnosticsCard(
            status: DemoFixtures.status,
            diagnostics: DemoFixtures.rfDiagnostics,
            rfAuto: DemoFixtures.rfAuto,
            onOpenSignalFinder: {}
        )
        _ = RfLiveDiagnosticsDetailsView(
            status: DemoFixtures.status,
            diagnostics: DemoFixtures.rfDiagnostics,
            liveLteRsrp: -86.0,
            liveNrRsrp: -99.5
        )
        _ = RfAutoPilotCard(
            rfAuto: DemoFixtures.rfAuto,
            isWorking: false,
            onUpdateConfig: { _ in },
            onSelectPreset: { _ in },
            onTriggerSweep: {},
            onClearRfMap: {}
        )
        _ = NeighborCellsCard(
            cells: DemoFixtures.rfDiagnostics.cells,
            cellLock: CellLockState(locked: false, rat: nil, arfcn: nil, pci: nil, lockMode: nil),
            isWorking: false,
            onLockCell: { _ in }
        )
        _ = SignalFinderSheet(session: session, initialDiagnostics: DemoFixtures.rfDiagnostics)
    }
}
