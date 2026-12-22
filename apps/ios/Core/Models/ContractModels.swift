import Foundation

enum ContractDateCodec {
    private static func isLeapYear(_ y: Int) -> Bool {
        (y % 4 == 0) && (y % 100 != 0 || y % 400 == 0)
    }

    private static func daysInMonth(_ y: Int, _ m: Int) -> Int {
        switch m {
        case 1, 3, 5, 7, 8, 10, 12: 31
        case 4, 6, 9, 11: 30
        case 2: isLeapYear(y) ? 29 : 28
        default: 0
        }
    }

    /// Exact RFC3339 / ISO8601 internet-date parser (zero formatter allocation, Sendable, Swift 6 safe).
    static func parseDate(_ raw: String) -> Date? {
        let bytes = Array(raw.utf8)
        let n = bytes.count
        guard n >= 20 else { return nil }
        func digit(_ i: Int) -> Int? {
            let b = bytes[i]
            return (b >= 0x30 && b <= 0x39) ? Int(b - 0x30) : nil
        }
        func read2(_ i: Int) -> Int? {
            guard let a = digit(i), let b = digit(i + 1) else { return nil }
            return a * 10 + b
        }
        func read4(_ i: Int) -> Int? {
            guard let a = read2(i), let b = read2(i + 2) else { return nil }
            return a * 100 + b
        }
        guard bytes[4] == 0x2D, bytes[7] == 0x2D, // '-'
              bytes[10] == 0x54 || bytes[10] == 0x74 || bytes[10] == 0x20, // 'T'/'t'/' '
              bytes[13] == 0x3A, bytes[16] == 0x3A, // ':'
              let year = read4(0), let month = read2(5), let day = read2(8),
              let hour = read2(11), let minute = read2(14), let second = read2(17),
              (1...12).contains(month), (1...daysInMonth(year, month)).contains(day),
              (0...23).contains(hour), (0...59).contains(minute), (0...60).contains(second) else {
            return nil
        }
        var idx = 19
        var fracSeconds = 0.0
        if idx < n && bytes[idx] == 0x2E { // '.'
            idx += 1
            let start = idx
            var scale = 0.1
            while idx < n, let d = digit(idx) {
                if scale >= 1e-9 {
                    fracSeconds += Double(d) * scale
                    scale *= 0.1
                }
                idx += 1
            }
            guard idx > start else { return nil }
        }
        var tzOffsetSeconds = 0
        guard idx < n else { return nil }
        let tz = bytes[idx]
        if tz == 0x5A || tz == 0x7A { // 'Z'/'z'
            guard idx + 1 == n else { return nil }
        } else if tz == 0x2B || tz == 0x2D { // '+'/'-'
            guard idx + 6 == n, bytes[idx + 3] == 0x3A,
                  let tzH = read2(idx + 1), let tzM = read2(idx + 4),
                  (0...23).contains(tzH), (0...59).contains(tzM) else {
                return nil
            }
            let sign = tz == 0x2B ? 1 : -1
            tzOffsetSeconds = sign * (tzH * 3600 + tzM * 60)
        } else {
            return nil
        }

        // Howard Hinnant civil-to-days since 1970-01-01
        let yAdj = year - (month <= 2 ? 1 : 0)
        let era = (yAdj >= 0 ? yAdj : yAdj - 399) / 400
        let yoe = yAdj - era * 400
        let doy = (153 * (month + (month > 2 ? -3 : 9)) + 2) / 5 + day - 1
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
        let days = Int64(era) * 146_097 + Int64(doe) - 719_468
        let wholeSeconds = days * 86_400 + Int64(hour * 3600 + minute * 60 + second - tzOffsetSeconds)
        return Date(timeIntervalSince1970: Double(wholeSeconds) + fracSeconds)
    }

    /// Formats a `Date` as UTC RFC3339 with rounded millisecond precision (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
    static func formatDate(_ date: Date) -> String {
        let totalMs = Int64((date.timeIntervalSince1970 * 1000.0).rounded())
        var wholeSeconds = totalMs / 1000
        var ms = Int(totalMs % 1000)
        if ms < 0 { ms += 1000; wholeSeconds -= 1 }
        var days = wholeSeconds / 86_400
        var sod = Int(wholeSeconds % 86_400)
        if sod < 0 { sod += 86_400; days -= 1 }
        let z = days + 719_468
        let era = (z >= 0 ? z : z - 146_096) / 146_097
        let doe = Int(z - era * 146_097)
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365
        let y = Int(era) * 400 + yoe
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100)
        let mp = (5 * doy + 2) / 153
        let day = doy - (153 * mp + 2) / 5 + 1
        let month = mp + (mp < 10 ? 3 : -9)
        let year = y + (month <= 2 ? 1 : 0)
        let hour = sod / 3600
        let minute = (sod % 3600) / 60
        let second = sod % 60
        func put2(_ v: Int, into buf: inout [UInt8]) {
            buf.append(UInt8(0x30 + (v / 10) % 10))
            buf.append(UInt8(0x30 + v % 10))
        }
        var out: [UInt8] = []
        out.reserveCapacity(24)
        put2(year / 100, into: &out); put2(year % 100, into: &out)
        out.append(0x2D); put2(month, into: &out)
        out.append(0x2D); put2(day, into: &out)
        out.append(0x54); put2(hour, into: &out)
        out.append(0x3A); put2(minute, into: &out)
        out.append(0x3A); put2(second, into: &out)
        out.append(0x2E)
        out.append(UInt8(0x30 + (ms / 100) % 10))
        out.append(UInt8(0x30 + (ms / 10) % 10))
        out.append(UInt8(0x30 + ms % 10))
        out.append(0x5A)
        return String(decoding: out, as: UTF8.self)
    }

    static func makeDecoder() -> JSONDecoder {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        decoder.dateDecodingStrategy = .custom { decoder in
            let container = try decoder.singleValueContainer()
            let raw = try container.decode(String.self)
            guard let date = parseDate(raw) else {
                throw DecodingError.dataCorruptedError(
                    in: container,
                    debugDescription: "Invalid RFC3339 date: \(raw)"
                )
            }
            return date
        }
        return decoder
    }

    static func makeEncoder() -> JSONEncoder {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        encoder.dateEncodingStrategy = .custom { date, encoder in
            var container = encoder.singleValueContainer()
            try container.encode(formatDate(date))
        }
        return encoder
    }
}

@propertyWrapper
struct DefaultEmpty<T: Codable & Sendable & Equatable & RangeReplaceableCollection>: Codable, Sendable, Equatable
where T.Element: Codable & Sendable & Equatable {
    var wrappedValue: T

    init(wrappedValue: T = T()) {
        self.wrappedValue = wrappedValue
    }

    init(from decoder: any Decoder) throws {
        wrappedValue = try decoder.singleValueContainer().decode(T.self)
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(wrappedValue)
    }
}

extension KeyedDecodingContainer {
    func decode<T>(_ type: DefaultEmpty<T>.Type, forKey key: Key) throws -> DefaultEmpty<T> {
        try decodeIfPresent(type, forKey: key) ?? DefaultEmpty(wrappedValue: T())
    }

    func decode<P: DefaultValueProvider>(_ type: CodableDefault<P>.Type, forKey key: Key) throws -> CodableDefault<P> {
        try decodeIfPresent(type, forKey: key) ?? CodableDefault(wrappedValue: P.defaultValue)
    }
}

protocol DefaultValueProvider {
    associatedtype Value: Codable & Sendable & Equatable
    static var defaultValue: Value { get }
}

@propertyWrapper
struct CodableDefault<Provider: DefaultValueProvider>: Codable, Sendable, Equatable {
    var wrappedValue: Provider.Value

    init(wrappedValue: Provider.Value = Provider.defaultValue) {
        self.wrappedValue = wrappedValue
    }

    init(from decoder: any Decoder) throws {
        wrappedValue = try decoder.singleValueContainer().decode(Provider.Value.self)
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(wrappedValue)
    }
}

enum DefaultFalse: DefaultValueProvider { static var defaultValue: Bool { false } }
enum DefaultTrue: DefaultValueProvider { static var defaultValue: Bool { true } }
enum DefaultZeroInt: DefaultValueProvider { static var defaultValue: Int { 0 } }
enum DefaultZeroInt64: DefaultValueProvider { static var defaultValue: Int64 { 0 } }
enum DefaultOneInt: DefaultValueProvider { static var defaultValue: Int { 1 } }
enum DefaultEmptyString: DefaultValueProvider { static var defaultValue: String { "" } }

struct ApiError: Codable, Sendable, Equatable {
    var code: String
    var message: String
    var retryable: Bool
    var details: String?
}

struct ActionAcceptedResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var delayS: Int?
    var message: String
}

struct AuthSessionResponse: Codable, Sendable, Equatable {
    var authenticated: Bool
}

struct AuthSetupResponse: Codable, Sendable, Equatable {
    var setupComplete: Bool
    var user: String
}

struct CreateAuthTokenRequest: Codable, Sendable, Equatable {
    var label: String
    var expiresInDays: Int? = 365
}

struct AuthTokenSummary: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var label: String
    var tokenPrefix: String
    var createdAt: Date
    var expiresAt: Date?
    var lastUsedAt: Date?
}

struct AuthTokenListResponse: Codable, Sendable, Equatable {
    var tokens: [AuthTokenSummary]
}

struct AuthTokenCreatedResponse: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var label: String
    var token: String
    var qrPayload: String
    var createdAt: Date? = nil
    var expiresAt: Date? = nil
}

struct ChangePasswordRequest: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var currentPassword: String
    var newPassword: String

    var description: String {
        "ChangePasswordRequest(currentPassword: <redacted>, newPassword: <redacted>)"
    }

    var debugDescription: String { description }
}

struct ChangePasswordResponse: Codable, Sendable, Equatable {
    var ok: Bool
}

struct AuthTokenRevokedResponse: Codable, Sendable, Equatable {
    var id: String
    var revoked: Bool
}

struct UpdateDeviceRequest: Codable, Sendable, Equatable {
    var deviceName: String
}

struct UpdateDeviceResponse: Codable, Sendable, Equatable {
    var deviceName: String
}

struct HealthStatus: Codable, Sendable, Equatable {
    var status: HealthRuntimeState
    var rssBytes: Int
    var fdCount: Int
    var uptimeS: Int
    var activeSlot: String
    var version: String
    var buildSeq: Int
    var trialActive: Bool
    var trialSecondsRemaining: Int
    var rildConnected: Bool
    var lastPanicSummary: String?
    var lastRollbackReason: String?
    var timestamp: Date
}

struct DiagnosticsBundle: Codable, Sendable, Equatable {
    var generatedAt: Date
    var routerModel: String
    var firmwareVersion: String
    var activeSlot: String
    var health: HealthStatus
    var lastPanicSummary: String?
    var lastRollbackReason: String?
    var rildErrorCounts: [String: Int]
    var iptablesDiff: [String]
    var ipRules: [String]
    var debloatDisabledPackages: [String]
    var recentLogs: [String]
    var redacted: Bool
}

struct RouterStatus: Codable, Sendable, Equatable {
    var deviceName: String
    var version: String
    var activeSlot: String
    var stockLcdMode: StockLcdMode
    var simSlot: Int
    var carrierName: String
    var networkMode: String
    var caSummary: String
    var primaryBand: String
    var rsrp: Double
    var sinr: Double
    var rsrq: Double
    var rssi: Double
    var signalQuality: SignalQuality
    var dlMbps: Double
    var ulMbps: Double
    var nrMode: NrMode
    var airplaneMode: Bool
    var mobileDataEnabled: Bool
    var dataRoamingEnabled: Bool
    var lanIp: String
    var usbIp: String
    var wanIp: String?
    var tailscaleIp: String?
    var tailscaleConnected: Bool
    var dohEnabled: Bool
    var clientsCount: Int
    var batteryPct: Int
    var chargingState: ChargingState
    var enableSc: Bool
    var scTuisoc: Int
    var uptimeS: Int
    var timestamp: Date
    var activeWan: WanActiveSource? = nil
    var wanFailoverActive: Bool? = nil
    var captivePortalActive: Bool? = nil
    var ethernetRole: EthernetRole? = nil
    var wifiWanSsid: String? = nil
    var activeVpnCount: Int? = nil
    var activePluginCount: Int? = nil
    var rfScore: Int? = nil
    var caBandwidthMhz: Double? = nil
    var rfAutoState: RfAutoState? = nil
    var endcDeactivated: Bool? = nil
    var servingPci: Int? = nil
    var servingArfcn: Int? = nil
    var servingRat: Int? = nil
    var lteRsrp: Int? = nil
    var lteSinr: Int? = nil
    var nrRsrp: Int? = nil
    var nrSinr: Int? = nil
    var routerWatts: Double? = nil
    var thermalStage: CooldownStage? = nil
    var powerProfile: PowerProfile? = nil
}

struct TelemetrySample: Codable, Sendable, Equatable {
    var timestamp: Date
    var dlMbps: Double
    var ulMbps: Double
    var rsrp: Double
    var sinr: Double
    var signalQuality: SignalQuality
    var caSummary: String
    var primaryBand: String
    var eventMarker: String?
}

struct TelemetryHistory: Codable, Sendable, Equatable {
    var capacity: Int
    var samples: [TelemetrySample]
    var window: String? = nil
    var buckets: [TelemetryHistoryBucket]? = nil
}

struct BootstrapSnapshot: Codable, Sendable, Equatable {
    var status: RouterStatus
    var history: TelemetryHistory
    var clients: ClientsResponse
    var charging: PowerChargingStatus
    var thermals: PowerThermalsStatus
    var ota: OtaStatus
    var lcd: LcdSettings
    var observability: ObservabilityStatus
    var capabilities: [String]? = nil
    var plugins: [PluginSummary]? = nil
    var tunnels: [VpnStatus]? = nil
}
