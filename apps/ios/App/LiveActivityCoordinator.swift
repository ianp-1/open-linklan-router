import Foundation
import Observation
import WidgetKit
#if canImport(ActivityKit)
import ActivityKit
#endif

@MainActor
@Observable
final class LiveActivityCoordinator {
    private var reloadPolicy = WidgetReloadPolicy(minimumIntervalSeconds: 45)
    private var lastActivityUpdateAt: Date = .distantPast
    private var lastActivityWan: String?
    private var lastActivityAlert: String?
    private(set) var isLiveActivityRunning = false
    private(set) var lastLiveActivityError: String?

    init() {
        refreshLiveActivityState()
    }

    var isLiveActivitySupported: Bool {
        #if canImport(ActivityKit)
        ActivityAuthorizationInfo().areActivitiesEnabled
        #else
        false
        #endif
    }

    func refreshLiveActivityState() {
        #if canImport(ActivityKit)
        isLiveActivityRunning = !Activity<RouterLiveActivityAttributes>.activities.isEmpty
        #else
        isLiveActivityRunning = false
        #endif
    }

    static func badgeLabel(for alert: RouterAlertEvent) -> String {
        switch alert.kind {
        case .lowBattery: "LOW BATT"
        case .quotaWarn, .quotaCap: "QUOTA"
        case .thermalThrottle: "THERMAL"
        case .wanFailover: "FAILOVER"
        case .captivePortal: "PORTAL"
        case .simAutoSwitch: "SIM SWITCH"
        case .unknownClient: "NEW CLIENT"
        default: alert.title.uppercased()
        }
    }

    func publishSnapshot(
        status: RouterStatus,
        latestOtpCode: String? = nil,
        latestSmsThreadId: String? = nil,
        recentAlertBadge: String? = nil,
        activeRouterAlert: RouterAlertEvent? = nil,
        now: Date = Date()
    ) {
        let resolvedAlertBadge = recentAlertBadge ?? activeRouterAlert.map(Self.badgeLabel(for:))
        let snapshot = AppGroupSnapshot(
            updatedAt: status.timestamp,
            carrierName: status.carrierName,
            networkMode: status.networkMode,
            primaryBand: status.primaryBand,
            rsrp: status.rsrp,
            signalQuality: status.signalQuality.rawValue,
            dlMbps: status.dlMbps,
            ulMbps: status.ulMbps,
            batteryPct: status.batteryPct,
            clientsCount: status.clientsCount,
            latestOtpCode: latestOtpCode,
            latestSmsThreadId: latestSmsThreadId,
            activeWan: status.activeWan?.rawValue,
            wanFailoverActive: status.wanFailoverActive,
            captivePortalActive: status.captivePortalActive
        )
        AppGroupSnapshotStore.save(snapshot)
        if reloadPolicy.shouldReload(
            primaryBand: status.primaryBand,
            signalQuality: status.signalQuality.rawValue,
            activeWan: status.activeWan?.rawValue,
            now: now
        ) {
            WidgetCenter.shared.reloadTimelines(ofKind: "OpenLinklanSignalWidget")
        }
        updateLiveActivityIfRunning(status: status, recentAlertBadge: resolvedAlertBadge, now: now)
    }

    #if canImport(ActivityKit)
    static func makeContentState(
        from status: RouterStatus,
        recentAlertBadge: String? = nil
    ) -> RouterLiveActivityAttributes.ContentState {
        let statusBadge = RouterLiveActivityAttributes.alertBadge(
            thermalStage: status.thermalStage?.rawValue,
            wanFailoverActive: status.wanFailoverActive,
            captivePortalActive: status.captivePortalActive,
            airplaneMode: status.airplaneMode
        )
        return RouterLiveActivityAttributes.ContentState(
            activeWan: RouterLiveActivityAttributes.wanPillLabel(for: status.activeWan?.rawValue, networkMode: status.networkMode),
            carrierName: status.carrierName,
            primaryBand: status.primaryBand,
            rsrp: status.rsrp,
            signalQuality: status.signalQuality.rawValue,
            dlMbps: status.airplaneMode ? 0 : status.dlMbps,
            ulMbps: status.airplaneMode ? 0 : status.ulMbps,
            batteryPct: status.batteryPct,
            alertBadge: statusBadge ?? recentAlertBadge,
            updatedAt: status.timestamp
        )
    }

    func startLiveActivity(status: RouterStatus, now: Date = Date()) {
        lastLiveActivityError = nil
        let state = Self.makeContentState(from: status)
        let content = ActivityContent(state: state, staleDate: now.addingTimeInterval(AppGroupSnapshot.staleThresholdSeconds))
        let hasExisting = !Activity<RouterLiveActivityAttributes>.activities.isEmpty
        if hasExisting {
            isLiveActivityRunning = true
            lastActivityUpdateAt = now
            lastActivityWan = state.activeWan
            lastActivityAlert = state.alertBadge
            Task {
                await Self.updateAllActivities(content: content)
            }
            return
        }
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            lastLiveActivityError = "Live Activities are disabled in iOS Settings for OpenLinklan."
            isLiveActivityRunning = false
            return
        }
        let attributes = RouterLiveActivityAttributes(routerName: status.deviceName)
        do {
            _ = try Activity<RouterLiveActivityAttributes>.request(
                attributes: attributes,
                content: content,
                pushType: nil
            )
            isLiveActivityRunning = true
            lastActivityUpdateAt = now
            lastActivityWan = state.activeWan
            lastActivityAlert = state.alertBadge
        } catch {
            lastLiveActivityError = error.localizedDescription
            refreshLiveActivityState()
        }
    }

    func updateLiveActivityIfRunning(status: RouterStatus, recentAlertBadge: String? = nil, now: Date = Date()) {
        guard !Activity<RouterLiveActivityAttributes>.activities.isEmpty else {
            if isLiveActivityRunning { isLiveActivityRunning = false }
            return
        }
        isLiveActivityRunning = true
        let state = Self.makeContentState(from: status, recentAlertBadge: recentAlertBadge)
        let discreteChanged = state.activeWan != lastActivityWan || state.alertBadge != lastActivityAlert
        guard discreteChanged || now.timeIntervalSince(lastActivityUpdateAt) >= 2.0 else { return }
        lastActivityUpdateAt = now
        lastActivityWan = state.activeWan
        lastActivityAlert = state.alertBadge
        let content = ActivityContent(state: state, staleDate: now.addingTimeInterval(AppGroupSnapshot.staleThresholdSeconds))
        Task {
            await Self.updateAllActivities(content: content)
        }
    }

    func endLiveActivity() {
        isLiveActivityRunning = false
        lastLiveActivityError = nil
        guard !Activity<RouterLiveActivityAttributes>.activities.isEmpty else { return }
        Task {
            await Self.endAllActivities()
        }
    }

    nonisolated private static func updateAllActivities(
        content: ActivityContent<RouterLiveActivityAttributes.ContentState>
    ) async {
        for activity in Activity<RouterLiveActivityAttributes>.activities {
            await activity.update(content)
        }
    }

    nonisolated private static func endAllActivities() async {
        for activity in Activity<RouterLiveActivityAttributes>.activities {
            await activity.end(nil, dismissalPolicy: .immediate)
        }
    }
    #else
    func startLiveActivity(status: RouterStatus, now: Date = Date()) {}
    func updateLiveActivityIfRunning(status: RouterStatus, recentAlertBadge: String? = nil, now: Date = Date()) {}
    func endLiveActivity() {}
    #endif
}
