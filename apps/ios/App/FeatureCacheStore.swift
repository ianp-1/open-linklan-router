import Foundation
import Observation

@MainActor
@Observable
final class FeatureCacheStore {
    var modemBands: ModemBandsState?
    var rfDiagnostics: RfDiagnosticsResponse?
    var rfAuto: RfAutoResponse?
    var apns: ApnListResponse?
    var esimAutoPolicy: AutoSimPolicyResponse?
    var esimMetadata: EsimMetadataListResponse?
    var smsThreads: SmsThreadsResponse?
    var softAp: SoftApConfig?
    var tailscale: TailscaleStatus?
    var wireGuardConfig: WireGuardConfigStatus?
    var wireGuardProfiles: WireGuardProfilesResponse?
    var vpnList: VpnListResponse?
    var doh: DohStatus?
    var adblock: AdblockStatus?
    var dataplane: DataplaneStatus?
    var traffic: TrafficSummary?
    var configProfiles: ConfigProfilesResponse?
    var plugins: PluginsListResponse?
    var routerAlerts: RouterAlertsResponse?
    var thermalGovernor: ThermalGovernorResponse?
    var powerHardware: PowerHardwareResponse?
    var debloat: DebloatStatus?
    var diagnosticsBundle: DiagnosticsBundle?
    var netDiagnostics: NetDiagnosticsResponse?
    var controls: ControlsState?
    var observability: ObservabilityStatus?
    var scheduler: SchedulerConfig?

    init(isDemoMode: Bool = false) {
        guard isDemoMode else { return }
        modemBands = DemoFixtures.modemBands
        rfDiagnostics = DemoFixtures.rfDiagnostics
        rfAuto = DemoFixtures.rfAuto
        apns = DemoFixtures.apns
        esimAutoPolicy = DemoFixtures.autoSimPolicy
        esimMetadata = DemoFixtures.esimMetadata
        smsThreads = DemoFixtures.smsThreads
        softAp = DemoFixtures.softAp
        tailscale = DemoFixtures.tailscale
        wireGuardConfig = DemoFixtures.wireGuardConfig
        wireGuardProfiles = DemoFixtures.wireGuardProfiles
        vpnList = DemoFixtures.vpnList
        doh = DemoFixtures.doh
        adblock = DemoFixtures.adblock
        dataplane = DemoFixtures.dataplane
        traffic = DemoFixtures.traffic
        configProfiles = DemoFixtures.configProfiles
        plugins = DemoFixtures.pluginsList
        routerAlerts = DemoFixtures.routerAlerts
        thermalGovernor = DemoFixtures.thermalGovernor
        powerHardware = DemoFixtures.powerHardware
        debloat = DemoFixtures.debloat
        diagnosticsBundle = DemoFixtures.diagnosticsBundle
        netDiagnostics = DemoFixtures.netDiagnostics
        controls = DemoFixtures.controls
        observability = DemoFixtures.observabilityStatus
        scheduler = DemoFixtures.scheduler
    }

    func clear() {
        modemBands = nil
        rfDiagnostics = nil
        rfAuto = nil
        apns = nil
        esimAutoPolicy = nil
        esimMetadata = nil
        smsThreads = nil
        softAp = nil
        tailscale = nil
        wireGuardConfig = nil
        wireGuardProfiles = nil
        vpnList = nil
        doh = nil
        adblock = nil
        dataplane = nil
        traffic = nil
        configProfiles = nil
        plugins = nil
        routerAlerts = nil
        thermalGovernor = nil
        powerHardware = nil
        debloat = nil
        diagnosticsBundle = nil
        netDiagnostics = nil
        controls = nil
        observability = nil
        scheduler = nil
    }
}
