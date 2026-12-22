import Foundation
#if canImport(ActivityKit)
import ActivityKit

struct RouterLiveActivityAttributes: ActivityAttributes, Sendable {
    var routerName: String

    struct ContentState: Codable, Hashable, Sendable {
        var activeWan: String
        var carrierName: String
        var primaryBand: String
        var rsrp: Double
        var signalQuality: String
        var dlMbps: Double
        var ulMbps: Double
        var batteryPct: Int
        var alertBadge: String?
        var updatedAt: Date
    }

    static func wanPillLabel(for raw: String?, networkMode: String? = nil) -> String {
        if let badge = AppGroupSnapshot.compactWanBadge(activeWan: raw, networkMode: networkMode) {
            return badge
        }
        if let mode = networkMode?.trimmingCharacters(in: .whitespacesAndNewlines), !mode.isEmpty {
            return AppGroupSnapshot.compactCellularBadge(for: mode)
        }
        return "--"
    }

    static func alertBadge(
        thermalStage: String?,
        wanFailoverActive: Bool?,
        captivePortalActive: Bool?,
        airplaneMode: Bool = false
    ) -> String? {
        if airplaneMode { return "Radio Off" }
        if captivePortalActive == true { return "Captive Portal" }
        if let stage = thermalStage?.lowercased(), stage != "normal", !stage.isEmpty {
            return "Thermal \(stage.capitalized)"
        }
        if wanFailoverActive == true { return "Failover" }
        return nil
    }

    static func contentState(from snapshot: AppGroupSnapshot, thermalStage: String? = nil) -> ContentState {
        ContentState(
            activeWan: wanPillLabel(for: snapshot.activeWan, networkMode: snapshot.networkMode),
            carrierName: snapshot.carrierName,
            primaryBand: snapshot.primaryBand,
            rsrp: snapshot.rsrp,
            signalQuality: snapshot.signalQuality,
            dlMbps: snapshot.dlMbps,
            ulMbps: snapshot.ulMbps,
            batteryPct: snapshot.batteryPct,
            alertBadge: alertBadge(
                thermalStage: thermalStage,
                wanFailoverActive: snapshot.wanFailoverActive,
                captivePortalActive: snapshot.captivePortalActive
            ),
            updatedAt: snapshot.updatedAt
        )
    }
}
#endif
