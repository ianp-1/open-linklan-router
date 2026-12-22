import Foundation

struct ConnectedClient: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var category: ClientCategory
    var connection: ClientConnection
    var interfaceName: String
    var ip: String
    var macMasked: String
    var channel: String?
    var signalDbm: Double?
    var rxMbps: Double?
    var txMbps: Double?
    var rxBytes: Int64
    var txBytes: Int64
    var connectedS: Int
    var blocked: Bool
    var hostname: String?
    var vendor: String?
    var model: String?
    var icon: String?
    var macRandomized: Bool?
    var customName: Bool?
    var rateLimitMbps: Int? = nil

    enum CodingKeys: String, CodingKey {
        case id, name, category, connection, ip, channel, blocked
        case hostname, vendor, model, icon
        case interfaceName = "interface"
        case macMasked, signalDbm, rxMbps, txMbps, rxBytes, txBytes, connectedS
        case macRandomized, customName, rateLimitMbps
    }
}

struct UpdateClientRequest: Codable, Sendable, Equatable {
    var name: String?
    var category: ClientCategory?
    var icon: String?
    var reset: Bool?
    var rateLimitMbps: Int? = nil
}

struct ClientsResponse: Codable, Sendable, Equatable {
    var totalCount: Int
    var blockedCount: Int
    var clients: [ConnectedClient]
}

struct SoftApConfig: Codable, Sendable, Equatable {
    var enabled: Bool
    var ssid: String
    var passphrase: String
    var passphraseMasked: String
    var band: SoftApBand
    var channel: Int
    var hidden: Bool
    var maxClients: Int
    var securityType: SoftApSecurityType
    var apIsolate: Bool
    var autoShutdownMinutes: Int
    var txPower: SoftApTxPower
    var txPowerSupported: Bool
    var txPowerDbm: Int?
    var channelWidth: SoftApChannelWidth
    var hwMode: SoftApHwMode
    var countryCode: String?
    var bandwidth80mhz: Bool? = nil
    var autoCountry: Bool? = nil

    enum CodingKeys: String, CodingKey {
        case enabled, ssid, passphrase, passphraseMasked, band, channel, hidden, maxClients
        case securityType, apIsolate, autoShutdownMinutes, txPower, txPowerSupported
        case txPowerDbm, channelWidth, hwMode, countryCode, autoCountry
        case bandwidth80mhz = "bandwidth_80mhz"
        case bandwidth80MhzCamel = "bandwidth80Mhz"
        case bandwidth80mhzLower = "bandwidth80mhz"
    }

    init(
        enabled: Bool,
        ssid: String,
        passphrase: String,
        passphraseMasked: String,
        band: SoftApBand,
        channel: Int,
        hidden: Bool,
        maxClients: Int,
        securityType: SoftApSecurityType,
        apIsolate: Bool,
        autoShutdownMinutes: Int,
        txPower: SoftApTxPower,
        txPowerSupported: Bool,
        txPowerDbm: Int?,
        channelWidth: SoftApChannelWidth,
        hwMode: SoftApHwMode,
        countryCode: String?,
        bandwidth80mhz: Bool? = nil,
        autoCountry: Bool? = nil
    ) {
        self.enabled = enabled
        self.ssid = ssid
        self.passphrase = passphrase
        self.passphraseMasked = passphraseMasked
        self.band = band
        self.channel = channel
        self.hidden = hidden
        self.maxClients = maxClients
        self.securityType = securityType
        self.apIsolate = apIsolate
        self.autoShutdownMinutes = autoShutdownMinutes
        self.txPower = txPower
        self.txPowerSupported = txPowerSupported
        self.txPowerDbm = txPowerDbm
        self.channelWidth = channelWidth
        self.hwMode = hwMode
        self.countryCode = countryCode
        self.bandwidth80mhz = bandwidth80mhz
        self.autoCountry = autoCountry
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        enabled = try c.decode(Bool.self, forKey: .enabled)
        ssid = try c.decode(String.self, forKey: .ssid)
        passphrase = try c.decode(String.self, forKey: .passphrase)
        passphraseMasked = try c.decode(String.self, forKey: .passphraseMasked)
        band = try c.decode(SoftApBand.self, forKey: .band)
        channel = try c.decode(Int.self, forKey: .channel)
        hidden = try c.decode(Bool.self, forKey: .hidden)
        maxClients = try c.decode(Int.self, forKey: .maxClients)
        securityType = try c.decode(SoftApSecurityType.self, forKey: .securityType)
        apIsolate = try c.decode(Bool.self, forKey: .apIsolate)
        autoShutdownMinutes = try c.decode(Int.self, forKey: .autoShutdownMinutes)
        txPower = try c.decode(SoftApTxPower.self, forKey: .txPower)
        txPowerSupported = try c.decode(Bool.self, forKey: .txPowerSupported)
        txPowerDbm = try c.decodeIfPresent(Int.self, forKey: .txPowerDbm)
        channelWidth = try c.decode(SoftApChannelWidth.self, forKey: .channelWidth)
        hwMode = try c.decode(SoftApHwMode.self, forKey: .hwMode)
        countryCode = try c.decodeIfPresent(String.self, forKey: .countryCode)
        bandwidth80mhz = try c.decodeIfPresent(Bool.self, forKey: .bandwidth80MhzCamel)
            ?? c.decodeIfPresent(Bool.self, forKey: .bandwidth80mhz)
            ?? c.decodeIfPresent(Bool.self, forKey: .bandwidth80mhzLower)
        autoCountry = try c.decodeIfPresent(Bool.self, forKey: .autoCountry)
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(enabled, forKey: .enabled)
        try c.encode(ssid, forKey: .ssid)
        try c.encode(passphrase, forKey: .passphrase)
        try c.encode(passphraseMasked, forKey: .passphraseMasked)
        try c.encode(band, forKey: .band)
        try c.encode(channel, forKey: .channel)
        try c.encode(hidden, forKey: .hidden)
        try c.encode(maxClients, forKey: .maxClients)
        try c.encode(securityType, forKey: .securityType)
        try c.encode(apIsolate, forKey: .apIsolate)
        try c.encode(autoShutdownMinutes, forKey: .autoShutdownMinutes)
        try c.encode(txPower, forKey: .txPower)
        try c.encode(txPowerSupported, forKey: .txPowerSupported)
        try c.encodeIfPresent(txPowerDbm, forKey: .txPowerDbm)
        try c.encode(channelWidth, forKey: .channelWidth)
        try c.encode(hwMode, forKey: .hwMode)
        try c.encodeIfPresent(countryCode, forKey: .countryCode)
        try c.encodeIfPresent(bandwidth80mhz, forKey: .bandwidth80mhz)
        try c.encodeIfPresent(autoCountry, forKey: .autoCountry)
    }
}

struct SoftApUpdateRequest: Codable, Sendable, Equatable {
    var enabled: Bool?
    var ssid: String
    var passphrase: String?
    var securityType: SoftApSecurityType?
    var band: SoftApBand
    var channel: Int
    var hidden: Bool
    var maxClients: Int
    var apIsolate: Bool?
    var autoShutdownMinutes: Int?
    var txPower: SoftApTxPower?
    var channelWidth: SoftApChannelWidth?
    var hwMode: SoftApHwMode?
    var countryCode: String?
    var bandwidth80mhz: Bool? = nil
    var autoCountry: Bool? = nil

    enum CodingKeys: String, CodingKey {
        case enabled, ssid, passphrase, securityType, band, channel, hidden, maxClients
        case apIsolate, autoShutdownMinutes, txPower, channelWidth, hwMode, countryCode, autoCountry
        case bandwidth80mhz = "bandwidth_80mhz"
        case bandwidth80MhzCamel = "bandwidth80Mhz"
        case bandwidth80mhzLower = "bandwidth80mhz"
    }

    init(
        enabled: Bool?,
        ssid: String,
        passphrase: String?,
        securityType: SoftApSecurityType?,
        band: SoftApBand,
        channel: Int,
        hidden: Bool,
        maxClients: Int,
        apIsolate: Bool?,
        autoShutdownMinutes: Int?,
        txPower: SoftApTxPower?,
        channelWidth: SoftApChannelWidth?,
        hwMode: SoftApHwMode?,
        countryCode: String?,
        bandwidth80mhz: Bool? = nil,
        autoCountry: Bool? = nil
    ) {
        self.enabled = enabled
        self.ssid = ssid
        self.passphrase = passphrase
        self.securityType = securityType
        self.band = band
        self.channel = channel
        self.hidden = hidden
        self.maxClients = maxClients
        self.apIsolate = apIsolate
        self.autoShutdownMinutes = autoShutdownMinutes
        self.txPower = txPower
        self.channelWidth = channelWidth
        self.hwMode = hwMode
        self.countryCode = countryCode
        self.bandwidth80mhz = bandwidth80mhz
        self.autoCountry = autoCountry
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled)
        ssid = try c.decode(String.self, forKey: .ssid)
        passphrase = try c.decodeIfPresent(String.self, forKey: .passphrase)
        securityType = try c.decodeIfPresent(SoftApSecurityType.self, forKey: .securityType)
        band = try c.decode(SoftApBand.self, forKey: .band)
        channel = try c.decode(Int.self, forKey: .channel)
        hidden = try c.decode(Bool.self, forKey: .hidden)
        maxClients = try c.decode(Int.self, forKey: .maxClients)
        apIsolate = try c.decodeIfPresent(Bool.self, forKey: .apIsolate)
        autoShutdownMinutes = try c.decodeIfPresent(Int.self, forKey: .autoShutdownMinutes)
        txPower = try c.decodeIfPresent(SoftApTxPower.self, forKey: .txPower)
        channelWidth = try c.decodeIfPresent(SoftApChannelWidth.self, forKey: .channelWidth)
        hwMode = try c.decodeIfPresent(SoftApHwMode.self, forKey: .hwMode)
        countryCode = try c.decodeIfPresent(String.self, forKey: .countryCode)
        bandwidth80mhz = try c.decodeIfPresent(Bool.self, forKey: .bandwidth80MhzCamel)
            ?? c.decodeIfPresent(Bool.self, forKey: .bandwidth80mhz)
            ?? c.decodeIfPresent(Bool.self, forKey: .bandwidth80mhzLower)
        autoCountry = try c.decodeIfPresent(Bool.self, forKey: .autoCountry)
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encodeIfPresent(enabled, forKey: .enabled)
        try c.encode(ssid, forKey: .ssid)
        try c.encodeIfPresent(passphrase, forKey: .passphrase)
        try c.encodeIfPresent(securityType, forKey: .securityType)
        try c.encode(band, forKey: .band)
        try c.encode(channel, forKey: .channel)
        try c.encode(hidden, forKey: .hidden)
        try c.encode(maxClients, forKey: .maxClients)
        try c.encodeIfPresent(apIsolate, forKey: .apIsolate)
        try c.encodeIfPresent(autoShutdownMinutes, forKey: .autoShutdownMinutes)
        try c.encodeIfPresent(txPower, forKey: .txPower)
        try c.encodeIfPresent(channelWidth, forKey: .channelWidth)
        try c.encodeIfPresent(hwMode, forKey: .hwMode)
        try c.encodeIfPresent(countryCode, forKey: .countryCode)
        try c.encodeIfPresent(bandwidth80mhz, forKey: .bandwidth80mhz)
        try c.encodeIfPresent(autoCountry, forKey: .autoCountry)
    }
}

enum SoftApOptions {
    static let channels24Ghz: [Int] = Array(1...13)
    static let channels5Ghz: [Int] = [36, 40, 44, 48, 149, 153, 157, 161]
    static let autoShutdownChoices: [Int] = [0, 10, 20, 30, 60, 120]
    static let countryCodes: [String] = [
        "AU", "BR", "CA", "CH", "CN", "DE", "ES", "FR", "GB", "HK",
        "IN", "IT", "JP", "KR", "MX", "NL", "NZ", "PL", "SE", "SG",
        "TW", "US",
    ]

    static func validChannels(for band: SoftApBand) -> [Int] {
        switch band {
        case .band24Ghz: [0] + channels24Ghz
        case .band5Ghz: [0] + channels5Ghz
        default: [0] + channels24Ghz + channels5Ghz
        }
    }

    static func availableChannelWidths(for band: SoftApBand) -> [SoftApChannelWidth] {
        SoftApChannelWidth.allKnown.filter { supportsChannelWidth($0, for: band) }
    }

    static func supportsChannelWidth(_ width: SoftApChannelWidth, for band: SoftApBand) -> Bool {
        !(band == .band24Ghz && width == .mhz80)
    }

    static func availableHwModes(for band: SoftApBand) -> [SoftApHwMode] {
        SoftApHwMode.allKnown.filter { supportsHwMode($0, for: band) }
    }

    static func supportsHwMode(_ mode: SoftApHwMode, for band: SoftApBand) -> Bool {
        !(band == .band24Ghz && mode == .mode11ac)
    }

    static func channelLabel(_ channel: Int) -> String {
        channel == 0 ? "Auto" : "Channel \(channel)"
    }

    static func autoShutdownLabel(_ minutes: Int) -> String {
        minutes == 0 ? "Off" : "\(minutes) min"
    }

    static func isPrintableAscii(_ value: String) -> Bool {
        value.unicodeScalars.allSatisfy { $0.value >= 0x20 && $0.value <= 0x7E }
    }

    static func ssidError(_ ssid: String) -> String? {
        if ssid.isEmpty { return "SSID is required." }
        if ssid.utf8.count > 32 { return "SSID must be 32 bytes or fewer." }
        return nil
    }

    static func passphraseError(passphrase: String, securityType: SoftApSecurityType, hasExistingPassphrase: Bool) -> String? {
        if securityType == .open { return nil }
        if passphrase.isEmpty {
            return hasExistingPassphrase ? nil : "Enter an 8-63 character passphrase for secured Wi-Fi."
        }
        if !isPrintableAscii(passphrase) {
            return "Passphrase must contain printable ASCII characters only."
        }
        if passphrase.count < 8 || passphrase.count > 63 {
            return "Passphrase must be 8-63 characters."
        }
        return nil
    }
}

struct TailscalePeer: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var hostname: String
    var dnsName: String?
    var tailscaleIp: String
    var os: String?
    var online: Bool
    var active: Bool
    var isExitNode: Bool
    var exitNodeOption: Bool
    var relay: String?
}

struct TailscaleStatus: Codable, Sendable, Equatable {
    var enabled: Bool
    var running: Bool
    var state: TailscaleState
    var tailnetIp: String?
    var magicDnsName: String?
    var exitNodeEnabled: Bool
    var exitNodeId: String?
    var advertiseRoutes: [String]
    var ipv6LeakProtection: Bool
    var tetherOffloadDisabled: Bool
    var peersOnline: Int
    var authUrl: String?
    var loginServer: String?
    var tailnetName: String?
    @DefaultEmpty var peers: [TailscalePeer]
}

struct TailscaleUpdateRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var exitNodeEnabled: Bool
    var exitNodeId: String?
    var advertiseRoutes: [String]
    var ipv6LeakProtection: Bool?
    var loginServer: String?
}

struct TailscaleLoginResponse: Codable, Sendable, Equatable {
    var authUrl: String
}

struct DohStatus: Codable, Sendable, Equatable {
    var enabled: Bool
    var listenAddr: String
    var provider: DohProvider
    var customUrl: String?
    var nextdnsProfileId: String?
    var bootstrapIps: [String]
    var queriesTotal: Int
    var cacheHits: Int
    var cacheMisses: Int
    var cacheSize: Int
    var cacheCapacity: Int
    var upstreamErrors: Int
}

struct DohUpdateRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var provider: DohProvider
    var customUrl: String?
    var nextdnsProfileId: String?
}

struct InterfaceTrafficCounter: Codable, Sendable, Equatable, Identifiable {
    var id: String { interfaceName }
    var interfaceName: String
    var role: String
    var rxBytes: Int64
    var rxPackets: Int64
    var txBytes: Int64
    var rxMbps: Double
    var txMbps: Double

    enum CodingKeys: String, CodingKey {
        case role, rxBytes, rxPackets, txBytes, rxMbps, txMbps
        case interfaceName = "interface"
    }
}

struct CellularQuota: Codable, Sendable, Equatable {
    var dailyUsedBytes: Int64
    var dailyLimitBytes: Int64?
    var monthlyUsedBytes: Int64
    var monthlyLimitBytes: Int64?
    var billingDay: Int
    var enforceCap: Bool? = nil
    var capEnforcedActive: Bool? = nil
}

struct TrafficQuotaUpdateRequest: Codable, Sendable, Equatable {
    var dailyLimitBytes: Int64? = nil
    var monthlyLimitBytes: Int64? = nil
    var billingDay: Int? = nil
    var enforceCap: Bool? = nil
}

enum TrafficResetScope: String, Codable, CaseIterable, Sendable, Equatable, Identifiable {
    case daily
    case monthly
    case all

    var id: String { rawValue }

    var displayLabel: String {
        switch self {
        case .daily: "Daily"
        case .monthly: "Monthly"
        case .all: "All"
        }
    }
}

struct TrafficResetRequest: Codable, Sendable, Equatable {
    var scope: TrafficResetScope
}

struct TrafficSummary: Codable, Sendable, Equatable {
    var interfaces: [InterfaceTrafficCounter]
    var cellularQuota: CellularQuota
}
