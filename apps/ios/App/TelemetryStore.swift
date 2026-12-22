import Foundation
import Observation

@MainActor
@Observable
final class TelemetryStore {
    static let bootstrapCacheKey = "openlinklan.bootstrap.v1"
    private static let bootstrapCacheMaxAge: TimeInterval = 600
    private static let bootstrapEncoder = ContractDateCodec.makeEncoder()
    private static let bootstrapDecoder = ContractDateCodec.makeDecoder()

    private struct PersistedBootstrap: Codable {
        let savedAt: Date
        let data: BootstrapSnapshot
    }

    private(set) var hasLiveSnapshot: Bool
    var status: RouterStatus
    var health: HealthStatus
    var telemetryHistory: TelemetryHistory
    var clientsResponse: ClientsResponse
    var charging: PowerChargingStatus
    var thermals: PowerThermalsStatus
    var otaStatus: OtaStatus
    var lcdSettings: LcdSettings

    var lastPowerEvent: SsePowerData?
    var lastClientsEvent: SseClientsData?
    var lastSmsEvent: SseSmsReceivedData?
    var lastOtaState: SseOtaStateData?
    var latestLteRsrp: Double?
    var latestNrRsrp: Double?
    var lastEsimProgress: SseEsimProgressData?
    var lastControlsEvent: SseControlsEventData?
    var recentTelemetrySamples: [TelemetrySample] = []
    private(set) var combinedTelemetrySamples: [TelemetrySample] = []
    var recentRouterAlerts: [RouterAlertEvent]
    var lastRouterAlert: RouterAlertEvent?
    var unreadNotificationCount: Int = 0
    var recentSmsNotifications: [SseSmsReceivedData] = []

    init(hydrated: BootstrapSnapshot?, isDemoMode: Bool = DemoMode.isEnabled) {
        self.hasLiveSnapshot = isDemoMode || hydrated != nil
        self.status = hydrated?.status ?? (isDemoMode ? DemoFixtures.status : .empty)
        self.health = isDemoMode ? DemoFixtures.health : .empty
        self.telemetryHistory = hydrated?.history ?? (isDemoMode ? DemoFixtures.telemetryHistory : .empty)
        self.clientsResponse = hydrated?.clients ?? (isDemoMode ? DemoFixtures.clients : .empty)
        self.charging = hydrated?.charging ?? (isDemoMode ? DemoFixtures.charging : .empty)
        self.thermals = hydrated?.thermals ?? (isDemoMode ? DemoFixtures.thermals : .empty)
        self.otaStatus = hydrated?.ota ?? (isDemoMode ? DemoFixtures.otaStatus : .empty)
        self.lcdSettings = hydrated?.lcd ?? (isDemoMode ? DemoFixtures.lcd : .empty)
        self.recentRouterAlerts = isDemoMode ? DemoFixtures.routerAlerts.recentAlerts : []
        self.lastRouterAlert = isDemoMode ? DemoFixtures.routerAlerts.recentAlerts.first : nil
        self.combinedTelemetrySamples = Array(self.telemetryHistory.samples.suffix(120))
    }

    private func rebuildCombinedTelemetrySamples() {
        let total = telemetryHistory.samples.count + recentTelemetrySamples.count
        if total <= 120 {
            combinedTelemetrySamples = telemetryHistory.samples + recentTelemetrySamples
        } else if recentTelemetrySamples.count >= 120 {
            combinedTelemetrySamples = Array(recentTelemetrySamples.suffix(120))
        } else {
            let histKeep = 120 - recentTelemetrySamples.count
            combinedTelemetrySamples = Array(telemetryHistory.samples.suffix(histKeep)) + recentTelemetrySamples
        }
    }

    func resetToEmpty() {
        hasLiveSnapshot = false
        status = .empty
        health = .empty
        telemetryHistory = .empty
        clientsResponse = .empty
        charging = .empty
        thermals = .empty
        otaStatus = .empty
        lcdSettings = .empty
        lastPowerEvent = nil
        lastClientsEvent = nil
        lastSmsEvent = nil
        lastOtaState = nil
        latestLteRsrp = nil
        latestNrRsrp = nil
        lastEsimProgress = nil
        lastControlsEvent = nil
        recentTelemetrySamples = []
        combinedTelemetrySamples = []
        recentRouterAlerts = []
        lastRouterAlert = nil
        unreadNotificationCount = 0
        recentSmsNotifications = []
    }

    func seedRouterAlerts(_ alerts: [RouterAlertEvent]) {
        var byId: [String: RouterAlertEvent] = [:]
        for alert in recentRouterAlerts { byId[alert.id] = alert }
        for alert in alerts { byId[alert.id] = alert }
        recentRouterAlerts = Array(
            byId.values.sorted { $0.timestamp > $1.timestamp }.prefix(32)
        )
        if lastRouterAlert == nil {
            lastRouterAlert = recentRouterAlerts.first
        }
    }

    func markAllNotificationsRead() {
        unreadNotificationCount = 0
    }

    func apply(snapshot: BootstrapSnapshot, health nextHealth: HealthStatus) {
        hasLiveSnapshot = true
        status = snapshot.status
        telemetryHistory = snapshot.history
        clientsResponse = snapshot.clients
        charging = snapshot.charging
        thermals = snapshot.thermals
        otaStatus = snapshot.ota
        lcdSettings = snapshot.lcd
        health = nextHealth
        rebuildCombinedTelemetrySamples()
    }

    func apply(
        event: SseEvent,
        servicesStore: ServicesStore,
        liveActivity: LiveActivityCoordinator,
        localNotifications: LocalNotificationManager? = nil
    ) {
        switch event {
        case .telemetry(let data):
            var next = status
            next.carrierName = data.carrierName; next.networkMode = data.networkMode
            next.caSummary = data.caSummary; next.primaryBand = data.primaryBand
            next.rsrp = data.rsrp; next.sinr = data.sinr; next.rsrq = data.rsrq; next.rssi = data.rssi
            next.signalQuality = data.signalQuality; next.dlMbps = data.dlMbps; next.ulMbps = data.ulMbps
            if let v = data.servingPci { next.servingPci = v }
            if let v = data.servingArfcn { next.servingArfcn = v }
            if let v = data.servingRat { next.servingRat = v }
            if let v = data.lteRsrp {
                next.lteRsrp = Int(v.rounded())
                if latestLteRsrp != v { latestLteRsrp = v }
            }
            if let v = data.lteSinr { next.lteSinr = v }
            if let v = data.nrRsrp {
                next.nrRsrp = Int(v.rounded())
                if latestNrRsrp != v { latestNrRsrp = v }
            }
            if let v = data.nrSinr { next.nrSinr = v }
            next.timestamp = data.timestamp
            if let rfScore = data.rfScore { next.rfScore = rfScore }
            if let caBw = data.caBandwidthMhz { next.caBandwidthMhz = caBw }
            if next != status { status = next }
            recentTelemetrySamples.append(TelemetrySample(
                timestamp: data.timestamp, dlMbps: data.dlMbps, ulMbps: data.ulMbps, rsrp: data.rsrp, sinr: data.sinr,
                signalQuality: data.signalQuality, caSummary: data.caSummary, primaryBand: data.primaryBand, eventMarker: data.eventMarker
            ))
            if recentTelemetrySamples.count > 120 { recentTelemetrySamples.removeFirst(recentTelemetrySamples.count - 120) }
            rebuildCombinedTelemetrySamples()
            liveActivity.publishSnapshot(status: status, latestOtpCode: lastSmsEvent?.otpCode, latestSmsThreadId: lastSmsEvent?.message.threadId)
        case .power(let power):
            lastPowerEvent = power
            var nextCharging = charging
            nextCharging.batteryPct = power.batteryPct
            nextCharging.scTuisoc = power.scTuisoc
            if nextCharging != charging { charging = nextCharging }
            var nextStatus = status
            nextStatus.batteryPct = power.batteryPct
            nextStatus.scTuisoc = power.scTuisoc
            if nextStatus != status { status = nextStatus }
        case .clients(let clients):
            lastClientsEvent = clients
            clientsResponse = ClientsResponse(
                totalCount: clients.clients.count,
                blockedCount: clients.clients.filter(\.blocked).count,
                clients: clients.clients
            )
            status.clientsCount = clients.clients.count
        case .smsReceived(let sms):
            lastSmsEvent = sms
            if !recentSmsNotifications.contains(where: { $0.message.id == sms.message.id }) {
                recentSmsNotifications.insert(sms, at: 0)
                if recentSmsNotifications.count > 20 {
                    recentSmsNotifications.removeLast(recentSmsNotifications.count - 20)
                }
                unreadNotificationCount += 1
            }
            localNotifications?.deliver(sms: sms)
            liveActivity.publishSnapshot(status: status, latestOtpCode: sms.otpCode ?? sms.message.otpCode, latestSmsThreadId: sms.message.threadId)
        case .routerAlert(let data):
            lastRouterAlert = data.alert
            let isNew = !recentRouterAlerts.contains(where: { $0.id == data.alert.id })
            recentRouterAlerts.removeAll { $0.id == data.alert.id }
            recentRouterAlerts.insert(data.alert, at: 0)
            if recentRouterAlerts.count > 32 {
                recentRouterAlerts.removeLast(recentRouterAlerts.count - 32)
            }
            if isNew {
                unreadNotificationCount += 1
            }
            localNotifications?.deliver(alert: data.alert)
            liveActivity.publishSnapshot(
                status: status,
                latestOtpCode: lastSmsEvent?.otpCode,
                latestSmsThreadId: lastSmsEvent?.message.threadId,
                activeRouterAlert: data.alert
            )
        case .otaState(let ota):
            lastOtaState = ota
            var nextOta = otaStatus
            nextOta.trialActive = ota.trialActive
            nextOta.trialStatus = ota.trialStatus
            if let rem = ota.trialSecondsRemaining { nextOta.trialSecondsRemaining = rem }
            if let pend = ota.pendingVersion { nextOta.pendingVersion = pend }
            nextOta.progress = ota.progress
            if nextOta != otaStatus { otaStatus = nextOta }
        case .lcdSettings(let lcd):
            lcdSettings.stealth = lcd.stealth
        case .wanState(let wan):
            servicesStore.applyWanState(wan, into: self)
            liveActivity.publishSnapshot(
                status: status,
                latestOtpCode: lastSmsEvent?.otpCode,
                latestSmsThreadId: lastSmsEvent?.message.threadId
            )
        case .esimProgress(let progress):
            lastEsimProgress = progress
        case .controlsEvent(let controls):
            lastControlsEvent = controls
        case .unknown:
            break
        }
    }

    static func persistBootstrap(_ snapshot: BootstrapSnapshot) {
        guard let encoded = try? bootstrapEncoder.encode(PersistedBootstrap(savedAt: Date(), data: snapshot)) else {
            return
        }
        UserDefaults.standard.set(encoded, forKey: bootstrapCacheKey)
    }

    static func loadPersistedBootstrap() -> (snapshot: BootstrapSnapshot?, decodeError: String?) {
        guard let raw = UserDefaults.standard.data(forKey: bootstrapCacheKey) else {
            return (nil, nil)
        }
        let envelope: PersistedBootstrap
        do {
            envelope = try bootstrapDecoder.decode(PersistedBootstrap.self, from: raw)
        } catch {
            return (nil, error.localizedDescription)
        }
        let age = Date().timeIntervalSince(envelope.savedAt)
        guard age >= -60 && age <= bootstrapCacheMaxAge else {
            UserDefaults.standard.removeObject(forKey: bootstrapCacheKey)
            return (nil, nil)
        }
        return (envelope.data, nil)
    }

    static func clearPersistedBootstrap() {
        UserDefaults.standard.removeObject(forKey: bootstrapCacheKey)
    }
}
