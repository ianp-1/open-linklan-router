import XCTest
@testable import OpenLinklan

final class ConnectionAndCacheTests: XCTestCase {
    @MainActor
    func testTelemetryStoreWithoutDemoOrSnapshotIsEmpty() {
        let store = TelemetryStore(hydrated: nil, isDemoMode: false)
        XCTAssertFalse(store.hasLiveSnapshot)
        XCTAssertEqual(store.status.deviceName, "")
        XCTAssertEqual(store.status.carrierName, "")
        XCTAssertNotEqual(store.status.deviceName, DemoFixtures.status.deviceName)
        XCTAssertNotEqual(store.status.carrierName, DemoFixtures.status.carrierName)
        XCTAssertTrue(store.clientsResponse.clients.isEmpty)
        XCTAssertEqual(store.clientsResponse.totalCount, 0)
        XCTAssertEqual(store.health.status, .unknown(""))
        XCTAssertNotEqual(store.health.status, DemoFixtures.health.status)
        XCTAssertTrue(store.thermals.zones.isEmpty)
        XCTAssertTrue(store.telemetryHistory.samples.isEmpty)
        XCTAssertTrue(store.recentRouterAlerts.isEmpty)
        XCTAssertNil(store.lastRouterAlert)
        XCTAssertEqual(store.otaStatus.currentVersion, "")
        XCTAssertEqual(store.charging.batteryPct, 0)
        XCTAssertEqual(store.lcdSettings.brightness, 0)

        store.apply(snapshot: BootstrapSnapshot(
            status: DemoFixtures.status,
            history: DemoFixtures.telemetryHistory,
            clients: DemoFixtures.clients,
            charging: DemoFixtures.charging,
            thermals: DemoFixtures.thermals,
            ota: DemoFixtures.otaStatus,
            lcd: DemoFixtures.lcd,
            observability: DemoFixtures.observabilityStatus
        ), health: DemoFixtures.health)
        XCTAssertTrue(store.hasLiveSnapshot)
        XCTAssertEqual(store.status.deviceName, DemoFixtures.status.deviceName)

        store.resetToEmpty()
        XCTAssertFalse(store.hasLiveSnapshot)
        XCTAssertEqual(store.status.deviceName, "")
        XCTAssertEqual(store.status.carrierName, "")
        XCTAssertTrue(store.clientsResponse.clients.isEmpty)
        XCTAssertTrue(store.thermals.zones.isEmpty)
        XCTAssertEqual(store.health.status, .unknown(""))
    }

    @MainActor
    func testFeatureCacheStoreStartsNilCachesAndClears() {
        let cache = FeatureCacheStore(isDemoMode: false)
        XCTAssertNil(cache.modemBands)
        XCTAssertNil(cache.rfDiagnostics)
        XCTAssertNil(cache.rfAuto)
        XCTAssertNil(cache.apns)
        XCTAssertNil(cache.esimAutoPolicy)
        XCTAssertNil(cache.esimMetadata)
        XCTAssertNil(cache.smsThreads)
        XCTAssertNil(cache.softAp)
        XCTAssertNil(cache.tailscale)
        XCTAssertNil(cache.wireGuardConfig)
        XCTAssertNil(cache.wireGuardProfiles)
        XCTAssertNil(cache.vpnList)
        XCTAssertNil(cache.doh)
        XCTAssertNil(cache.adblock)
        XCTAssertNil(cache.dataplane)
        XCTAssertNil(cache.traffic)
        XCTAssertNil(cache.configProfiles)
        XCTAssertNil(cache.plugins)
        XCTAssertNil(cache.routerAlerts)
        XCTAssertNil(cache.thermalGovernor)
        XCTAssertNil(cache.powerHardware)
        XCTAssertNil(cache.debloat)
        XCTAssertNil(cache.diagnosticsBundle)
        XCTAssertNil(cache.netDiagnostics)
        XCTAssertNil(cache.controls)
        XCTAssertNil(cache.observability)
        XCTAssertNil(cache.scheduler)

        cache.modemBands = DemoFixtures.modemBands
        cache.softAp = DemoFixtures.softAp
        cache.tailscale = DemoFixtures.tailscale
        cache.adblock = DemoFixtures.adblock
        cache.diagnosticsBundle = DemoFixtures.diagnosticsBundle
        cache.scheduler = DemoFixtures.scheduler
        XCTAssertNotNil(cache.modemBands)
        XCTAssertNotNil(cache.softAp)
        XCTAssertNotNil(cache.tailscale)
        XCTAssertNotNil(cache.adblock)
        XCTAssertNotNil(cache.diagnosticsBundle)
        XCTAssertNotNil(cache.scheduler)

        cache.clear()
        XCTAssertNil(cache.modemBands)
        XCTAssertNil(cache.softAp)
        XCTAssertNil(cache.tailscale)
        XCTAssertNil(cache.adblock)
        XCTAssertNil(cache.diagnosticsBundle)
        XCTAssertNil(cache.scheduler)
    }

    @MainActor
    func testAppSessionConnectionPhaseTransitionsAndCacheClearing() async throws {
        enum MockMode: Sendable { case ok, unauthorized, transportError }
        let mode = Locked<MockMode>(.transportError)
        let host = "127.0.0.1:19191"
        let simURL = URL(string: "http://\(host)")!

        MockURLProtocol.setHandler(forHost: host) { request in
            switch mode.current {
            case .transportError:
                throw URLError(.cannotConnectToHost)
            case .unauthorized:
                let err = #"{"code":"unauthorized","message":"Token required","retryable":false}"#
                return (httpResponse(request.url!, status: 401), Data(err.utf8))
            case .ok:
                switch request.url?.path {
                case "/api/bootstrap":
                    return (httpResponse(request.url!), try TestFixtures.data("bootstrap.json"))
                case "/api/health":
                    return (httpResponse(request.url!), try TestFixtures.data("health.json"))
                case "/api/auth/logout":
                    return (httpResponse(request.url!), Data(#"{"authenticated":false}"#.utf8))
                default:
                    return (httpResponse(request.url!, status: 404), Data())
                }
            }
        }
        defer { MockURLProtocol.removeHandler(forHost: host) }

        let tokenStore = InMemoryTokenStore(initialToken: "llk_test_token")
        let session = AppSession(
            demoMode: false,
            simOverrideURL: simURL,
            tokenStore: tokenStore,
            protocolClasses: [MockURLProtocol.self]
        )
        defer {
            session.discovery.stopMonitoring()
            session.sseClient?.stop()
        }

        XCTAssertFalse(session.isDemoMode)
        XCTAssertEqual(session.connectionPhase, .connecting)
        XCTAssertFalse(session.showsMainShell)

        await session.refreshStatus(forceRefresh: true)
        if case .unreachable(let detail) = session.connectionPhase {
            XCTAssertFalse(detail.isEmpty)
        } else {
            XCTFail("Expected unreachable phase, got \(session.connectionPhase)")
        }
        XCTAssertFalse(session.showsMainShell)

        mode.withLock { $0 = .ok }
        await session.refreshStatus(forceRefresh: true)
        XCTAssertEqual(session.connectionPhase, .connected)
        XCTAssertTrue(session.showsMainShell)
        XCTAssertTrue(session.telemetryStore.hasLiveSnapshot)
        session.featureCache.softAp = DemoFixtures.softAp

        mode.withLock { $0 = .unauthorized }
        await session.refreshStatus(forceRefresh: true)
        XCTAssertEqual(session.connectionPhase, .needsAuth)
        XCTAssertFalse(session.showsMainShell)
        XCTAssertFalse(session.isAuthSheetPresented)
        XCTAssertFalse(session.telemetryStore.hasLiveSnapshot)
        XCTAssertNil(session.featureCache.softAp)

        mode.withLock { $0 = .ok }
        await session.refreshStatus(forceRefresh: true)
        XCTAssertEqual(session.connectionPhase, .connected)
        session.featureCache.tailscale = DemoFixtures.tailscale

        await session.signOut()
        XCTAssertEqual(session.connectionPhase, .needsAuth)
        XCTAssertFalse(session.showsMainShell)
        XCTAssertFalse(session.telemetryStore.hasLiveSnapshot)
        XCTAssertNil(session.featureCache.tailscale)
        let savedToken = try await tokenStore.loadToken(account: KeychainTokenStore.defaultAccount)
        XCTAssertNil(savedToken)
    }
}
