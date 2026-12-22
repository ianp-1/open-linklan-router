import Foundation

extension AgentClient {
    // MARK: - Core Status, Telemetry & System

    func fetchBootstrap(forceRefresh: Bool = false) async throws -> BootstrapSnapshot {
        try await demoGet("/api/bootstrap", forceRefresh: forceRefresh) { store in
            await BootstrapSnapshot(
                status: store.status,
                history: DemoFixtures.telemetryHistory,
                clients: store.clients,
                charging: store.charging,
                thermals: store.thermals,
                ota: store.otaStatus,
                lcd: store.lcd,
                observability: store.observability,
                capabilities: DemoFixtures.bootstrapCapabilities,
                plugins: store.pluginSummaries(),
                tunnels: store.vpn.backends
            )
        }
    }
    func fetchHealth() async throws -> HealthStatus { try await demoGet("/api/health") { _ in DemoFixtures.health } }
    func fetchStatus() async throws -> RouterStatus { try await demoGet("/api/status") { _ in DemoFixtures.status } }
    func fetchTelemetryHistory() async throws -> TelemetryHistory { try await demoGet("/api/telemetry/history") { _ in DemoFixtures.telemetryHistory } }
    func fetchTelemetryHistory(window: TelemetryHistoryWindow, forceRefresh: Bool = false) async throws -> TelemetryHistory {
        try await demoGet("/api/telemetry/history", query: [URLQueryItem(name: "window", value: window.rawValue)], forceRefresh: forceRefresh) {
            await $0.fetchTelemetryHistory(window: window)
        }
    }
    func fetchDiagnosticsBundle() async throws -> DiagnosticsBundle { try await demoGet("/api/diagnostics/bundle") { _ in DemoFixtures.diagnosticsBundle } }
    func fetchNetDiagnostics(forceRefresh: Bool = false) async throws -> NetDiagnosticsResponse { try await demoGet("/api/diagnostics/net", forceRefresh: forceRefresh) { await $0.fetchNetDiagnostics() } }
    func rebootRouter() async throws -> ActionAcceptedResponse { try await demoSend("/api/system/reboot") { _ in ActionAcceptedResponse(ok: true, delayS: 3, message: "Demo router reboot scheduled.") } }
    func resetModem() async throws -> ActionAcceptedResponse { try await demoSend("/api/modem/reset") { _ in ActionAcceptedResponse(ok: true, delayS: 3, message: "Demo modem reset triggered.") } }

    // MARK: - SIM, eSIM, Auto-SIM & ES10b Proxy

    func fetchSimSlot(forceRefresh: Bool = false) async throws -> SimSlotStatus { try await demoGet("/api/modem/sim-slot", forceRefresh: forceRefresh) { await $0.simSlot } }
    func setSimSlot(_ slot: Int) async throws -> SimSlotStatus { try await demoSend("/api/modem/sim-slot", .put, body: ["slot": slot]) { await $0.setSimSlot(slot) } }
    func fetchEuicc(forceRefresh: Bool = false) async throws -> EuiccInfo { try await demoGet("/api/esim/euicc", forceRefresh: forceRefresh) { await $0.euicc } }
    func enableEsimProfile(iccid: String) async throws -> EsimActionResponse { try await demoSend("/api/esim/profiles/\(iccid)/enable") { await $0.enableEsim(iccid: iccid) } }
    func disableEsimProfile(iccid: String) async throws -> EsimActionResponse { try await demoSend("/api/esim/profiles/\(iccid)/disable") { await $0.disableEsim(iccid: iccid) } }
    func deleteEsimProfile(iccid: String) async throws -> EsimActionResponse { try await demoSend("/api/esim/profiles/\(iccid)", .delete) { await $0.deleteEsim(iccid: iccid) } }
    func setEsimNickname(iccid: String, nickname: String) async throws -> EsimProfile { try await demoSend("/api/esim/profiles/\(iccid)", .patch, body: ["nickname": nickname]) { await $0.setEsimNickname(iccid: iccid, nickname: nickname) } }
    func downloadEsim(_ body: EsimDownloadRequest) async throws -> EsimDownloadAcceptedResponse { try await demoSend("/api/esim/download", body: body) { await $0.downloadEsim(body) } }
    func cancelEsimDownload() async throws -> EsimDownloadCancelResponse { try await demoSend("/api/esim/download/cancel") { await $0.cancelEsimDownload() } }
    func fetchEsimNotifications(forceRefresh: Bool = false) async throws -> EsimNotificationsResponse { try await demoGet("/api/esim/notifications", forceRefresh: forceRefresh) { await $0.esimNotifications } }
    func flushEsimNotifications() async throws -> EsimNotificationFlushResponse { try await demoSend("/api/esim/notifications/flush") { await $0.flushNotifications() } }
    func fetchAutoSimPolicy(forceRefresh: Bool = false) async throws -> AutoSimPolicyResponse { try await demoGet("/api/esim/auto-policy", forceRefresh: forceRefresh) { await $0.autoSimPolicy } }
    func updateAutoSimPolicy(_ config: AutoSimPolicyConfig) async throws -> AutoSimPolicyResponse { try await demoSend("/api/esim/auto-policy", .put, body: config) { await $0.updateAutoSimPolicy(config) } }
    func fetchEsimMetadata(forceRefresh: Bool = false) async throws -> EsimMetadataListResponse { try await demoGet("/api/esim/metadata", forceRefresh: forceRefresh) { await $0.esimMetadata } }
    func upsertEsimMetadata(profileKey: String, request: EsimProfileMetadataUpdateRequest) async throws -> EsimProfileMetadata {
        try await demoSend("/api/esim/metadata/\(profileKey.urlPathSegment)", .put, body: request) { try await $0.upsertEsimMetadata(profileKey: profileKey, request: request) }
    }
    func deleteEsimMetadata(profileKey: String) async throws -> EsimMetadataListResponse {
        try await demoSend("/api/esim/metadata/\(profileKey.urlPathSegment)", .delete) { await $0.deleteEsimMetadata(profileKey: profileKey) }
    }

    func es10bChallenge(slot: Int = 1) async throws -> Es10bChallengeResponse {
        try await demoSend("/api/esim/es10b/challenge", body: ["slot": slot]) { _ in
            Es10bChallengeResponse(slot: slot, euiccChallenge: "AQIDBAUGBwgJCgsMDQ4PEA==", euiccInfo1: "vyAjggIBAKkMCgoAAAAAAAAAAAAAAACqDAoKAAAAAAAAAAAAAAAA")
        }
    }
    func es10bAuthenticateServer(_ req: Es10bAuthenticateServerRequest) async throws -> Es10bAuthenticateServerResponse {
        try await demoSend("/api/esim/es10b/authenticate-server", body: req) { _ in
            Es10bAuthenticateServerResponse(authenticateServerResponse: "vzgwgYIwggF+oAMCAQICAQEwDQYJKoZIhvcNAQELBQAw")
        }
    }
    func es10bPrepareDownload(_ req: Es10bPrepareDownloadRequest) async throws -> Es10bPrepareDownloadResponse {
        try await demoSend("/api/esim/es10b/prepare-download", body: req) { _ in
            Es10bPrepareDownloadResponse(prepareDownloadResponse: "vyEwHwIBAYIgdGVzdC1wcmVwYXJlLWRvd25sb2FkLXJlc3A=")
        }
    }
    func es10bLoadBpp(_ boundProfilePackage: String) async throws -> Es10bLoadBppResponse {
        try await demoSend("/api/esim/es10b/load-bpp", body: ["bound_profile_package": boundProfilePackage]) { _ in
            Es10bLoadBppResponse(profileInstallationResult: "vycwJQIBAIAAgAhUZXN0SW5zdGFsbA==", iccidMasked: "8901...1234", refreshRequired: true)
        }
    }
    func es10bCancel(_ req: Es10bCancelRequest) async throws -> Es10bCancelResponse {
        try await demoSend("/api/esim/es10b/cancel", body: req) { _ in
            Es10bCancelResponse(cancelSessionResponse: "v0EwDgIBAYIKdGVzdC1jYW5jZWw=", channelClosed: true)
        }
    }

    // MARK: - Modem, RF Engine & SMS

    func fetchModemBands() async throws -> ModemBandsState { try await demoGet("/api/modem/bands") { await $0.modemBands } }
    func setModemBands(_ req: SetModemBandsRequest) async throws -> ModemBandsState { try await demoSend("/api/modem/bands", .put, body: req) { await $0.setModemBands(req) } }
    func resetModemBands() async throws -> ModemBandsState { try await demoSend("/api/modem/bands/reset") { await $0.resetModemBands() } }
    func resetModemDefaults() async throws -> ModemResetDefaultsResponse { try await demoSend("/api/modem/reset-defaults") { await $0.resetModemDefaults() } }
    func setNrMode(_ mode: NrMode) async throws -> NrModeResponse { try await demoSend("/api/modem/nr-mode", .put, body: ["nr_mode": mode.rawValue]) { await $0.setNrMode(mode) } }
    func setAirplaneMode(_ enabled: Bool) async throws -> AirplaneModeResponse { try await demoSend("/api/modem/airplane", .put, body: ["enabled": enabled]) { await $0.setAirplane(enabled) } }
    func setMobileData(_ req: MobileDataRequest) async throws -> MobileDataRequest { try await demoSend("/api/modem/data", .put, body: req) { await $0.setMobileData(req) } }
    func setCellLock(_ req: CellLockRequest) async throws -> CellLockState { try await demoSend("/api/modem/cell-lock", .put, body: req) { await $0.setCellLock(req) } }
    func clearCellLock() async throws -> CellLockState { try await demoSend("/api/modem/cell-lock", .delete) { await $0.clearCellLock() } }
    func plmnScan() async throws -> PlmnScanResponse { try await demoSend("/api/modem/plmn-scan") { await $0.plmnScan } }
    func selectPlmn(_ req: PlmnSelectRequest) async throws -> PlmnSelectResponse { try await demoSend("/api/modem/plmn-select", body: req) { await $0.selectPlmn(req) } }
    func sendUssd(_ code: String) async throws -> UssdResponse { try await demoSend("/api/modem/ussd", body: ["code": code]) { _ in UssdResponse(status: 0, response: "Simulated USSD reply for \(code): Balance 18.4 GB", dcs: 15) } }
    func fetchApns() async throws -> ApnListResponse { try await demoGet("/api/modem/apns") { await $0.apns } }
    func saveApn(_ req: UpdateApnRequest) async throws -> ApnListResponse { try await demoSend("/api/modem/apns", .put, body: req) { await $0.saveApn(req) } }
    func deleteApn(id: Int) async throws -> ApnListResponse { try await demoSend("/api/modem/apns/\(id)", .delete) { await $0.deleteApn(id: id) } }
    func sendAtCommand(_ command: String) async throws -> AtCommandResponse { try await demoSend("/api/modem/at", body: ["command": command]) { await $0.sendAt(command) } }
    func fetchRfDiagnostics(forceRefresh: Bool = false) async throws -> RfDiagnosticsResponse { try await demoGet("/api/modem/rf-diagnostics", forceRefresh: forceRefresh) { await $0.fetchRfDiagnostics() } }
    func fetchRfAuto(forceRefresh: Bool = false) async throws -> RfAutoResponse { try await demoGet("/api/modem/rf-auto", forceRefresh: forceRefresh) { await $0.rfAuto } }
    func updateRfAuto(_ req: RfAutoConfig) async throws -> RfAutoResponse { try await demoSend("/api/modem/rf-auto", .put, body: req) { await $0.updateRfAuto(req) } }
    func applyRfPreset(_ preset: RfPreset) async throws -> RfAutoResponse { try await demoSend("/api/modem/rf-auto/preset", .post, body: RfPresetRequest(preset: preset)) { await $0.applyRfPreset(preset) } }
    func triggerRfSweep() async throws -> RfSweepResponse { try await demoSend("/api/modem/rf-auto/sweep", .post) { await $0.triggerRfSweep() } }
    func clearRfMap() async throws -> RfAutoResponse { try await demoSend("/api/modem/rf-auto/map", .delete) { await $0.clearRfMap() } }
    func setSignalFinder(enabled: Bool, durationS: Int? = nil) async throws -> SignalFinderResponse {
        let body = SignalFinderRequest(enabled: enabled, durationS: durationS)
        return try await demoSend("/api/modem/signal-finder", .post, body: body) { await $0.setSignalFinder(body) }
    }

    func fetchSmsThreads(forceRefresh: Bool = false) async throws -> SmsThreadsResponse { try await demoGet("/api/sms", forceRefresh: forceRefresh) { await $0.smsThreads } }
    func sendSms(_ req: SendSmsRequest) async throws -> SmsMessage { try await demoSend("/api/sms", body: req) { await $0.sendSms(req) } }
    func markSmsRead(threadId: String? = nil, messageId: String? = nil) async throws -> SmsThreadsResponse {
        try await demoSend("/api/sms/read", .post, body: MarkSmsReadRequest(threadId: threadId, messageId: messageId)) { await $0.markSmsRead(threadId: threadId, messageId: messageId) }
    }
    func deleteSms(threadId: String? = nil, messageId: String? = nil) async throws -> DeleteSmsResponse {
        var query: [URLQueryItem] = []
        if let threadId { query.append(URLQueryItem(name: "thread_id", value: threadId)) }
        if let messageId { query.append(URLQueryItem(name: "message_id", value: messageId)) }
        return try await demoSend("/api/sms", .delete, query: query) { await $0.deleteSms(threadId: threadId, messageId: messageId) }
    }
    func fetchSmsForwarding() async throws -> SmsForwardingConfig { try await demoGet("/api/services/sms-forwarding") { await $0.smsForwarding } }
    func updateSmsForwarding(_ req: SmsForwardingUpdateRequest) async throws -> SmsForwardingConfig { try await demoSend("/api/services/sms-forwarding", .put, body: req) { await $0.updateSmsForwarding(req) } }
    func testSmsForwarding(sink: String?) async throws -> SmsForwardTestResponse {
        try await demoSend("/api/services/sms-forwarding/test", body: sink.map { ["sink": $0] } ?? [:]) { _ in
            SmsForwardTestResponse(ok: true, sink: sink ?? "bark", statusCode: 200, message: "Demo forwarding test delivered.")
        }
    }
    func fetchSmsForwardingQueue(forceRefresh: Bool = false) async throws -> SmsForwardQueueStatus { try await demoGet("/api/services/sms-forwarding/queue", forceRefresh: forceRefresh) { await $0.smsForwarding.retryQueue } }

    // MARK: - Clients, Wi-Fi SoftAP, ACS, Net, Firewall & Data-Plane

    func fetchClients() async throws -> ClientsResponse { try await demoGet("/api/clients") { await $0.clients } }
    func updateClient(id: String, request: UpdateClientRequest) async throws -> ConnectedClient { try await demoSend("/api/clients/\(id)", .patch, body: request) { await $0.updateClient(id: id, request: request) } }
    func setClientBlocked(id: String, blocked: Bool) async throws -> ConnectedClient { try await demoSend("/api/clients/\(id)/block", body: ["blocked": blocked]) { await $0.setClientBlocked(id: id, blocked: blocked) } }
    func fetchSoftAp() async throws -> SoftApConfig { try await demoGet("/api/wifi/softap") { await $0.softAp } }
    func updateSoftAp(_ req: SoftApUpdateRequest) async throws -> SoftApConfig { try await demoSend("/api/wifi/softap", .put, body: req) { await $0.updateSoftAp(req) } }
    func triggerWifiAcs(_ req: WifiAcsRequest = WifiAcsRequest()) async throws -> WifiAcsResponse { try await demoSend("/api/wifi/acs", .post, body: req) { await $0.triggerWifiAcs(req) } }
    func fetchDataplane(forceRefresh: Bool = false) async throws -> DataplaneStatus { try await demoGet("/api/net/dataplane", forceRefresh: forceRefresh) { await $0.dataplane } }
    func updateDataplane(_ req: DataplaneUpdateRequest) async throws -> DataplaneStatus { try await demoSend("/api/net/dataplane", .put, body: req) { try await $0.updateDataplane(req) } }
    func fetchNetConfig(forceRefresh: Bool = false) async throws -> NetConfig { try await demoGet("/api/net/config", forceRefresh: forceRefresh) { await $0.netConfig } }
    func updateNetConfig(_ req: NetConfig) async throws -> NetConfig { try await demoSend("/api/net/config", .put, body: req) { try await $0.updateNetConfig(req) } }
    func fetchFirewallConfig(forceRefresh: Bool = false) async throws -> UserFirewallConfig { try await demoGet("/api/net/firewall", forceRefresh: forceRefresh) { await $0.firewallConfig } }
    func updateFirewallConfig(_ req: UserFirewallConfig) async throws -> UserFirewallConfig { try await demoSend("/api/net/firewall", .put, body: req) { try await $0.updateFirewallConfig(req) } }

    // MARK: - VPN, Tailscale, WireGuard, DoH, Adblock & Traffic

    func fetchTailscale() async throws -> TailscaleStatus { try await demoGet("/api/services/tailscale") { await $0.tailscale } }
    func updateTailscale(_ req: TailscaleUpdateRequest) async throws -> TailscaleStatus { try await demoSend("/api/services/tailscale", .put, body: req) { await $0.updateTailscale(req) } }
    func tailscaleUp() async throws -> TailscaleStatus { try await demoSend("/api/services/tailscale/up") { await $0.setTailscaleRunning(true) } }
    func tailscaleDown() async throws -> TailscaleStatus { try await demoSend("/api/services/tailscale/down") { await $0.setTailscaleRunning(false) } }
    func tailscaleLogin(loginServer: String? = nil) async throws -> TailscaleLoginResponse {
        if let loginServer {
            return try await demoSend("/api/services/tailscale/login", body: ["login_server": loginServer]) { await $0.tailscaleLogin(loginServer: loginServer) }
        }
        return try await demoSend("/api/services/tailscale/login") { await $0.tailscaleLogin(loginServer: nil) }
    }
    func fetchVpn(forceRefresh: Bool = false) async throws -> VpnListResponse { try await demoGet("/api/vpn", forceRefresh: forceRefresh) { await $0.vpn } }
    func fetchWireGuard(forceRefresh: Bool = false) async throws -> WireGuardConfigStatus { try await demoGet("/api/vpn/wireguard", forceRefresh: forceRefresh) { await $0.wireGuard } }
    func updateWireGuard(_ req: WireGuardUpdateRequest) async throws -> WireGuardConfigStatus { try await demoSend("/api/vpn/wireguard", .put, body: req) { try await $0.updateWireGuard(req) } }
    func wireGuardUp() async throws -> WireGuardConfigStatus { try await demoSend("/api/vpn/wireguard/up", .post) { try await $0.wireGuardUp() } }
    func wireGuardDown() async throws -> WireGuardConfigStatus { try await demoSend("/api/vpn/wireguard/down", .post) { try await $0.wireGuardDown() } }
    func fetchWireGuardProfiles(forceRefresh: Bool = false) async throws -> WireGuardProfilesResponse { try await demoGet("/api/vpn/wireguard/profiles", forceRefresh: forceRefresh) { await $0.wireGuardProfiles } }
    func upsertWireGuardProfile(_ req: WireGuardProfileUpsertRequest) async throws -> WireGuardProfilesResponse { try await demoSend("/api/vpn/wireguard/profiles", .post, body: req) { try await $0.upsertWireGuardProfile(req) } }
    func deleteWireGuardProfile(id: String) async throws -> WireGuardProfilesResponse { try await demoSend("/api/vpn/wireguard/profiles/\(id.urlPathSegment)", .delete) { try await $0.deleteWireGuardProfile(id: id) } }
    func importWireGuardConf(_ req: WireGuardImportConfRequest) async throws -> WireGuardProfilesResponse { try await demoSend("/api/vpn/wireguard/import-conf", .post, body: req) { try await $0.importWireGuardConf(req) } }
    func setVpnKillSwitch(enabled: Bool) async throws -> VpnListResponse { try await demoSend("/api/vpn/kill-switch", .put, body: VpnKillSwitchRequest(enabled: enabled)) { await $0.setVpnKillSwitch(enabled: enabled) } }
    func setClientVpnPolicy(_ req: ClientVpnPolicyRequest) async throws -> ClientVpnPolicyEntry { try await demoSend("/api/vpn/client-policy", .put, body: req) { try await $0.setClientVpnPolicy(req) } }
    func setClientVpnRoute(_ req: ClientRouteRequest) async throws -> ClientRouteEntry { try await demoSend("/api/vpn/client-routes", .put, body: req) { try await $0.setClientVpnRoute(req) } }
    func deleteClientVpnRoute(ip: String) async throws {
        try await demoSendNoContent("/api/vpn/client-routes", .delete, query: [URLQueryItem(name: "ip", value: ip)]) { try await $0.deleteClientVpnRoute(ip: ip) }
    }
    func fetchDoh() async throws -> DohStatus { try await demoGet("/api/services/doh") { await $0.doh } }
    func updateDoh(_ req: DohUpdateRequest) async throws -> DohStatus { try await demoSend("/api/services/doh", .put, body: req) { await $0.updateDoh(req) } }
    func fetchAdblock(forceRefresh: Bool = false) async throws -> AdblockStatus { try await demoGet("/api/services/adblock", forceRefresh: forceRefresh) { await $0.adblock } }
    func updateAdblock(_ req: AdblockUpdateRequest) async throws -> AdblockStatus { try await demoSend("/api/services/adblock", .put, body: req) { try await $0.updateAdblock(req) } }
    func fetchTraffic() async throws -> TrafficSummary { try await demoGet("/api/traffic") { await $0.traffic } }
    func updateTrafficQuota(_ req: TrafficQuotaUpdateRequest) async throws -> TrafficSummary { try await demoSend("/api/traffic/quota", .put, body: req) { try await $0.updateTrafficQuota(req) } }
    func resetTraffic(scope: TrafficResetScope) async throws -> TrafficSummary { try await demoSend("/api/traffic/reset", .post, body: TrafficResetRequest(scope: scope)) { await $0.resetTraffic(scope: scope) } }

    // MARK: - Plugins, Alerts, Config Profiles & Active Diagnostics

    func fetchPlugins(forceRefresh: Bool = false) async throws -> PluginsListResponse { try await demoGet("/api/plugins", forceRefresh: forceRefresh) { await $0.plugins } }
    func installPlugin(_ req: PluginInstallRequest) async throws -> PluginDetail { try await demoSend("/api/plugins", .post, body: req) { try await $0.installPlugin(req) } }
    func getPlugin(id: String) async throws -> PluginDetail { try await demoGet("/api/plugins/\(id.urlPathSegment)") { try await $0.getPlugin(id: id) } }
    func uninstallPlugin(id: String) async throws { try await demoSendNoContent("/api/plugins/\(id.urlPathSegment)", .delete) { try await $0.uninstallPlugin(id: id) } }
    func startPlugin(id: String) async throws -> PluginDetail { try await demoSend("/api/plugins/\(id.urlPathSegment)/start", .post) { try await $0.startPlugin(id: id) } }
    func stopPlugin(id: String) async throws -> PluginDetail { try await demoSend("/api/plugins/\(id.urlPathSegment)/stop", .post) { try await $0.stopPlugin(id: id) } }
    func restartPlugin(id: String) async throws -> PluginDetail { try await demoSend("/api/plugins/\(id.urlPathSegment)/restart", .post) { try await $0.restartPlugin(id: id) } }
    func fetchPluginLogs(id: String) async throws -> PluginLogsResponse { try await demoGet("/api/plugins/\(id.urlPathSegment)/logs") { try await $0.fetchPluginLogs(id: id) } }
    func fetchPluginConfig(id: String) async throws -> PluginConfigView { try await demoGet("/api/plugins/\(id.urlPathSegment)/config") { try await $0.fetchPluginConfig(id: id) } }
    func updatePluginConfig(id: String, values: [String: JsonValue]) async throws -> PluginConfigView {
        try await demoSend("/api/plugins/\(id.urlPathSegment)/config", .put, body: PluginConfigUpdateRequest(values: values)) { try await $0.updatePluginConfig(id: id, values: values) }
    }
    func fetchConfigProfiles(forceRefresh: Bool = false) async throws -> ConfigProfilesResponse {
        try await demoGet("/api/config/profiles", forceRefresh: forceRefresh) { await $0.configProfiles }
    }
    func createConfigProfile(_ req: CreateConfigProfileRequest) async throws -> ConfigProfile {
        try await demoSend("/api/config/profiles", .post, body: req) { try await $0.createConfigProfile(req) }
    }
    func restoreConfigProfile(id: String) async throws -> RestoreConfigProfileResponse {
        try await demoSend("/api/config/profiles/\(id.urlPathSegment)/restore", .post) { try await $0.restoreConfigProfile(id: id) }
    }
    func deleteConfigProfile(id: String) async throws -> ConfigProfilesResponse {
        try await demoSend("/api/config/profiles/\(id.urlPathSegment)", .delete) { try await $0.deleteConfigProfile(id: id) }
    }
    func exportConfigBackup() async throws -> ConfigBackupDocument {
        try await demoGet("/api/config/backup", forceRefresh: true) { await $0.exportConfigBackup() }
    }
    func restoreConfigBackup(_ req: RestoreConfigBackupRequest) async throws -> RestoreConfigProfileResponse {
        try await demoSend("/api/config/restore", .post, body: req) { try await $0.restoreConfigBackup(req) }
    }
    func fetchRouterAlerts(forceRefresh: Bool = false) async throws -> RouterAlertsResponse { try await demoGet("/api/services/alerts", forceRefresh: forceRefresh) { await $0.routerAlerts } }
    func updateRouterAlerts(_ config: RouterAlertConfig) async throws -> RouterAlertsResponse { try await demoSend("/api/services/alerts", .put, body: config) { await $0.updateRouterAlerts(config) } }
    func testRouterAlerts(_ req: RouterAlertTestRequest = RouterAlertTestRequest()) async throws -> RouterAlertTestResponse { try await demoSend("/api/services/alerts/test", .post, body: req) { await $0.testRouterAlerts(req) } }
    func fetchPushSubscriptions(forceRefresh: Bool = false) async throws -> WebPushSubscriptionsResponse { try await demoGet("/api/services/push/subscriptions", forceRefresh: forceRefresh) { await $0.webPushSubscriptions } }
    func runPing(_ req: PingRequest) async throws -> PingResponse { try await demoSend("/api/diagnostics/ping", .post, body: req) { try await $0.runPing(req) } }
    func runTraceroute(_ req: TracerouteRequest) async throws -> TracerouteResponse { try await demoSend("/api/diagnostics/traceroute", .post, body: req) { try await $0.runTraceroute(req) } }
    func runDnsLookup(_ req: DnsLookupRequest) async throws -> DnsLookupResponse { try await demoSend("/api/diagnostics/dns", .post, body: req) { try await $0.runDnsLookup(req) } }
    func runSpeedtest(_ req: SpeedtestRequest = SpeedtestRequest()) async throws -> SpeedtestResponse { try await demoSend("/api/diagnostics/speedtest", .post, body: req) { try await $0.runSpeedtest(req) } }

    // MARK: - Auth, Multi-WAN, Power, Hardware, OTA & Observability

    func listAuthTokens(forceRefresh: Bool = false) async throws -> AuthTokenListResponse { try await demoGet("/api/auth/tokens", forceRefresh: forceRefresh) { await $0.listAuthTokens() } }
    func deleteAuthToken(id: String) async throws -> AuthTokenRevokedResponse { try await demoSend("/api/auth/tokens/\(id.urlPathSegment)", .delete) { try await $0.deleteAuthToken(id: id) } }
    func changePassword(currentPassword: String, newPassword: String) async throws -> ChangePasswordResponse {
        try await demoSend("/api/auth/password", .put, body: ChangePasswordRequest(currentPassword: currentPassword, newPassword: newPassword)) {
            try await $0.changePassword(currentPassword: currentPassword, newPassword: newPassword)
        }
    }
    func updateDeviceName(_ deviceName: String) async throws -> UpdateDeviceResponse { try await demoSend("/api/system/device", .put, body: UpdateDeviceRequest(deviceName: deviceName)) { try await $0.updateDeviceName(deviceName) } }

    func fetchWanStatus(forceRefresh: Bool = false) async throws -> WanStatus { try await demoGet("/api/wan", forceRefresh: forceRefresh) { await $0.wanStatus } }
    func updateWanPolicy(_ req: WanPolicyUpdateRequest) async throws -> WanStatus { try await demoSend("/api/wan/policy", .put, body: req) { try await $0.updateWanPolicy(req) } }
    func fetchWanWifiScan(forceRefresh: Bool = false) async throws -> WifiWanScanResponse { try await demoGet("/api/wan/wifi/scan", forceRefresh: forceRefresh) { await $0.wanWifiScan } }
    func scanWanWifi() async throws -> WifiWanScanResponse { try await demoSend("/api/wan/wifi/scan") { await $0.scanWanWifi() } }
    func fetchWanWifiProfiles(forceRefresh: Bool = false) async throws -> WifiWanProfilesResponse { try await demoGet("/api/wan/wifi/profiles", forceRefresh: forceRefresh) { await $0.wanWifiProfiles } }
    func connectWanWifi(_ req: WifiWanConnectRequest) async throws -> WanStatus { try await demoSend("/api/wan/wifi/connect", body: req) { try await $0.connectWanWifi(req) } }
    func disconnectWanWifi() async throws -> WanStatus { try await demoSend("/api/wan/wifi/disconnect") { await $0.disconnectWanWifi() } }
    func deleteWanWifiProfile(id: String) async throws -> WifiWanProfilesResponse { try await demoSend("/api/wan/wifi/profiles/\(id.urlPathSegment)", .delete) { await $0.deleteWanWifiProfile(id: id) } }
    func cloneWifiClientMac(clientId: String) async throws -> WanStatus { try await demoSend("/api/wan/wifi/clone-client-mac", .post, body: WifiCloneClientMacRequest(clientId: clientId)) { try await $0.cloneWifiClientMac(clientId: clientId) } }
    func updateEthernetRole(_ req: EthernetRoleUpdateRequest) async throws -> WanStatus { try await demoSend("/api/wan/ethernet/role", .put, body: req) { try await $0.updateEthernetRole(req) } }
    func updateEthernetIp(_ req: EthernetIpConfig) async throws -> WanStatus { try await demoSend("/api/wan/ethernet/ip", .put, body: req) { try await $0.updateEthernetIp(req) } }
    func updateWanMac(_ req: WanMacUpdateRequest) async throws -> WanStatus { try await demoSend("/api/wan/mac", .put, body: req) { try await $0.updateWanMac(req) } }
    func setCaptivePortalAssist(_ req: CaptivePortalAssistRequest) async throws -> WanStatus { try await demoSend("/api/wan/captive-portal/assist", body: req) { await $0.setCaptivePortalAssist(req) } }

    func fetchPowerCharging() async throws -> PowerChargingStatus { try await demoGet("/api/power/charging") { await $0.charging } }
    func updatePowerCharging(_ req: PowerChargingUpdateRequest) async throws -> PowerChargingStatus { try await demoSend("/api/power/charging", .put, body: req) { await $0.updateCharging(req) } }
    func setPowerTopUp(_ req: PowerTopUpRequest) async throws -> PowerChargingStatus { try await demoSend("/api/power/top-up", .post, body: req) { try await $0.setPowerTopUp(req) } }
    func fetchPowerHardware(forceRefresh: Bool = false) async throws -> PowerHardwareResponse { try await demoGet("/api/power/hardware", forceRefresh: forceRefresh) { await $0.powerHardware } }
    func fetchPowerThermals() async throws -> PowerThermalsStatus { try await demoGet("/api/power/thermals") { await $0.thermals } }
    func fetchThermalGovernor(forceRefresh: Bool = false) async throws -> ThermalGovernorResponse { try await demoGet("/api/power/thermal-governor", forceRefresh: forceRefresh) { await $0.thermalGovernor } }
    func updateThermalGovernor(_ req: ThermalGovernorUpdateRequest) async throws -> ThermalGovernorResponse { try await demoSend("/api/power/thermal-governor", .put, body: req) { await $0.updateThermalGovernor(req) } }
    func fetchLcdSettings(forceRefresh: Bool = false) async throws -> LcdSettings { try await demoGet("/api/lcd/settings", forceRefresh: forceRefresh) { await $0.lcd } }
    func updateLcdSettings(_ req: LcdSettingsUpdateRequest) async throws -> LcdSettings { try await demoSend("/api/lcd/settings", .put, body: req) { await $0.updateLcd(req) } }
    func fetchControls(forceRefresh: Bool = false) async throws -> ControlsState { try await demoGet("/api/controls", forceRefresh: forceRefresh) { await $0.controls } }
    func updateControls(_ req: ControlsUpdateRequest) async throws -> ControlsState { try await demoSend("/api/controls", .put, body: req) { try await $0.updateControls(req) } }
    func simulateControl(_ req: ControlSimulateRequest) async throws -> ControlSimulateResponse { try await demoSend("/api/controls/simulate", .post, body: req) { await $0.simulateControl(req) } }
    func fetchDebloat() async throws -> DebloatStatus { try await demoGet("/api/system/debloat") { await $0.debloat } }
    func updateDebloat(_ req: DebloatUpdateRequest) async throws -> DebloatStatus { try await demoSend("/api/system/debloat", .put, body: req) { await $0.updateDebloat(req) } }
    func fetchOtaStatus(forceRefresh: Bool = false) async throws -> OtaStatus { try await demoGet("/api/ota/status", forceRefresh: forceRefresh) { await $0.otaStatus } }
    func checkOta(channel: OtaChannel? = nil) async throws -> OtaCheckResponse { try await demoSend("/api/ota/check", body: channel.map { ["channel": $0.rawValue] } ?? [:]) { await $0.checkOta(channel) } }
    func applyOta(_ req: OtaApplyRequest) async throws -> OtaStatus { try await demoSend("/api/ota/apply", body: req) { await $0.applyOta(req) } }
    func rollbackOta() async throws -> OtaStatus { try await demoSend("/api/ota/rollback", .post) { await $0.rollbackOta() } }
    func fetchScheduler() async throws -> SchedulerConfig { try await demoGet("/api/services/scheduler") { await $0.scheduler } }
    func updateScheduler(_ req: SchedulerUpdateRequest) async throws -> SchedulerConfig { try await demoSend("/api/services/scheduler", .put, body: req) { await $0.updateScheduler(req) } }
    func fetchObservabilitySettings() async throws -> ObservabilityStatus { try await demoGet("/api/settings/observability") { await $0.observability } }
    func updateObservabilitySettings(_ req: ObservabilityUpdateRequest) async throws -> ObservabilityStatus { try await demoSend("/api/settings/observability", .put, body: req) { await $0.updateObservability(req) } }
    func testObservability() async throws -> ObservabilityTestResponse { try await demoSend("/api/settings/observability/test", .post) { await $0.testObservability() } }
    func ingestClientTelemetry(_ batch: ClientTelemetryBatch) async throws -> ClientTelemetryIngestResponse {
        if demoMode { return await demoStore.ingestTelemetry(batch) }
        return try await send(path: "/api/telemetry/ingest", method: .post, body: batch, idempotent: true)
    }
}

private extension String {
    var urlPathSegment: String { AgentClient.encodePathSegment(self) }
}
