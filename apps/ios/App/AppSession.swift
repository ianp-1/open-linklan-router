import Foundation
import Observation
import SwiftUI

enum SessionConnectionPhase: Equatable, Sendable {
    case connecting
    case connected
    case needsAuth
    case unreachable(String)
}

@MainActor
@Observable
final class AppSession {
    let navigation = RouterNavigationStore()
    let telemetryStore: TelemetryStore
    let cellularStore: CellularStore
    let servicesStore: ServicesStore
    let featureCache: FeatureCacheStore

    var endpoint: ResolvedEndpoint
    var connectionPhase: SessionConnectionPhase
    private(set) var reloadGeneration = 0

    var showsMainShell: Bool { isDemoMode || connectionPhase == .connected }

    let isDemoMode: Bool
    let simOverrideURL: URL?
    let discovery: EndpointDiscovery
    let tokenStore: any TokenStoring
    let client: AgentClient
    let telemetry: TelemetryClient
    let diagnostics: DiagnosticsCollector
    let liveActivity = LiveActivityCoordinator()
    let localNotifications: LocalNotificationManager
    private var pendingBootstrapDecodeError: String?
    private var hasBootstrapped = false
    private var lastRecoveryProbeAt: Date = .distantPast
    private(set) var sseClient: SseStreamClient?

    // Navigation forwarding properties for views and tests.
    var selectedTab: PrimaryTab { get { navigation.selectedTab } set { navigation.selectedTab = newValue } }
    var internetSubTab: InternetSubTab { get { navigation.internetSubTab } set { navigation.internetSubTab = newValue } }
    var networkSubTab: NetworkSubTab { get { navigation.networkSubTab } set { navigation.networkSubTab = newValue } }
    var servicesSubTab: ServicesSubTab { get { navigation.servicesSubTab } set { navigation.servicesSubTab = newValue } }
    var settingsPath: [SettingsDestination] { get { navigation.settingsPath } set { navigation.settingsPath = newValue } }
    var pendingSmsThreadId: String? { get { navigation.pendingSmsThreadId } set { navigation.pendingSmsThreadId = newValue } }
    var isAuthSheetPresented: Bool { get { navigation.isAuthSheetPresented } set { navigation.isAuthSheetPresented = newValue } }
    var isNotificationsSheetPresented: Bool { get { navigation.isNotificationsSheetPresented } set { navigation.isNotificationsSheetPresented = newValue } }
    var unreadNotificationCount: Int { telemetryStore.unreadNotificationCount }
    var recentRouterAlerts: [RouterAlertEvent] { telemetryStore.recentRouterAlerts }
    var recentSmsNotifications: [SseSmsReceivedData] { telemetryStore.recentSmsNotifications }

    var status: RouterStatus { get { telemetryStore.status } set { telemetryStore.status = newValue } }
    var health: HealthStatus { get { telemetryStore.health } set { telemetryStore.health = newValue } }
    var telemetryHistory: TelemetryHistory { get { telemetryStore.telemetryHistory } set { telemetryStore.telemetryHistory = newValue } }
    var clientsResponse: ClientsResponse { get { telemetryStore.clientsResponse } set { telemetryStore.clientsResponse = newValue } }
    var charging: PowerChargingStatus { get { telemetryStore.charging } set { telemetryStore.charging = newValue } }
    var thermals: PowerThermalsStatus { get { telemetryStore.thermals } set { telemetryStore.thermals = newValue } }
    var otaStatus: OtaStatus { get { telemetryStore.otaStatus } set { telemetryStore.otaStatus = newValue } }
    var lcdSettings: LcdSettings { get { telemetryStore.lcdSettings } set { telemetryStore.lcdSettings = newValue } }
    var lastPowerEvent: SsePowerData? { get { telemetryStore.lastPowerEvent } set { telemetryStore.lastPowerEvent = newValue } }
    var lastClientsEvent: SseClientsData? { get { telemetryStore.lastClientsEvent } set { telemetryStore.lastClientsEvent = newValue } }
    var lastSmsEvent: SseSmsReceivedData? { get { telemetryStore.lastSmsEvent } set { telemetryStore.lastSmsEvent = newValue } }
    var lastOtaState: SseOtaStateData? { get { telemetryStore.lastOtaState } set { telemetryStore.lastOtaState = newValue } }
    var lastControlsEvent: SseControlsEventData? { get { telemetryStore.lastControlsEvent } set { telemetryStore.lastControlsEvent = newValue } }
    var recentTelemetrySamples: [TelemetrySample] { get { telemetryStore.recentTelemetrySamples } set { telemetryStore.recentTelemetrySamples = newValue } }

    var simSlot: SimSlotStatus? { get { cellularStore.simSlot } set { cellularStore.simSlot = newValue } }
    var euicc: EuiccInfo? { get { cellularStore.euicc } set { cellularStore.euicc = newValue } }
    var esimNotifications: [EsimNotification]? { get { cellularStore.esimNotifications } set { cellularStore.esimNotifications = newValue } }

    var wanStatus: WanStatus? { get { servicesStore.wanStatus } set { servicesStore.wanStatus = newValue } }
    var lastWanState: SseWanStateData? { get { servicesStore.lastWanState } set { servicesStore.lastWanState = newValue } }

    init(
        demoMode: Bool = DemoMode.isEnabled,
        simOverrideURL: URL? = EndpointPolicy.simOverrideURL(),
        tokenStore: (any TokenStoring)? = nil,
        prober: (any EndpointProbing)? = nil,
        interfaceProvider: any LocalInterfaceProviding = SystemLocalInterfaceProvider(),
        protocolClasses: [AnyClass]? = nil
    ) {
        let resolvedSimURL: URL? = {
            #if DEBUG
            return simOverrideURL.flatMap { (try? EndpointPolicy.validate(url: $0)) != nil ? $0 : nil }
            #else
            return nil
            #endif
        }()
        let resolvedDemoMode = CommandLine.arguments.contains("-demo") ? demoMode : (demoMode && resolvedSimURL == nil)
        self.isDemoMode = resolvedDemoMode
        self.simOverrideURL = resolvedSimURL
        let loaded: (snapshot: BootstrapSnapshot?, decodeError: String?) = (!resolvedDemoMode && resolvedSimURL == nil)
            ? TelemetryStore.loadPersistedBootstrap() : (nil, nil)
        self.pendingBootstrapDecodeError = loaded.decodeError
        self.telemetryStore = TelemetryStore(hydrated: loaded.snapshot, isDemoMode: resolvedDemoMode)
        self.cellularStore = CellularStore(isDemoMode: resolvedDemoMode)
        self.servicesStore = ServicesStore(isDemoMode: resolvedDemoMode, hydrated: loaded.snapshot)
        self.featureCache = FeatureCacheStore(isDemoMode: resolvedDemoMode)
        self.connectionPhase = resolvedDemoMode ? .connected : (loaded.snapshot != nil ? .connected : .connecting)
        self.localNotifications = LocalNotificationManager(isDemoMode: resolvedDemoMode)
        let telemetryClient = TelemetryClient(
            protocolClasses: protocolClasses,
            allowDefaultDirectFallback: !resolvedDemoMode && resolvedSimURL == nil,
            demoMode: resolvedDemoMode
        )
        self.telemetry = telemetryClient
        self.diagnostics = DiagnosticsCollector(telemetry: telemetryClient, defaultsSuiteName: nil, demoMode: resolvedDemoMode)
        self.discovery = EndpointDiscovery(
            prober: prober ?? HttpHealthProber(),
            simOverrideURL: resolvedSimURL,
            interfaceProvider: interfaceProvider,
            telemetry: telemetryClient
        )
        let resolvedStore: any TokenStoring = tokenStore ?? (resolvedDemoMode ? InMemoryTokenStore() : KeychainTokenStore())
        self.tokenStore = resolvedStore
        let initialEndpoint: ResolvedEndpoint = resolvedDemoMode
            ? ResolvedEndpoint(url: EndpointPolicy.wifiURL, transport: .demo)
            : self.discovery.activeEndpoint
        self.endpoint = initialEndpoint
        self.client = AgentClient(baseURL: initialEndpoint.url, tokenStore: resolvedStore, protocolClasses: protocolClasses, demoMode: resolvedDemoMode, telemetry: telemetryClient)
        self.sseClient = SseStreamClient(
            tokenStore: resolvedStore,
            protocolClasses: protocolClasses,
            telemetry: telemetryClient,
            onEvent: { [weak self] event in
                await MainActor.run {
                    guard let self else { return }
                    self.telemetryStore.apply(
                        event: event,
                        servicesStore: self.servicesStore,
                        liveActivity: self.liveActivity,
                        localNotifications: self.isDemoMode ? nil : self.localNotifications
                    )
                }
            },
            onForegroundRefresh: { [weak self] in await self?.refreshStatus() },
            onConnectionLost: { [weak self] in await self?.triggerRecoveryDiscoveryIfNeeded() }
        )
        self.localNotifications.onDeepLink = { [weak self] url in
            self?.handleDeepLink(url)
        }
        self.localNotifications.configureIfNeeded()
        BackgroundRefreshManager.shared.register { [weak self] in self }
    }

    func handleDeepLink(_ url: URL) {
        guard let result = navigation.handleDeepLink(url, defaultEndpoint: endpoint.url), !isDemoMode else { return }
        Task { await telemetry.recordLog(severity: .info, body: "Deep link \(result.route)", attributes: ["deeplink.host": result.host]) }
    }

    func openWanServices() { navigation.openWanServices() }
    func openAlerts() { navigation.openAlerts() }
    func markAllNotificationsRead() { telemetryStore.markAllNotificationsRead() }
    func openSettings(_ destination: SettingsDestination) { navigation.openSettings(destination) }
    func bumpCellularStateVersion() { cellularStore.bumpCellularStateVersion() }
    func prefetchCellular() { cellularStore.prefetchCellular(using: client) }
    func syncStatus(from wan: WanStatus) { servicesStore.syncStatus(from: wan, into: telemetryStore) }

    func applyWanState(_ wan: SseWanStateData) {
        servicesStore.applyWanState(wan, into: telemetryStore)
        liveActivity.publishSnapshot(status: status, latestOtpCode: lastSmsEvent?.otpCode, latestSmsThreadId: lastSmsEvent?.message.threadId)
    }

    func handleScenePhase(_ phase: ScenePhase) {
        guard !isDemoMode else { return }
        sseClient?.handleScenePhase(phase)
        let severity: ObservabilityLogLevel = phase == .active ? .info : .debug
        let label = switch phase {
        case .active: "active"
        case .inactive: "inactive"
        case .background: "background"
        @unknown default: "unknown"
        }
        Task {
            await telemetry.recordLog(severity: severity, body: "Scene phase \(label)", attributes: ["scene.phase": label])
            await diagnostics.handleScenePhase(phase)
            if phase == .active {
                await telemetry.startPeriodicFlush()
            } else if phase == .background {
                await telemetry.stopPeriodicFlush()
                await telemetry.flushBeforeBackground(using: client)
            }
        }
        if phase == .active {
            handlePendingControlAction()
            Task { await localNotifications.refreshAuthorizationStatus() }
        } else if phase == .background {
            BackgroundRefreshManager.shared.scheduleNextRefresh()
        }
        if phase == .active && hasBootstrapped && simOverrideURL == nil {
            Task { _ = await self.discovery.refreshSelection(forceReprobe: true) }
        }
    }

    func handlePendingControlAction() {
        guard let action = RouterControlActionStore.consume() else { return }
        switch action {
        case .openSignalFinder:
            navigation.internetSubTab = .bandsRf
            navigation.selectedTab = .internet
        case .runSpeedtest:
            navigation.openSettings(.networkTools)
        }
    }

    func bootstrap() async {
        if isDemoMode {
            let demoWan = await client.demoStore.wanStatus
            let demoPlugins = await client.demoStore.pluginSummaries()
            let demoTunnels = await client.demoStore.vpn.backends
            telemetryStore.status = DemoFixtures.status
            telemetryStore.health = DemoFixtures.health
            servicesStore.wanStatus = demoWan
            servicesStore.capabilities = DemoFixtures.bootstrapCapabilities
            servicesStore.pluginsSummary = demoPlugins
            servicesStore.tunnels = demoTunnels
            syncStatus(from: demoWan)
            liveActivity.publishSnapshot(
                status: status,
                latestOtpCode: DemoFixtures.smsThreads.threads.first?.latestOtpCode,
                latestSmsThreadId: DemoFixtures.smsThreads.threads.first?.threadId
            )
            return
        }
        await telemetry.attachClient(client)
        await telemetry.startPeriodicFlush()
        if let decodeError = pendingBootstrapDecodeError {
            pendingBootstrapDecodeError = nil
            await telemetry.recordLog(severity: .warn, body: "Persisted bootstrap decode failed: \(decodeError)", attributes: ["cache.key": TelemetryStore.bootstrapCacheKey])
        }
        await diagnostics.start()
        await telemetry.recordLog(severity: .info, body: "App bootstrap complete", attributes: ["sim_override": String(simOverrideURL != nil)])
        #if DEBUG
        if let simOverrideURL {
            await applyResolvedEndpoint(ResolvedEndpoint(url: simOverrideURL, transport: EndpointPolicy.transportKind(for: simOverrideURL, isSimOverride: true)), startSseNow: true)
            return
        }
        #endif
        if let saved = try? await tokenStore.loadEndpoint(),
           (try? EndpointPolicy.validate(url: saved)) != nil {
            if EndpointPolicy.isTailscaleEndpoint(saved) {
                discovery.tailscaleEndpoint = saved
            } else if EndpointPolicy.isRouterLocalHost(saved.host) {
                discovery.directEndpoint = saved
            }
        }
        discovery.onEndpointChanged = { [weak self] resolved in await self?.applyResolvedEndpoint(resolved) }
        discovery.startMonitoring()
        await applyResolvedEndpoint(await discovery.refreshSelection(), startSseNow: true)
        hasBootstrapped = true
    }

    func applyManualEndpoint(_ url: URL) async throws {
        try EndpointPolicy.validate(url: url)
        try await tokenStore.saveEndpoint(url)
        if EndpointPolicy.isTailscaleEndpoint(url) {
            discovery.tailscaleEndpoint = url
        } else if EndpointPolicy.isRouterLocalHost(url.host) {
            discovery.directEndpoint = url
        }
        let resolved = ResolvedEndpoint(url: url, transport: EndpointPolicy.transportKind(for: url))
        discovery.setActiveEndpoint(resolved)
        await telemetry.recordLog(severity: .info, body: "Manual endpoint applied (\(resolved.transport.rawValue))", attributes: ["transport": resolved.transport.rawValue])
        await applyResolvedEndpoint(resolved)
        sseClient?.resumeAfterReauth()
    }

    func prepareEndpointForSignIn(_ url: URL) async throws {
        try EndpointPolicy.validate(url: url)
        try await tokenStore.saveEndpoint(url)
        if EndpointPolicy.isTailscaleEndpoint(url) {
            discovery.tailscaleEndpoint = url
        } else if EndpointPolicy.isRouterLocalHost(url.host) {
            discovery.directEndpoint = url
        }
        let resolved = ResolvedEndpoint(url: url, transport: EndpointPolicy.transportKind(for: url))
        let urlChanged = endpoint.url != url
        discovery.setActiveEndpoint(resolved)
        endpoint = resolved
        if urlChanged {
            featureCache.clear()
        }
        try? await client.updateBaseURL(url)
        sseClient?.updateBaseURL(url)
    }

    func signOut() async {
        _ = try? await client.logout()
        try? await client.clearLocalAuth()
        clearAllCaches()
        await telemetry.setServerEndpoint(nil)
        connectionPhase = .needsAuth
        isAuthSheetPresented = false
        await telemetry.recordLog(severity: .info, body: "Signed out and cleared local auth", attributes: ["transport": endpoint.transport.rawValue])
    }

    private func clearAllCaches() {
        TelemetryStore.clearPersistedBootstrap()
        telemetryStore.resetToEmpty()
        cellularStore.clearCellularCache()
        servicesStore.clearPlatformCache()
        featureCache.clear()
    }

    func rediscoverAndRefresh() async {
        if isDemoMode || simOverrideURL != nil {
            await refreshStatus(forceRefresh: true)
            return
        }
        let previous = endpoint
        let resolved = await discovery.refreshSelection(forceReprobe: true)
        if resolved == previous {
            sseClient?.resumeAfterReauth(baseURL: resolved.url)
            await refreshStatus(forceRefresh: true)
        }
    }

    private func triggerRecoveryDiscoveryIfNeeded() async {
        guard !isDemoMode, simOverrideURL == nil, hasBootstrapped else { return }
        let now = Date()
        guard now.timeIntervalSince(lastRecoveryProbeAt) >= 5.0 else { return }
        lastRecoveryProbeAt = now
        _ = await discovery.refreshSelection(forceReprobe: true)
    }

    func completeReauth() async {
        await telemetry.recordLog(severity: .info, body: "Reauthentication completed", attributes: ["transport": endpoint.transport.rawValue])
        sseClient?.resumeAfterReauth(baseURL: endpoint.url)
        await refreshStatus()
        reloadGeneration += 1
    }

    private func applyResolvedEndpoint(_ resolved: ResolvedEndpoint, startSseNow: Bool = false) async {
        let previousTransport = endpoint.transport
        let urlChanged = endpoint.url != resolved.url
        endpoint = resolved
        if urlChanged && !isDemoMode && simOverrideURL == nil { TelemetryStore.clearPersistedBootstrap() }
        if urlChanged {
            cellularStore.clearCellularCache()
            servicesStore.clearPlatformCache()
            featureCache.clear()
            await telemetry.setServerEndpoint(nil)
        }
        if previousTransport != resolved.transport {
            await telemetry.recordLog(
                severity: .info,
                body: "Endpoint switched \(previousTransport.rawValue) -> \(resolved.transport.rawValue)",
                attributes: ["transport.from": previousTransport.rawValue, "transport.to": resolved.transport.rawValue]
            )
        }
        try? await client.updateBaseURL(resolved.url)
        if startSseNow { sseClient?.start(baseURL: resolved.url) } else { sseClient?.updateBaseURL(resolved.url) }
        await refreshStatus()
        reloadGeneration += 1
    }

    func refreshStatus(forceRefresh: Bool = false) async {
        do {
            async let bootReq = client.fetchBootstrap(forceRefresh: forceRefresh)
            async let healthReq = client.fetchHealth()
            let (snap, nextHealth) = try await (bootReq, healthReq)
            telemetryStore.apply(snapshot: snap, health: nextHealth)
            servicesStore.apply(bootstrap: snap)
            connectionPhase = .connected
            if !isDemoMode && simOverrideURL == nil { TelemetryStore.persistBootstrap(snap) }
            if !isDemoMode {
                async let wanReq: WanStatus? = try? client.fetchWanStatus(forceRefresh: forceRefresh)
                async let alertsReq: RouterAlertsResponse? = try? client.fetchRouterAlerts(forceRefresh: forceRefresh)
                let (fetchedWan, fetchedAlerts) = await (wanReq, alertsReq)
                if let fetchedWan {
                    servicesStore.wanStatus = fetchedWan
                    syncStatus(from: fetchedWan)
                }
                if let fetchedAlerts {
                    telemetryStore.seedRouterAlerts(fetchedAlerts.recentAlerts)
                    featureCache.routerAlerts = fetchedAlerts
                }
                prefetchCellular()
            } else {
                let demoWan = await client.demoStore.wanStatus
                servicesStore.wanStatus = demoWan
                syncStatus(from: demoWan)
            }
            await telemetry.setServerEndpoint(snap.observability.endpoint)
            await telemetry.setRouterEnabled(snap.observability.enabled, persist: !snap.observability.envOverride)
            await telemetry.flush(using: client)
            liveActivity.publishSnapshot(status: status, latestOtpCode: lastSmsEvent?.otpCode, latestSmsThreadId: lastSmsEvent?.message.threadId)
        } catch AgentClientError.unauthorized {
            await client.clearCache()
            clearAllCaches()
            connectionPhase = .needsAuth
            isAuthSheetPresented = false
            await telemetry.recordLog(severity: .warn, body: "Authentication required (401)", attributes: ["transport": endpoint.transport.rawValue])
        } catch {
            let detail = switch error {
            case let AgentClientError.api(statusCode, apiErr): "HTTP \(statusCode) [\(apiErr.code)] \(apiErr.message)"
            case let AgentClientError.httpStatus(statusCode): "HTTP \(statusCode)"
            case let AgentClientError.transport(message): "transport \(message)"
            case let AgentClientError.decodingFailed(message): "decode \(message)"
            default: error.localizedDescription
            }
            if !telemetryStore.hasLiveSnapshot && !isDemoMode {
                connectionPhase = .unreachable(detail)
            }
            await telemetry.recordLog(severity: .warn, body: "Status refresh failed: \(detail)", attributes: ["transport": endpoint.transport.rawValue])
            if case AgentClientError.transport = error {
                await triggerRecoveryDiscoveryIfNeeded()
            }
        }
    }
}
