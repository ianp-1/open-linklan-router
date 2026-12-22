import Foundation

struct AppGroupSnapshot: Codable, Sendable, Equatable {
    static let appGroupSuite = "group.com.openlinklan.ios"
    static let storageKey = "latest_router_snapshot"
    static let staleThresholdSeconds: TimeInterval = 60

    var updatedAt: Date
    var carrierName: String
    var networkMode: String
    var primaryBand: String
    var rsrp: Double
    var signalQuality: String
    var dlMbps: Double
    var ulMbps: Double
    var batteryPct: Int
    var clientsCount: Int
    var latestOtpCode: String? = nil
    var latestSmsThreadId: String? = nil
    var activeWan: String? = nil
    var wanFailoverActive: Bool? = nil
    var captivePortalActive: Bool? = nil

    func isStale(referenceDate: Date = Date()) -> Bool {
        referenceDate.timeIntervalSince(updatedAt) > Self.staleThresholdSeconds
    }

    static func compactCellularBadge(for networkMode: String?) -> String {
        let mode = (networkMode ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if mode.contains("5g") || mode.contains("nr") { return "5G" }
        if mode.contains("lte") || mode.contains("4g") { return "LTE" }
        if mode.contains("umts") || mode.contains("3g") || mode.contains("hspa") || mode.contains("wcdma") { return "3G" }
        if mode.contains("gsm") || mode.contains("2g") || mode.contains("edge") || mode.contains("gprs") { return "2G" }
        return "Cell"
    }

    static func compactWanBadge(activeWan: String?, networkMode: String? = nil) -> String? {
        switch activeWan?.lowercased() {
        case "cellular":
            return compactCellularBadge(for: networkMode)
        case "wifi":
            return "Wi-Fi"
        case "ethernet":
            return "ETH"
        case "none":
            return "OFF"
        default:
            return nil
        }
    }
}

enum AppGroupSnapshotStore {
    static func save(_ snapshot: AppGroupSnapshot, suiteName: String = AppGroupSnapshot.appGroupSuite) {
        guard let defaults = UserDefaults(suiteName: suiteName),
              let data = try? JSONEncoder().encode(snapshot) else { return }
        defaults.set(data, forKey: AppGroupSnapshot.storageKey)
    }

    static func load(suiteName: String = AppGroupSnapshot.appGroupSuite) -> AppGroupSnapshot? {
        guard let defaults = UserDefaults(suiteName: suiteName),
              let data = defaults.data(forKey: AppGroupSnapshot.storageKey) else { return nil }
        return try? JSONDecoder().decode(AppGroupSnapshot.self, from: data)
    }
}

struct WidgetReloadPolicy: Sendable {
    let minimumIntervalSeconds: TimeInterval
    private var lastReloadAt: Date?
    private var lastBand: String?
    private var lastQuality: String?
    private var lastActiveWan: String?

    init(minimumIntervalSeconds: TimeInterval = 45) {
        self.minimumIntervalSeconds = minimumIntervalSeconds
    }

    mutating func shouldReload(
        primaryBand: String,
        signalQuality: String,
        activeWan: String? = nil,
        now: Date = Date()
    ) -> Bool {
        let discreteChanged = (lastBand != nil && lastBand != primaryBand)
            || (lastQuality != nil && lastQuality != signalQuality)
            || (lastActiveWan != nil && lastActiveWan != activeWan)
        let intervalElapsed = lastReloadAt.map { now.timeIntervalSince($0) >= minimumIntervalSeconds } ?? true
        guard discreteChanged || intervalElapsed else { return false }
        lastReloadAt = now
        lastBand = primaryBand
        lastQuality = signalQuality
        lastActiveWan = activeWan
        return true
    }
}
