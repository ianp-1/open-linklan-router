import XCTest
@testable import OpenLinklan

final class WidgetsAndIntentsTests: XCTestCase {
    func testAppGroupSnapshotStalenessAndCodableRoundTrip() throws {
        let now = Date()
        let fresh = AppGroupSnapshot(
            updatedAt: now.addingTimeInterval(-30), carrierName: "TestCarrier 5G", networkMode: "5G NR SA",
            primaryBand: "n78", rsrp: -84, signalQuality: "strong", dlMbps: 148.4, ulMbps: 32.1,
            batteryPct: 80, clientsCount: 3, latestOtpCode: "482910", latestSmsThreadId: "thr_001"
        )
        XCTAssertFalse(fresh.isStale(referenceDate: now))

        let stale = AppGroupSnapshot(
            updatedAt: now.addingTimeInterval(-61), carrierName: "TestCarrier 5G", networkMode: "5G NR SA",
            primaryBand: "n78", rsrp: -84, signalQuality: "strong", dlMbps: 148.4, ulMbps: 32.1,
            batteryPct: 80, clientsCount: 3
        )
        XCTAssertTrue(stale.isStale(referenceDate: now))

        let decoded = try JSONDecoder().decode(AppGroupSnapshot.self, from: JSONEncoder().encode(fresh))
        XCTAssertEqual(decoded, fresh)
    }

    func testWidgetReloadPolicyDebouncesOneHzTicksAndTriggersOnDiscreteChange() {
        var policy = WidgetReloadPolicy(minimumIntervalSeconds: 45)
        let t0 = Date(timeIntervalSince1970: 1_700_000_000)
        XCTAssertTrue(policy.shouldReload(primaryBand: "n78", signalQuality: "strong", now: t0))
        XCTAssertFalse(policy.shouldReload(primaryBand: "n78", signalQuality: "strong", now: t0.addingTimeInterval(1)))
        XCTAssertFalse(policy.shouldReload(primaryBand: "n78", signalQuality: "strong", now: t0.addingTimeInterval(30)))
        XCTAssertTrue(policy.shouldReload(primaryBand: "n41", signalQuality: "strong", now: t0.addingTimeInterval(31)))
        XCTAssertFalse(policy.shouldReload(primaryBand: "n41", signalQuality: "strong", now: t0.addingTimeInterval(40)))
        XCTAssertTrue(policy.shouldReload(primaryBand: "n41", signalQuality: "fair", now: t0.addingTimeInterval(41)))
        XCTAssertTrue(policy.shouldReload(primaryBand: "n41", signalQuality: "fair", now: t0.addingTimeInterval(86)))
    }

    func testCopyLatestOtpIntentResolvesFromDemoClient() async throws {
        let code = try await CopyLatestOtpIntent().resolveLatestOtp(client: AgentClient(demoMode: true))
        XCTAssertEqual(code, "482910")
    }

    @MainActor
    func testLiveActivityCoordinatorPublishesSnapshot() {
        LiveActivityCoordinator().publishSnapshot(status: DemoFixtures.status, latestOtpCode: "482910", latestSmsThreadId: "thr_001")
        let loaded = AppGroupSnapshotStore.load()
        XCTAssertEqual(loaded?.carrierName, DemoFixtures.status.carrierName)
        XCTAssertEqual(loaded?.latestOtpCode, "482910")
    }

    func testCompactWanBadgeReflectsLiveNetworkMode() {
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "cellular", networkMode: "5G NR SA"), "5G")
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "cellular", networkMode: "4G LTE-A"), "LTE")
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "cellular", networkMode: "UMTS"), "3G")
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "cellular", networkMode: ""), "Cell")
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "wifi", networkMode: "5G NR SA"), "Wi-Fi")
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "ethernet", networkMode: "4G LTE"), "ETH")
        XCTAssertEqual(AppGroupSnapshot.compactWanBadge(activeWan: "none", networkMode: "4G LTE"), "OFF")
        XCTAssertNil(AppGroupSnapshot.compactWanBadge(activeWan: nil, networkMode: ""))
        #if canImport(ActivityKit)
        XCTAssertEqual(RouterLiveActivityAttributes.wanPillLabel(for: nil, networkMode: "4G LTE"), "LTE")
        XCTAssertEqual(RouterLiveActivityAttributes.wanPillLabel(for: nil, networkMode: ""), "--")
        #endif
    }
}
