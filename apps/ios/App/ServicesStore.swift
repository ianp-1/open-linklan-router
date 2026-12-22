import Foundation
import Observation

@MainActor
@Observable
final class ServicesStore {
    var wanStatus: WanStatus?
    var lastWanState: SseWanStateData?
    var capabilities: [String]?
    var pluginsSummary: [PluginSummary]?
    var tunnels: [VpnStatus]?

    init(isDemoMode: Bool, hydrated: BootstrapSnapshot?) {
        self.wanStatus = isDemoMode ? DemoFixtures.wan : nil
        self.capabilities = hydrated?.capabilities ?? (isDemoMode ? DemoFixtures.bootstrapCapabilities : nil)
        self.pluginsSummary = hydrated?.plugins ?? (isDemoMode ? DemoFixtures.netDiagnostics.plugins : nil)
        self.tunnels = hydrated?.tunnels ?? (isDemoMode ? DemoFixtures.vpnList.backends : nil)
    }

    func apply(bootstrap: BootstrapSnapshot) {
        capabilities = bootstrap.capabilities
        pluginsSummary = bootstrap.plugins
        tunnels = bootstrap.tunnels
    }

    func clearPlatformCache() {
        capabilities = nil
        pluginsSummary = nil
        tunnels = nil
    }

    func syncStatus(from wan: WanStatus, into telemetryStore: TelemetryStore) {
        var next = telemetryStore.status
        next.activeWan = wan.activeWan
        next.wanFailoverActive = wan.failoverActive
        next.captivePortalActive = wan.captivePortal.state != .clear
        next.ethernetRole = wan.ethernet.role
        next.wifiWanSsid = wan.wifi.connectedSsid
        if next != telemetryStore.status { telemetryStore.status = next }
    }

    func applyWanState(_ wan: SseWanStateData, into telemetryStore: TelemetryStore) {
        lastWanState = wan
        var next = telemetryStore.status
        next.activeWan = wan.activeWan
        next.wanFailoverActive = wan.failoverActive
        next.captivePortalActive = wan.captiveState != .clear
        next.ethernetRole = wan.ethernetRole
        next.wifiWanSsid = wan.wifiWanSsid
        if next != telemetryStore.status { telemetryStore.status = next }
        if var current = wanStatus {
            current.activeWan = wan.activeWan
            current.activeIface = wan.activeIface
            current.mode = wan.mode
            current.failoverActive = wan.failoverActive
            current.ethernet.role = wan.ethernetRole
            current.ethernet.quietAp = wan.quietAp
            current.captivePortal.state = wan.captiveState
            current.captivePortal.assistRemainingS = wan.assistRemainingS
            current.wifi.radioEnabled = wan.wifiRadioEnabled
            current.wifi.connectedSsid = wan.wifiWanSsid
            current.wifi.concurrency = wan.wifiConcurrency
            current.updatedAt = wan.timestamp
            if current != wanStatus { wanStatus = current }
        }
    }
}
