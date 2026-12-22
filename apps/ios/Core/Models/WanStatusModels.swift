import Foundation

// MARK: - WAN Status & Policy Models

struct WanSourceStatus: Codable, Sendable, Equatable {
    var source: WanSource
    var iface: String?
    var health: WanHealth
    var enabled: Bool
    var linkUp: Bool
    var ip: String?
    var dnsCount: Int
    var hasHttpProxy: Bool
    var consecutiveFails: Int
    var lastProbeAt: Date?
    var probeRttMs: Int?
    var rollingRttMs: Int? = nil
    var probeLossPct: Double? = nil
    var qualityDegraded: Bool? = nil
}

struct WanSources: Codable, Sendable, Equatable {
    var ethernet: WanSourceStatus
    var wifi: WanSourceStatus
    var cellular: WanSourceStatus

    subscript(_ source: WanSource) -> WanSourceStatus {
        switch source {
        case .ethernet: ethernet
        case .wifi: wifi
        case .cellular: cellular
        default: cellular
        }
    }
}

enum DefaultEthernetIpConfig: DefaultValueProvider { static var defaultValue: EthernetIpConfig { .defaultConfig } }
enum DefaultWanProbeConfig: DefaultValueProvider { static var defaultValue: WanProbeConfig { .defaultConfig } }
enum DefaultProbeTargets: DefaultValueProvider { static var defaultValue: [String] { WanProbeConfig.defaultTargets } }
enum DefaultProbeIntervalS: DefaultValueProvider { static var defaultValue: Int { 15 } }
enum DefaultProbeTimeoutMs: DefaultValueProvider { static var defaultValue: Int { 3000 } }
enum DefaultProbeFailThreshold: DefaultValueProvider { static var defaultValue: Int { 3 } }
enum DefaultProbeRecoverThreshold: DefaultValueProvider { static var defaultValue: Int { 2 } }
enum DefaultProbeMaxRttMs: DefaultValueProvider { static var defaultValue: Int { 300 } }
enum DefaultProbeMaxLossPct: DefaultValueProvider { static var defaultValue: Int { 15 } }

struct WifiWanStatus: Codable, Sendable, Equatable {
    var radioEnabled: Bool
    var connectedSsid: String?
    var band: WifiBand?
    var freqMhz: Int?
    var rssiDbm: Int?
    var linkSpeedMbps: Int?
    var score: Int?
    var concurrency: WifiConcurrencyMode
    var apChannel: Int?
    var apDrifted: Bool
    var macClone: String? = nil
}

struct EthernetWanStatus: Codable, Sendable, Equatable {
    var usbRole: UsbRole
    var role: EthernetRole
    var carrier: Bool
    var speedMbps: Int?
    var duplex: String?
    var rndisUp: Bool
    var quietAp: Bool
    @CodableDefault<DefaultEthernetIpConfig> var ipConfig: EthernetIpConfig = .defaultConfig
    var macClone: String? = nil
}

struct CaptivePortalStatus: Codable, Sendable, Equatable {
    var state: CaptivePortalPhase
    var assistRemainingS: Int
    var portalUrl: String?
}

struct WanProbeConfig: Codable, Sendable, Equatable {
    static let defaultTargets = ["1.1.1.1:443", "9.9.9.9:443"]
    static let defaultConfig = WanProbeConfig()

    @CodableDefault<DefaultProbeTargets> var targets: [String] = WanProbeConfig.defaultTargets
    @CodableDefault<DefaultProbeIntervalS> var intervalS: Int = 15
    @CodableDefault<DefaultProbeTimeoutMs> var timeoutMs: Int = 3000
    @CodableDefault<DefaultProbeFailThreshold> var failThreshold: Int = 3
    @CodableDefault<DefaultProbeRecoverThreshold> var recoverThreshold: Int = 2
    @CodableDefault<DefaultProbeMaxRttMs> var maxRttMs: Int = 300
    @CodableDefault<DefaultProbeMaxLossPct> var maxLossPct: Int = 15
    @CodableDefault<DefaultTrue> var qualityDegradeEnabled: Bool = true

    static func parseTargets(_ raw: String) -> [String] {
        raw.split(whereSeparator: { $0 == "," || $0.isWhitespace })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    static func isValidIpv4Port(_ raw: String) -> Bool {
        let parts = raw.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 2 else { return false }
        let octets = parts[0].split(separator: ".", omittingEmptySubsequences: false)
        guard octets.count == 4 else { return false }
        for octet in octets {
            guard !octet.isEmpty, octet.count <= 3, octet.allSatisfy(\.isASCII), octet.allSatisfy(\.isNumber) else {
                return false
            }
            if octet.count > 1 && octet.first == "0" { return false }
            guard let value = Int(octet), (0...255).contains(value) else { return false }
        }
        let portStr = parts[1]
        guard !portStr.isEmpty, portStr.count <= 5, portStr.allSatisfy(\.isASCII), portStr.allSatisfy(\.isNumber) else {
            return false
        }
        if portStr.count > 1 && portStr.first == "0" { return false }
        guard let port = Int(portStr), (1...65535).contains(port) else { return false }
        return true
    }

    func validationError() -> String? {
        guard (1...5).contains(targets.count) else {
            return "Enter 1 to 5 IPv4 probe targets (ip:port)."
        }
        if let bad = targets.first(where: { !Self.isValidIpv4Port($0) }) {
            return "Invalid probe target \"\(bad)\". Use IPv4 ip:port."
        }
        guard (5...300).contains(intervalS) else { return "Interval must be 5 to 300 seconds." }
        guard (500...10_000).contains(timeoutMs) else { return "Timeout must be 500 to 10000 ms." }
        guard (1...10).contains(failThreshold) else { return "Fail threshold must be 1 to 10." }
        guard (1...10).contains(recoverThreshold) else { return "Recover threshold must be 1 to 10." }
        guard (50...5_000).contains(maxRttMs) else { return "Max RTT must be 50 to 5000 ms." }
        guard (1...100).contains(maxLossPct) else { return "Max loss must be 1 to 100%." }
        return nil
    }
}

struct WanStatus: Codable, Sendable, Equatable {
    var mode: WanMode
    var priority: [WanSource]
    var activeWan: WanActiveSource
    var activeIface: String?
    var failoverActive: Bool
    var autoJoinSavedWifi: Bool
    var sources: WanSources
    var wifi: WifiWanStatus
    var ethernet: EthernetWanStatus
    var captivePortal: CaptivePortalStatus
    @CodableDefault<DefaultWanProbeConfig> var probe: WanProbeConfig = .defaultConfig
    var updatedAt: Date
}

struct WanPolicyUpdateRequest: Codable, Sendable, Equatable {
    var mode: WanMode
    var priority: [WanSource]
    var autoJoinSavedWifi: Bool? = nil
    var probe: WanProbeConfig? = nil
}

// MARK: - Wi-Fi Repeater & Saved Profile Models

struct WifiScanNetwork: Codable, Sendable, Equatable, Identifiable {
    var ssid: String
    var bssidMasked: String
    var band: WifiBand
    var freqMhz: Int
    var rssiDbm: Int
    var security: WifiSecurity
    var saved: Bool
    var dbdcPreferred: Bool

    var id: String { "\(ssid)|\(bssidMasked)|\(freqMhz)" }
}

struct WifiWanScanResponse: Codable, Sendable, Equatable {
    var radioEnabled: Bool
    var scannedAt: Date?
    var stale: Bool
    var networks: [WifiScanNetwork]
}

struct WifiWanProfile: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var ssid: String
    var security: WifiSecurity
    var autoJoin: Bool
    var priority: Int
    var preferOppositeBand: Bool
    var pskSaved: Bool
    @CodableDefault<DefaultFalse> var hidden: Bool = false
    @CodableDefault<DefaultFalse> var autoRandomizeMac: Bool = false
    var lastConnectedAt: Date?
}

struct WifiWanProfilesResponse: Codable, Sendable, Equatable {
    var profiles: [WifiWanProfile]
}

struct WifiWanConnectRequest: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var profileId: String? = nil
    var ssid: String? = nil
    var security: WifiSecurity? = nil
    var passphrase: String? = nil
    var saveProfile: Bool? = nil
    var preferOppositeBand: Bool? = nil
    var bssid: String? = nil
    var hidden: Bool? = nil
    var autoRandomizeMac: Bool? = nil

    var description: String {
        let pskState = passphrase == nil ? "nil" : "<redacted>"
        return "WifiWanConnectRequest(profileId: \(profileId ?? "nil"), ssid: \(ssid ?? "nil"), security: \(security?.rawValue ?? "nil"), passphrase: \(pskState), saveProfile: \(String(describing: saveProfile)), preferOppositeBand: \(String(describing: preferOppositeBand)), hidden: \(String(describing: hidden)), autoRandomizeMac: \(String(describing: autoRandomizeMac)))"
    }

    var debugDescription: String { description }
}

// MARK: - Ethernet & Captive Portal Requests

struct EthernetRoleUpdateRequest: Codable, Sendable, Equatable {
    var role: EthernetRole
    var quietAp: Bool? = nil
}

struct CaptivePortalAssistRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var ttlS: Int? = nil
}

// MARK: - SSE Event Payload

struct SseWanStateData: Decodable, Sendable, Equatable {
    var timestamp: Date
    var activeWan: WanActiveSource
    var activeIface: String?
    var mode: WanMode
    var failoverActive: Bool
    var ethernetRole: EthernetRole
    var captiveState: CaptivePortalPhase
    var assistRemainingS: Int
    var wifiRadioEnabled: Bool
    var wifiWanSsid: String?
    var wifiConcurrency: WifiConcurrencyMode
    var quietAp: Bool
}
