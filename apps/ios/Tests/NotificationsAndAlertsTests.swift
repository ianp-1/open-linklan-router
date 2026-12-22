import SwiftUI
import UserNotifications
import XCTest
@testable import OpenLinklan

final class NotificationsAndAlertsTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()

    func testDecodeRouterAlertFromGoldenSseFixture() throws {
        var parser = SseFrameParser()
        var frames = parser.feed(try TestFixtures.data("sms-otp-and-ota.txt", subdirectory: "fixtures/sse"))
        frames.append(contentsOf: parser.finish())

        let alertFrame = try XCTUnwrap(frames.first { $0.event == "RouterAlert" })
        let payload = try XCTUnwrap(alertFrame.data?.data(using: .utf8))
        let event = try decoder.decode(SseEvent.self, from: payload)

        guard case .routerAlert(let data) = event else {
            return XCTFail("Expected .routerAlert event, got \(event)")
        }
        XCTAssertEqual(data.alert.id, "al_wan_failover_1")
        XCTAssertEqual(data.alert.kind, .wanFailover)
        XCTAssertEqual(data.alert.severity, "warn")
        XCTAssertEqual(data.alert.title, "WAN Failover")
        XCTAssertEqual(data.alert.dispatchedSinks, ["web_push"])
        XCTAssertEqual(data.alert.queuedRetries, 0)
    }

    func testDecodeSmsForwardingWebPushAndPushFixtures() async throws {
        let forwarding = try decoder.decode(SmsForwardingConfig.self, from: TestFixtures.data("sms-forwarding.json"))
        XCTAssertFalse(forwarding.sinks.webPush.enabled)
        XCTAssertEqual(forwarding.sinks.webPush.subscriptionCount, 0)
        XCTAssertTrue(RouterAlertConfig.knownSinks.contains("web_push"))

        // Backwards compatibility when web_push is omitted by an older router agent
        let legacyJson = #"{"enabled":true,"extract_otp":true,"sinks":{"bark":{"enabled":false,"server_url":null,"e2e_configured":false,"time_sensitive":true},"ntfy":{"enabled":false,"topic_url":null,"auth_configured":false},"webhook":{"enabled":false,"url":null,"hmac_configured":false},"smtp":{"enabled":false,"host":null,"port":null,"recipient":null,"auth_configured":false},"sms_to_sms":{"enabled":false,"allowlist":[]},"apns":{"enabled":false,"paid_team_opted_in":false,"device_count":0}},"retry_queue":{"max_entries":50,"pending_count":0,"entries":[]}}"#
        let legacy = try decoder.decode(SmsForwardingConfig.self, from: Data(legacyJson.utf8))
        XCTAssertEqual(legacy.sinks.webPush, .default)

        let subs = try decoder.decode(
            WebPushSubscriptionsResponse.self,
            from: TestFixtures.data("services-push-subscriptions.json")
        )
        XCTAssertEqual(subs.subscriptions.count, 1)
        XCTAssertEqual(subs.subscriptions.first?.endpointHost, "push.example.invalid")

        let vapid = try decoder.decode(
            WebPushVapidKeyResponse.self,
            from: TestFixtures.data("services-push-vapid-key.json")
        )
        XCTAssertEqual(vapid.subscriptionCount, 1)
        XCTAssertFalse(vapid.publicKey.isEmpty)

        let client = AgentClient(demoMode: true)
        let fetchedSubs = try await client.fetchPushSubscriptions()
        XCTAssertEqual(fetchedSubs.subscriptions.count, 1)
        let updated = try await client.updateSmsForwarding(
            SmsForwardingUpdateRequest(enabled: true, extractOtp: true, webPushEnabled: true)
        )
        XCTAssertTrue(updated.sinks.webPush.enabled)
        XCTAssertEqual(updated.sinks.webPush.subscriptionCount, 1)
    }

    @MainActor
    func testAlertsDeepLinkRoutesToServicesAutomation() {
        let nav = RouterNavigationStore()
        nav.isNotificationsSheetPresented = true
        let url = URL(string: "openlinklan://alerts")!
        let result = nav.handleDeepLink(url)
        XCTAssertEqual(result?.host, "alerts")
        XCTAssertEqual(nav.selectedTab, .services)
        XCTAssertEqual(nav.servicesSubTab, .automation)
        XCTAssertFalse(nav.isNotificationsSheetPresented)
    }

    @MainActor
    func testLocalNotificationPayloadsAndDeduplication() {
        let now = Date()
        let otpMessage = SmsMessage(
            id: "sms_otp_1",
            threadId: "thr_bank",
            address: "+15550199",
            body: "Your verification code is 918273.",
            direction: "inbound",
            slot: 1,
            timestamp: now,
            unread: true,
            otpCode: "918273",
            deliveryStatus: .received,
            segments: 1,
            encoding: .gsm7
        )
        let otpPayload = LocalNotificationManager.makeSmsPayload(
            from: SseSmsReceivedData(otpCode: "918273", message: otpMessage)
        )
        XCTAssertEqual(otpPayload.title, "OTP 918273 from +15550199")
        XCTAssertEqual(otpPayload.body, otpMessage.body)
        XCTAssertEqual(otpPayload.categoryId, LocalNotificationCategory.smsOtp)
        XCTAssertEqual(otpPayload.deepLink, "openlinklan://sms/thr_bank")
        XCTAssertEqual(otpPayload.otpCode, "918273")
        XCTAssertEqual(otpPayload.interruptionLevel, .timeSensitive)

        let plainMessage = SmsMessage(
            id: "sms_plain_2",
            threadId: "thr_friend",
            address: "CarrierInfo",
            body: "Welcome to Japan roaming.",
            direction: "inbound",
            slot: 1,
            timestamp: now,
            unread: true,
            otpCode: nil,
            deliveryStatus: .received,
            segments: 1,
            encoding: .gsm7
        )
        let plainPayload = LocalNotificationManager.makeSmsPayload(
            from: SseSmsReceivedData(otpCode: nil, message: plainMessage)
        )
        XCTAssertEqual(plainPayload.title, "SMS from CarrierInfo")
        XCTAssertNil(plainPayload.otpCode)
        XCTAssertEqual(plainPayload.deepLink, "openlinklan://sms/thr_friend")
        XCTAssertEqual(plainPayload.interruptionLevel, .active)

        let warnAlert = RouterAlertEvent(
            id: "al_low_bat",
            kind: .lowBattery,
            severity: "warn",
            title: "Low Battery",
            message: "Battery dropped to 12%.",
            timestamp: now,
            dispatchedSinks: ["web_push"],
            queuedRetries: 0
        )
        let warnPayload = LocalNotificationManager.makeAlertPayload(from: warnAlert)
        XCTAssertEqual(warnPayload.title, "Low Battery")
        XCTAssertEqual(warnPayload.body, "Battery dropped to 12%.")
        XCTAssertEqual(warnPayload.categoryId, LocalNotificationCategory.routerAlert)
        XCTAssertEqual(warnPayload.deepLink, "openlinklan://alerts")
        XCTAssertEqual(warnPayload.interruptionLevel, .timeSensitive)

        let infoAlert = RouterAlertEvent(
            id: "al_info",
            kind: .simAutoSwitch,
            severity: "info",
            title: "SIM Switched",
            message: "Active SIM changed to Slot 1.",
            timestamp: now,
            dispatchedSinks: [],
            queuedRetries: 0
        )
        let infoPayload = LocalNotificationManager.makeAlertPayload(from: infoAlert)
        XCTAssertEqual(infoPayload.interruptionLevel, .active)

        let suiteName = "com.openlinklan.tests.localNotif.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let manager = LocalNotificationManager(isDemoMode: true, userDefaults: defaults)
        XCTAssertTrue(manager.isNonInteractiveEnvironment)
        XCTAssertTrue(manager.localNotificationsEnabled)
        XCTAssertTrue(manager.shouldDeliver(id: "alert:1"))
        XCTAssertFalse(manager.shouldDeliver(id: "alert:1"), "Duplicate alert ID must be suppressed")
        XCTAssertTrue(manager.shouldDeliver(id: "alert:2"))

        manager.localNotificationsEnabled = false
        XCTAssertFalse(manager.shouldDeliver(id: "alert:3"), "Disabled manager must suppress delivery")
        manager.localNotificationsEnabled = true
        XCTAssertTrue(manager.shouldDeliver(id: "alert:3"))
    }

    @MainActor
    func testTelemetryStoreAppliesRouterAlertAndClearsUnreadCount() {
        let store = TelemetryStore(hydrated: nil, isDemoMode: false)
        let services = ServicesStore(isDemoMode: true, hydrated: nil)
        let liveActivity = LiveActivityCoordinator()
        XCTAssertTrue(store.recentRouterAlerts.isEmpty)
        XCTAssertEqual(store.unreadNotificationCount, 0)

        let alert = RouterAlertEvent(
            id: "al_thermal_1",
            kind: .thermalThrottle,
            severity: "critical",
            title: "Thermal Throttle",
            message: "Modem reached 62C.",
            timestamp: Date(),
            dispatchedSinks: ["bark", "web_push"],
            queuedRetries: 0
        )
        let event = SseEvent.routerAlert(SseRouterAlertData(timestamp: alert.timestamp, alert: alert))
        store.apply(event: event, servicesStore: services, liveActivity: liveActivity)

        XCTAssertEqual(store.lastRouterAlert, alert)
        XCTAssertEqual(store.recentRouterAlerts.first, alert)
        XCTAssertEqual(store.unreadNotificationCount, 1)

        // Replaying the same alert ID should not increment unread count again
        store.apply(event: event, servicesStore: services, liveActivity: liveActivity)
        XCTAssertEqual(store.recentRouterAlerts.count, 1)
        XCTAssertEqual(store.unreadNotificationCount, 1)

        store.markAllNotificationsRead()
        XCTAssertEqual(store.unreadNotificationCount, 0)

        #if canImport(ActivityKit)
        var calmStatus = DemoFixtures.status
        calmStatus.airplaneMode = false
        calmStatus.captivePortalActive = false
        calmStatus.wanFailoverActive = false
        calmStatus.thermalStage = .normal
        let withFallback = LiveActivityCoordinator.makeContentState(
            from: calmStatus,
            recentAlertBadge: LiveActivityCoordinator.badgeLabel(for: alert)
        )
        XCTAssertEqual(withFallback.alertBadge, "THERMAL")
        #endif

        let session = AppSession(demoMode: true)
        _ = NotificationInboxSheet(session: session)
        XCTAssertEqual(BackgroundRefreshManager.unseenItems(in: ["a3", "a2", "a1"], lastSeenId: "a1", id: { $0 }), ["a3", "a2"])
    }
}
