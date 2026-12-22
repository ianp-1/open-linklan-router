import Foundation

enum DemoMode {
    static var isEnabled: Bool {
        CommandLine.arguments.contains("-demo") || isRunningUnderXCTest
    }

    static var isRunningUnderXCTest: Bool {
        ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
            || NSClassFromString("XCTestCase") != nil
    }
}

enum DemoFixtures {
    private static let decoder = ContractDateCodec.makeDecoder()

    static func load<T: Decodable>(_ name: String) -> T {
        guard let url = Bundle.main.url(forResource: name, withExtension: "json", subdirectory: "fixtures"),
              let data = try? Data(contentsOf: url),
              let decoded = try? decoder.decode(T.self, from: data) else {
            fatalError("Missing or invalid bundled fixture: \(name).json")
        }
        return decoded
    }

    // MARK: - Bundled Contract Fixtures

    static let status: RouterStatus = load("status")
    static let health: HealthStatus = load("health")
    static let telemetryHistory: TelemetryHistory = load("telemetry-history")
    static let diagnosticsBundle: DiagnosticsBundle = load("diagnostics-bundle")
    static let simSlot: SimSlotStatus = load("modem-sim-slot")
    static let euicc: EuiccInfo = load("esim-euicc")
    static let esimNotifications: EsimNotificationsResponse = load("esim-notifications")
    static let modemBands: ModemBandsState = load("modem-bands")
    static let rfDiagnostics: RfDiagnosticsResponse = load("modem-rf-diagnostics")
    static let rfAuto: RfAutoResponse = load("modem-rf-auto")
    static let plmnScan: PlmnScanResponse = load("modem-plmn-scan")
    static let apns: ApnListResponse = load("modem-apns")
    static let smsThreads: SmsThreadsResponse = load("sms-threads")
    static let smsForwarding: SmsForwardingConfig = load("sms-forwarding")
    static let clients: ClientsResponse = load("clients")
    static let softAp: SoftApConfig = load("wifi-softap")
    static let tailscale: TailscaleStatus = load("services-tailscale")
    static let doh: DohStatus = load("services-doh")
    static let traffic: TrafficSummary = load("traffic")
    static let charging: PowerChargingStatus = load("power-charging")
    static let thermals: PowerThermalsStatus = load("power-thermals")
    static let powerHardware: PowerHardwareResponse = load("power-hardware")
    static let thermalGovernor: ThermalGovernorResponse = load("power-thermal-governor")
    static let lcd: LcdSettings = load("lcd-settings")
    static let controls: ControlsState = load("controls")
    static let debloat: DebloatStatus = load("system-debloat")
    static let otaStatus: OtaStatus = load("ota-status")
    static let scheduler: SchedulerConfig = load("services-scheduler")
    static let observabilityStatus: ObservabilityStatus = load("observability")
    static let wan: WanStatus = load("wan")
    static let wanWifiScan: WifiWanScanResponse = load("wan-wifi-scan")
    static let wanWifiProfiles: WifiWanProfilesResponse = load("wan-wifi-profiles")
    static let pluginsList: PluginsListResponse = load("plugins")
    static let vpnList: VpnListResponse = load("vpn")
    static let netDiagnostics: NetDiagnosticsResponse = load("diagnostics-net")
    static let autoSimPolicy: AutoSimPolicyResponse = load("esim-auto-policy")
    static let esimMetadata: EsimMetadataListResponse = load("esim-metadata")
    static let configProfiles: ConfigProfilesResponse = load("config-profiles")
    static let routerAlerts: RouterAlertsResponse = load("services-alerts")
    static let webPushSubscriptions: WebPushSubscriptionsResponse = load("services-push-subscriptions")
    static let webPushVapidKey: WebPushVapidKeyResponse = load("services-push-vapid-key")
    static let speedtest: SpeedtestResponse = load("diagnostics-speedtest")
    static let authTokens: AuthTokenListResponse = load("auth-tokens")

    // MARK: - Synthetic Demo Supplements (no standalone contract fixture)

    static let bootstrapCapabilities: [String] = [
        "multi_wan", "plugins", "vpn_wireguard", "vpn_tailscale", "dns_coordinator",
        "net_diagnostics", "boot_stub_callback_ipc", "rf_auto", "signal_finder",
        "dataplane_tuner", "wifi_acs", "adblock", "desk_battery_care",
        "power_hardware_telemetry", "thermal_governor", "auto_sim", "config_profiles",
        "router_alerts", "telemetry_history", "speedtest",
    ]

    static let wireGuardConfig = WireGuardConfigStatus(
        enabled: true, autoStart: true, endpoint: "198.51.100.10:51820",
        interfaceAddress: "10.66.66.2/32", peerPublicKey: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        allowedIps: ["0.0.0.0/0"], mtu: 1420, persistentKeepalive: 25,
        privateKeyConfigured: true, presharedKeyConfigured: false, status: vpnList.backends[0]
    )

    static let pluginLogs: [String: [String]] = [
        "demo-dns": [
            "2026-12-19T12:00:00.000Z stdout demo-dns started on 127.0.0.1:5355",
            "2026-12-19T12:00:01.200Z stdout filter mode=standard",
        ],
    ]

    static let pluginRawConfigs: [String: [String: JsonValue]] = [
        "demo-dns": ["mode": .string("standard")],
    ]

    static let dataplane = DataplaneStatus(
        tuner: TunerStatus(
            applied: true, tcpCongestion: "bbr", ipv6TcpmssClamped: true,
            rpsIfaces: ["ap0", "ccmni0", "rndis0"], irqDistributed: true,
            tailscaleGomemlimit: "256MiB", tailscaleGogc: 50,
            lastAppliedAt: ContractDateCodec.parseDate("2026-12-20T12:00:00Z"), warnings: []
        ),
        bpfOffload: BpfOffloadStatus(
            activeFilters: ["tether_downstream", "tether_upstream"],
            settingDisabled: false, effectivelyBypassed: false, bypassOwners: []
        ),
        qos: QosConfig(
            enabled: false, uploadMbps: 50, downloadMbps: 250, wanIface: "ccmni0",
            clientCaps: [QosClientCap(clientId: "cli_wifi_01", ip: "192.168.43.20", mac: nil, downloadMbps: 100, uploadMbps: 25)]
        ),
        ttl: TtlConfig(enabled: false, ipv4Ttl: 65, ipv6Hl: 65)
    )

    static let adblock = AdblockStatus(
        enabled: true, localLanDns: true, blocklistEntries: 48_520,
        estimatedRssBytes: 4_194_304, maxRssBytes: 16_777_216, queriesBlocked: 1_284,
        customDeny: ["ads.tracker.example"], customAllow: ["metrics.trusted.example"],
        lastUpdatedAt: ContractDateCodec.parseDate("2026-12-20T12:05:00Z")
    )

    static let wireGuardProfiles = WireGuardProfilesResponse(
        activeProfileId: "home-us",
        killSwitch: false,
        profiles: [
            WireGuardProfileSummary(
                id: "home-us", name: "Home US", active: true, endpoint: "198.51.100.10:51820",
                interfaceAddress: "10.66.66.2/32", peerPublicKey: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                allowedIps: ["0.0.0.0/0", "::/0"], dns: ["1.1.1.1"], mtu: 1420,
                persistentKeepalive: 25, privateKeyConfigured: true, presharedKeyConfigured: false
            ),
            WireGuardProfileSummary(
                id: "eu-frankfurt", name: "Frankfurt Travel", active: false, endpoint: "203.0.113.42:51820",
                interfaceAddress: "10.66.67.5/32", peerPublicKey: "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=",
                allowedIps: ["0.0.0.0/0"], dns: ["9.9.9.9"], mtu: 1380,
                persistentKeepalive: 25, privateKeyConfigured: true, presharedKeyConfigured: true
            ),
        ]
    )

    static let wifiAcsResponse = WifiAcsResponse(
        suppressed: false, suppressionReason: nil, currentChannel: 149,
        recommendedChannel: 36, recommendedFreqMhz: 5180, switched: false,
        scannedAt: ContractDateCodec.parseDate("2026-12-20T12:10:00Z") ?? Date(),
        candidates: [
            WifiAcsChannelScore(channel: 36, freqMhz: 5180, band: "5ghz", bssCount: 1, maxRssiDbm: -82, score: 92),
            WifiAcsChannelScore(channel: 44, freqMhz: 5220, band: "5ghz", bssCount: 2, maxRssiDbm: -74, score: 78),
            WifiAcsChannelScore(channel: 149, freqMhz: 5745, band: "5ghz", bssCount: 4, maxRssiDbm: -61, score: 54),
            WifiAcsChannelScore(channel: 157, freqMhz: 5785, band: "5ghz", bssCount: 3, maxRssiDbm: -68, score: 66),
        ]
    )

    static func telemetryBuckets(window: TelemetryHistoryWindow) -> [TelemetryHistoryBucket] {
        let count = 24
        let stepSeconds = window == .days7 ? 7 * 3600 : 3600
        let now = Date()
        return (0..<count).map { idx in
            let offset = Double((count - 1 - idx) * stepSeconds)
            let phase = Double(idx) / 4.0
            return TelemetryHistoryBucket(
                timestamp: now.addingTimeInterval(-offset),
                bucketSeconds: window == .days7 ? 3600 : 300,
                sampleCount: window == .days7 ? 360 : 30,
                rsrp: (-86.0 + sin(phase) * 6.0).rounded(),
                sinr: ((14.5 + cos(phase) * 3.5) * 10).rounded() / 10,
                rfScore: Int(min(98, max(55, 86 + sin(phase) * 8))),
                caBandwidthMhz: 100.0,
                rttMs: ((22.0 + abs(sin(phase)) * 18.0) * 10).rounded() / 10,
                lossPct: idx == 11 ? 2.5 : 0.0,
                dlMbps: ((128.0 + sin(phase) * 34.0) * 10).rounded() / 10,
                ulMbps: ((34.0 + cos(phase) * 8.0) * 10).rounded() / 10,
                eventMarker: idx == 11 ? "WAN quality check" : nil
            )
        }
    }
}
