import Foundation

// MARK: - 1. Autonomous Multi-SIM / Multi-eSIM Intelligence

enum DefaultPriority100: DefaultValueProvider { static var defaultValue: Int { 100 } }
enum DefaultPoorRfRsrp: DefaultValueProvider { static var defaultValue: Double { -118.0 } }
enum DefaultPoorRfSinr: DefaultValueProvider { static var defaultValue: Double { -3.0 } }
enum DefaultInt300: DefaultValueProvider { static var defaultValue: Int { 300 } }
enum DefaultInt600: DefaultValueProvider { static var defaultValue: Int { 600 } }
enum DefaultInt1800: DefaultValueProvider { static var defaultValue: Int { 1800 } }
enum DefaultInt2: DefaultValueProvider { static var defaultValue: Int { 2 } }
enum DefaultInt15: DefaultValueProvider { static var defaultValue: Int { 15 } }
enum DefaultInt80: DefaultValueProvider { static var defaultValue: Int { 80 } }
enum DefaultAlertEvents: DefaultValueProvider { static var defaultValue: [RouterAlertKind] { RouterAlertKind.allKnown } }

struct EsimProfileMetadata: Codable, Sendable, Equatable, Identifiable {
    var id: String { profileKey }
    var profileKey: String
    var label: String
    var carrier: String? = nil
    var countryMcc: String? = nil
    @CodableDefault<DefaultFalse> var roamingAllowed: Bool = false
    var monthlyQuotaMb: Int64? = nil
    var billingDay: Int? = nil
    var expiresAt: String? = nil
    @CodableDefault<DefaultPriority100> var priority: Int = 100
    var boundApn: String? = nil
    @CodableDefault<DefaultOneInt> var slot: Int = 1
    @CodableDefault<DefaultZeroInt64> var usedMb: Int64 = 0
    var updatedAt: Date = Date()

    static func isRawIdentifierKey(_ key: String) -> Bool {
        let digits = key.filter(\.isNumber)
        return digits.count >= 15
    }
}

struct EsimProfileMetadataUpdateRequest: Codable, Sendable, Equatable {
    var label: String
    var carrier: String? = nil
    var countryMcc: String? = nil
    var roamingAllowed: Bool? = nil
    var monthlyQuotaMb: Int64? = nil
    var billingDay: Int? = nil
    var expiresAt: String? = nil
    var priority: Int? = nil
    var boundApn: String? = nil
    var slot: Int? = nil
    var usedMb: Int64? = nil
}

struct EsimMetadataListResponse: Codable, Sendable, Equatable {
    var profiles: [EsimProfileMetadata]
}

struct AutoSimPolicyConfig: Codable, Sendable, Equatable {
    static let defaultConfig = AutoSimPolicyConfig()

    @CodableDefault<DefaultFalse> var enabled: Bool = false
    @CodableDefault<DefaultTrue> var failoverOnDeadWan: Bool = true
    var failoverOnQuotaPct: Int? = 95
    @CodableDefault<DefaultFalse> var failoverOnPoorRf: Bool = false
    @CodableDefault<DefaultPoorRfRsrp> var poorRfRsrpDbm: Double = -118.0
    @CodableDefault<DefaultPoorRfSinr> var poorRfSinrDb: Double = -3.0
    @CodableDefault<DefaultInt300> var poorRfDwellS: Int = 300
    @CodableDefault<DefaultFalse> var countryMccAutoSwitch: Bool = false
    @CodableDefault<DefaultInt600> var countryMccDwellS: Int = 600
    @CodableDefault<DefaultTrue> var roamingGuardEnabled: Bool = true
    @CodableDefault<DefaultInt1800> var dwellS: Int = 1800
    @CodableDefault<DefaultInt2> var maxSwitchesPerHour: Int = 2

    func sanitized() -> AutoSimPolicyConfig {
        var next = self
        next.failoverOnQuotaPct = next.failoverOnQuotaPct.map { min(100, max(50, $0)) }
        next.poorRfRsrpDbm = next.poorRfRsrpDbm.isFinite ? min(-95.0, max(-135.0, next.poorRfRsrpDbm)) : -118.0
        next.poorRfSinrDb = next.poorRfSinrDb.isFinite ? min(5.0, max(-15.0, next.poorRfSinrDb)) : -3.0
        next.poorRfDwellS = min(3600, max(60, next.poorRfDwellS))
        next.countryMccDwellS = min(1800, max(600, next.countryMccDwellS))
        next.dwellS = min(7200, max(300, next.dwellS))
        next.maxSwitchesPerHour = min(2, max(1, next.maxSwitchesPerHour))
        return next
    }
}

struct AutoSimPolicyStatus: Codable, Sendable, Equatable {
    var activeSlot: Int
    var activeProfileKey: String? = nil
    var servingMcc: String? = nil
    var switchesLastHour: Int
    var dwellRemainingS: Int
    var lastSwitchAt: Date? = nil
    var lastSwitchReason: String? = nil
    var pausedByEsimLock: Bool
    var selfHealExhausted: Bool
}

struct AutoSimPolicyResponse: Codable, Sendable, Equatable {
    var config: AutoSimPolicyConfig
    var status: AutoSimPolicyStatus
}

// MARK: - 2. Multi-Rule Scheduler & Smart Wi-Fi Repeater

enum ScheduleRuleActionTag: Sendable {}
typealias ScheduleRuleAction = LossyString<ScheduleRuleActionTag>
extension LossyString where Tag == ScheduleRuleActionTag {
    static let reboot = Self(rawValue: "reboot")
    static let modemReset = Self(rawValue: "modem_reset")
    static let toggleAp = Self(rawValue: "toggle_ap")
    static let toggleVpn = Self(rawValue: "toggle_vpn")
    static let deskCap = Self(rawValue: "desk_cap")

    static let allKnown: [Self] = [.reboot, .modemReset, .toggleAp, .toggleVpn, .deskCap]

    var displayLabel: String {
        switch self {
        case .reboot: "Reboot Router"
        case .modemReset: "Modem Reset"
        case .toggleAp: "Toggle Wi-Fi AP"
        case .toggleVpn: "Toggle VPN"
        case .deskCap: "Set Charge Cap"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

struct ScheduleRule: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    @CodableDefault<DefaultTrue> var enabled: Bool = true
    @DefaultEmpty var daysOfWeek: [Int] = []
    var hour: Int
    var minute: Int
    var action: ScheduleRuleAction
    var enabledState: Bool? = nil
    var deskCapSoc: Int? = nil
    var lastRunAt: Date? = nil

    var formattedTime: String {
        String(format: "%02d:%02d", hour, minute)
    }

    var daysSummary: String {
        if daysOfWeek.isEmpty || daysOfWeek.count == 7 { return "Every day" }
        let labels = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        return daysOfWeek.sorted().compactMap { labels.indices.contains($0) ? labels[$0] : nil }.joined(separator: ", ")
    }
}

struct WifiCloneClientMacRequest: Codable, Sendable, Equatable {
    var clientId: String
}

// MARK: - 3. Unified Router Alert Bus

enum RouterAlertKindTag: Sendable {}
typealias RouterAlertKind = LossyString<RouterAlertKindTag>
extension LossyString where Tag == RouterAlertKindTag {
    static let wanFailover = Self(rawValue: "wan_failover")
    static let simAutoSwitch = Self(rawValue: "sim_auto_switch")
    static let quotaWarn = Self(rawValue: "quota_warn")
    static let quotaCap = Self(rawValue: "quota_cap")
    static let thermalThrottle = Self(rawValue: "thermal_throttle")
    static let lowBattery = Self(rawValue: "low_battery")
    static let captivePortal = Self(rawValue: "captive_portal")
    static let unknownClient = Self(rawValue: "unknown_client")

    static let allKnown: [Self] = [
        .wanFailover, .simAutoSwitch, .quotaWarn, .quotaCap,
        .thermalThrottle, .lowBattery, .captivePortal, .unknownClient,
    ]

    var displayLabel: String {
        switch self {
        case .wanFailover: "WAN Failover"
        case .simAutoSwitch: "SIM Auto-Switch"
        case .quotaWarn: "Quota Warning"
        case .quotaCap: "Quota Cap Reached"
        case .thermalThrottle: "Thermal Throttle"
        case .lowBattery: "Low Battery"
        case .captivePortal: "Captive Portal"
        case .unknownClient: "Unknown Client"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var symbolName: String {
        switch self {
        case .wanFailover: "arrow.triangle.branch"
        case .simAutoSwitch: "simcard.2"
        case .quotaWarn: "chart.bar.xaxis"
        case .quotaCap: "hand.raised.fill"
        case .thermalThrottle: "thermometer.high"
        case .lowBattery: "battery.25percent"
        case .captivePortal: "lock.open"
        case .unknownClient: "person.badge.shield.exclamationmark"
        default: "bell.badge"
        }
    }
}

struct RouterAlertConfig: Codable, Sendable, Equatable {
    static let defaultConfig = RouterAlertConfig()
    static let knownSinks: [String] = ["bark", "ntfy", "webhook", "smtp", "sms_to_sms", "apns", "web_push"]

    @CodableDefault<DefaultTrue> var enabled: Bool = true
    @CodableDefault<DefaultInt300> var cooldownS: Int = 300
    @CodableDefault<DefaultInt15> var lowBatteryPct: Int = 15
    @CodableDefault<DefaultInt80> var quotaWarnPct: Int = 80
    @CodableDefault<DefaultAlertEvents> var enabledEvents: [RouterAlertKind] = RouterAlertKind.allKnown
    @DefaultEmpty var sinks: [String] = []
}

struct RouterAlertEvent: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var kind: RouterAlertKind
    var severity: String
    var title: String
    var message: String
    var timestamp: Date
    var dispatchedSinks: [String]
    var queuedRetries: Int
}

struct RouterAlertsResponse: Codable, Sendable, Equatable {
    var config: RouterAlertConfig
    var recentAlerts: [RouterAlertEvent]
    var retryQueueDepth: Int
}

struct RouterAlertTestRequest: Codable, Sendable, Equatable {
    var kind: RouterAlertKind? = nil
    var sink: String? = nil
}

struct RouterAlertTestResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var kind: RouterAlertKind
    var dispatchedSinks: [String]
    var message: String
}

// MARK: - 4. 24h / 7d Telemetry History & On-Demand Speedtest / Bufferbloat

enum TelemetryHistoryWindow: String, CaseIterable, Identifiable, Sendable {
    case live = "live"
    case hours24 = "24h"
    case days7 = "7d"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .live: "Live"
        case .hours24: "24h"
        case .days7: "7d"
        }
    }
}

struct TelemetryHistoryBucket: Codable, Sendable, Equatable, Identifiable {
    var id: String { "\(timestamp.timeIntervalSince1970)-\(bucketSeconds)" }
    var timestamp: Date
    var bucketSeconds: Int
    var sampleCount: Int
    var rsrp: Double
    var sinr: Double
    var rfScore: Int
    var caBandwidthMhz: Double
    var rttMs: Double? = nil
    var lossPct: Double? = nil
    var dlMbps: Double
    var ulMbps: Double
    var eventMarker: String? = nil
}

enum BufferbloatGradeTag: Sendable {}
typealias BufferbloatGrade = LossyString<BufferbloatGradeTag>
extension LossyString where Tag == BufferbloatGradeTag {
    static let aPlus = Self(rawValue: "A+")
    static let a = Self(rawValue: "A")
    static let b = Self(rawValue: "B")
    static let c = Self(rawValue: "C")
    static let d = Self(rawValue: "D")
    static let f = Self(rawValue: "F")

    var displayLabel: String { rawValue }

    var qualityDescription: String {
        switch self {
        case .aPlus: "Minimal latency under load"
        case .a: "Low bufferbloat"
        case .b: "Moderate latency under load"
        case .c: "Noticeable bufferbloat"
        case .d: "High latency under load"
        case .f: "Severe bufferbloat"
        default: "Measured latency grade"
        }
    }
}

struct SpeedtestRequest: Codable, Sendable, Equatable {
    var targetUrl: String? = nil
    var durationS: Int? = nil
}

struct SpeedtestResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var target: String
    var dlMbps: Double
    var ulMbps: Double
    var idleRttMs: Double
    var loadedRttMs: Double
    var bloatMs: Double
    var grade: BufferbloatGrade
    var bytesDownloaded: Int64
    var bytesUploaded: Int64
    var durationMs: Int64
    var timestamp: Date
    var error: String? = nil
}
