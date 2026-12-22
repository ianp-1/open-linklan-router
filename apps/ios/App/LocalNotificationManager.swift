import Foundation
import Observation
import UserNotifications
#if canImport(UIKit)
import UIKit
#endif

enum LocalNotificationCategory {
    static let smsOtp = "LINKLAN_SMS_OTP"
    static let routerAlert = "LINKLAN_ROUTER_ALERT"
}

enum LocalNotificationAction {
    static let copyOtp = "COPY_OTP"
}

struct LocalNotificationPayload: Sendable, Equatable {
    let id: String
    let title: String
    let body: String
    let categoryId: String
    let deepLink: String
    let otpCode: String?
    let interruptionLevel: UNNotificationInterruptionLevel
}

private final class NotificationCenterDelegateBridge: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private let onCopyOtp: @Sendable (String) -> Void
    private let onDeepLink: @Sendable (URL) -> Void

    init(
        onCopyOtp: @escaping @Sendable (String) -> Void,
        onDeepLink: @escaping @Sendable (URL) -> Void
    ) {
        self.onCopyOtp = onCopyOtp
        self.onDeepLink = onDeepLink
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .list, .sound])
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let userInfo = response.notification.request.content.userInfo
        if response.actionIdentifier == LocalNotificationAction.copyOtp,
           let otp = userInfo["otpCode"] as? String,
           !otp.isEmpty {
            onCopyOtp(otp)
        } else if let rawLink = userInfo["deepLink"] as? String,
                  let url = URL(string: rawLink) {
            onDeepLink(url)
        }
        completionHandler()
    }
}

@MainActor
@Observable
final class LocalNotificationManager {
    static let enabledDefaultsKey = "openlinklan.localNotifications.enabled"
    private static let maxDeliveredIds = 128

    var localNotificationsEnabled: Bool {
        didSet {
            userDefaults.set(localNotificationsEnabled, forKey: Self.enabledDefaultsKey)
        }
    }
    private(set) var authorizationStatus: UNAuthorizationStatus = .notDetermined
    var onDeepLink: ((URL) -> Void)?

    let isDemoMode: Bool
    private let userDefaults: UserDefaults
    private var deliveredIds: Set<String> = []
    private var deliveredOrder: [String] = []
    private var delegateBridge: NotificationCenterDelegateBridge?
    private var isConfigured = false

    var isNonInteractiveEnvironment: Bool {
        isDemoMode
            || ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
            || DemoMode.isRunningUnderXCTest
    }

    init(isDemoMode: Bool = DemoMode.isEnabled, userDefaults: UserDefaults = .standard) {
        self.isDemoMode = isDemoMode
        self.userDefaults = userDefaults
        if userDefaults.object(forKey: Self.enabledDefaultsKey) != nil {
            self.localNotificationsEnabled = userDefaults.bool(forKey: Self.enabledDefaultsKey)
        } else {
            self.localNotificationsEnabled = true
        }
    }

    func configureIfNeeded() {
        guard !isConfigured, !isNonInteractiveEnvironment else { return }
        isConfigured = true
        let bridge = NotificationCenterDelegateBridge(
            onCopyOtp: { otp in
                Task { @MainActor in
                    #if canImport(UIKit)
                    UIPasteboard.general.string = otp
                    #endif
                }
            },
            onDeepLink: { [weak self] url in
                Task { @MainActor [weak self] in
                    self?.onDeepLink?(url)
                }
            }
        )
        delegateBridge = bridge
        let center = UNUserNotificationCenter.current()
        center.delegate = bridge

        let copyOtpAction = UNNotificationAction(
            identifier: LocalNotificationAction.copyOtp,
            title: "Copy OTP",
            options: []
        )
        let smsCategory = UNNotificationCategory(
            identifier: LocalNotificationCategory.smsOtp,
            actions: [copyOtpAction],
            intentIdentifiers: [],
            options: []
        )
        let alertCategory = UNNotificationCategory(
            identifier: LocalNotificationCategory.routerAlert,
            actions: [],
            intentIdentifiers: [],
            options: []
        )
        center.setNotificationCategories([smsCategory, alertCategory])
        Task { await refreshAuthorizationStatus() }
    }

    func refreshAuthorizationStatus() async {
        guard !isNonInteractiveEnvironment else { return }
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        authorizationStatus = settings.authorizationStatus
    }

    @discardableResult
    func requestAuthorization() async -> Bool {
        guard !isNonInteractiveEnvironment else { return false }
        configureIfNeeded()
        let granted = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])) ?? false
        await refreshAuthorizationStatus()
        return granted
    }

    func shouldDeliver(id: String) -> Bool {
        guard localNotificationsEnabled, !id.isEmpty else { return false }
        guard !deliveredIds.contains(id) else { return false }
        deliveredIds.insert(id)
        deliveredOrder.append(id)
        if deliveredOrder.count > Self.maxDeliveredIds {
            let overflow = deliveredOrder.count - Self.maxDeliveredIds
            for removed in deliveredOrder.prefix(overflow) {
                deliveredIds.remove(removed)
            }
            deliveredOrder.removeFirst(overflow)
        }
        return true
    }

    func deliver(sms: SseSmsReceivedData) {
        deliver(payload: Self.makeSmsPayload(from: sms))
    }

    func deliver(alert: RouterAlertEvent) {
        deliver(payload: Self.makeAlertPayload(from: alert))
    }

    func deliver(payload: LocalNotificationPayload) {
        guard shouldDeliver(id: payload.id) else { return }
        guard !isNonInteractiveEnvironment else { return }
        configureIfNeeded()
        let content = UNMutableNotificationContent()
        content.title = payload.title
        content.body = payload.body
        content.sound = .default
        content.categoryIdentifier = payload.categoryId
        content.interruptionLevel = payload.interruptionLevel
        var info: [AnyHashable: Any] = ["deepLink": payload.deepLink]
        if let otp = payload.otpCode {
            info["otpCode"] = otp
        }
        content.userInfo = info
        let request = UNNotificationRequest(identifier: payload.id, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(request, withCompletionHandler: nil)
    }

    static func makeSmsPayload(from sms: SseSmsReceivedData) -> LocalNotificationPayload {
        let rawOtp = (sms.otpCode ?? sms.message.otpCode)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let validOtp = (rawOtp?.isEmpty == false) ? rawOtp : nil
        let trimmedAddress = sms.message.address.trimmingCharacters(in: .whitespacesAndNewlines)
        let sender = trimmedAddress.isEmpty ? "Router" : trimmedAddress
        let title = validOtp.map { "OTP \($0) from \(sender)" } ?? "SMS from \(sender)"
        return LocalNotificationPayload(
            id: "sms:\(sms.message.id)",
            title: title,
            body: sms.message.body,
            categoryId: LocalNotificationCategory.smsOtp,
            deepLink: "openlinklan://sms/\(sms.message.threadId)",
            otpCode: validOtp,
            interruptionLevel: validOtp != nil ? .timeSensitive : .active
        )
    }

    static func makeAlertPayload(from alert: RouterAlertEvent) -> LocalNotificationPayload {
        let severity = alert.severity.lowercased()
        let level: UNNotificationInterruptionLevel = (severity == "critical" || severity == "warn") ? .timeSensitive : .active
        return LocalNotificationPayload(
            id: "alert:\(alert.id)",
            title: alert.title,
            body: alert.message,
            categoryId: LocalNotificationCategory.routerAlert,
            deepLink: "openlinklan://alerts",
            otpCode: nil,
            interruptionLevel: level
        )
    }
}
