import BackgroundTasks
import Foundation

private final class UncheckedBGAppRefreshTaskBox: @unchecked Sendable {
    let task: BGAppRefreshTask
    init(_ task: BGAppRefreshTask) {
        self.task = task
    }
}

@MainActor
final class BackgroundRefreshManager {
    static let shared = BackgroundRefreshManager()
    static let taskIdentifier = "com.openlinklan.ios.alert-refresh"
    static let lastSeenAlertIdKey = "openlinklan.bgRefresh.lastSeenAlertId"
    static let lastSeenSmsIdKey = "openlinklan.bgRefresh.lastSeenSmsId"

    private var isRegistered = false
    private var sessionProvider: (@MainActor () -> AppSession?)?

    private var isNonInteractiveEnvironment: Bool {
        DemoMode.isEnabled || DemoMode.isRunningUnderXCTest
    }

    private init() {}

    func register(sessionProvider: @escaping @MainActor () -> AppSession?) {
        self.sessionProvider = sessionProvider
        guard !isRegistered, !isNonInteractiveEnvironment else { return }
        isRegistered = true
        _ = BGTaskScheduler.shared.register(forTaskWithIdentifier: Self.taskIdentifier, using: nil) { [weak self] task in
            guard let refreshTask = task as? BGAppRefreshTask else {
                task.setTaskCompleted(success: false)
                return
            }
            let box = UncheckedBGAppRefreshTaskBox(refreshTask)
            Task { @MainActor [weak self] in
                guard let self else {
                    box.task.setTaskCompleted(success: false)
                    return
                }
                self.handleRefreshTask(box)
            }
        }
    }

    func scheduleNextRefresh() {
        guard !isNonInteractiveEnvironment else { return }
        let request = BGAppRefreshTaskRequest(identifier: Self.taskIdentifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        do {
            try BGTaskScheduler.shared.submit(request)
        } catch {
            // Expected on Simulator or when Background App Refresh is disabled.
        }
    }

    private func handleRefreshTask(_ box: UncheckedBGAppRefreshTaskBox) {
        scheduleNextRefresh()
        guard let session = sessionProvider?(), !session.isDemoMode else {
            box.task.setTaskCompleted(success: true)
            return
        }
        let work = Task { @MainActor in
            let ok = await Self.performCatchUp(
                client: session.client,
                notifications: session.localNotifications,
                telemetryStore: session.telemetryStore
            )
            box.task.setTaskCompleted(success: ok)
        }
        box.task.expirationHandler = {
            work.cancel()
        }
    }

    @discardableResult
    static func performCatchUp(
        client: AgentClient,
        notifications: LocalNotificationManager,
        telemetryStore: TelemetryStore,
        userDefaults: UserDefaults = .standard
    ) async -> Bool {
        async let alertsReq: RouterAlertsResponse? = try? await client.fetchRouterAlerts(forceRefresh: true)
        async let smsReq: SmsThreadsResponse? = try? await client.fetchSmsThreads(forceRefresh: true)
        let (alertsResp, smsResp) = await (alertsReq, smsReq)
        guard !Task.isCancelled else { return false }

        if let alertsResp {
            let sortedAlerts = alertsResp.recentAlerts.sorted { $0.timestamp > $1.timestamp }
            telemetryStore.seedRouterAlerts(sortedAlerts)
            let lastSeenAlertId = userDefaults.string(forKey: lastSeenAlertIdKey)
            if let lastSeenAlertId, !lastSeenAlertId.isEmpty {
                let unseen = unseenItems(in: sortedAlerts, lastSeenId: lastSeenAlertId, id: \.id)
                for alert in unseen.reversed() {
                    notifications.deliver(alert: alert)
                }
            }
            if let newestId = sortedAlerts.first?.id {
                userDefaults.set(newestId, forKey: lastSeenAlertIdKey)
            }
        }

        if let smsResp {
            let inbound = smsResp.threads
                .flatMap(\.messages)
                .filter { $0.direction.lowercased() == "inbound" }
                .sorted { $0.timestamp > $1.timestamp }
            let lastSeenSmsId = userDefaults.string(forKey: lastSeenSmsIdKey)
            if let lastSeenSmsId, !lastSeenSmsId.isEmpty {
                let unseen = unseenItems(in: inbound, lastSeenId: lastSeenSmsId, id: \.id)
                for msg in unseen.reversed() {
                    notifications.deliver(sms: SseSmsReceivedData(otpCode: msg.otpCode, message: msg))
                }
            }
            if let newestId = inbound.first?.id {
                userDefaults.set(newestId, forKey: lastSeenSmsIdKey)
            }
        }

        return alertsResp != nil || smsResp != nil
    }

    static func unseenItems<T>(in newestFirst: [T], lastSeenId: String, id: (T) -> String) -> [T] {
        var result: [T] = []
        for item in newestFirst {
            if id(item) == lastSeenId { break }
            result.append(item)
        }
        return result
    }
}
