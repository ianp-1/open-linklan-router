import Foundation

// MARK: - Lossy WAN Enums (contract-aligned, forward-compatible)

enum WanModeTag: Sendable {}
typealias WanMode = LossyString<WanModeTag>
extension LossyString where Tag == WanModeTag {
    static let autoFailover = Self(rawValue: "auto_failover")
    static let cellularOnly = Self(rawValue: "cellular_only")
    static let wifiOnly = Self(rawValue: "wifi_only")
    static let ethernetOnly = Self(rawValue: "ethernet_only")

    static let allKnown: [Self] = [.autoFailover, .cellularOnly, .wifiOnly, .ethernetOnly]

    var displayLabel: String {
        switch self {
        case .autoFailover: "Auto Failover"
        case .cellularOnly: "Cellular Only"
        case .wifiOnly: "Wi-Fi Only"
        case .ethernetOnly: "Ethernet Only"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var shortDescription: String {
        switch self {
        case .autoFailover: "Uses highest-priority healthy uplink and keeps idle Wi-Fi asleep."
        case .cellularOnly: "Pins internet traffic to cellular and stops repeater scanning."
        case .wifiOnly: "Routes exclusively through Wi-Fi repeater (wlan0)."
        case .ethernetOnly: "Requires eth0 in WAN In role with no automatic fallback."
        default: "Custom WAN policy mode."
        }
    }
}

enum WanSourceTag: Sendable {}
typealias WanSource = LossyString<WanSourceTag>
extension LossyString where Tag == WanSourceTag {
    static let ethernet = Self(rawValue: "ethernet")
    static let wifi = Self(rawValue: "wifi")
    static let cellular = Self(rawValue: "cellular")

    static let allKnown: [Self] = [.ethernet, .wifi, .cellular]

    var displayLabel: String {
        switch self {
        case .ethernet: "USB-C Ethernet"
        case .wifi: "Wi-Fi Repeater"
        case .cellular: "Cellular"
        default: rawValue.capitalized
        }
    }

    var shortLabel: String {
        switch self {
        case .ethernet: "Ethernet"
        case .wifi: "Wi-Fi"
        case .cellular: "Cellular"
        default: rawValue.capitalized
        }
    }

    var symbolName: String {
        switch self {
        case .ethernet: "cable.connector"
        case .wifi: "wifi"
        case .cellular: "antenna.radiowaves.left.and.right"
        default: "network"
        }
    }
}

enum WanActiveSourceTag: Sendable {}
typealias WanActiveSource = LossyString<WanActiveSourceTag>
extension LossyString where Tag == WanActiveSourceTag {
    static let ethernet = Self(rawValue: "ethernet")
    static let wifi = Self(rawValue: "wifi")
    static let cellular = Self(rawValue: "cellular")
    static let none = Self(rawValue: "none")

    var displayLabel: String {
        switch self {
        case .ethernet: "Ethernet"
        case .wifi: "Wi-Fi"
        case .cellular: "Cellular"
        case .none: "None"
        default: rawValue.capitalized
        }
    }

    var badgeLabel: String {
        switch self {
        case .ethernet: "ETH"
        case .wifi: "Wi-Fi"
        case .cellular: "Cell"
        case .none: "None"
        default: rawValue.uppercased()
        }
    }

    var fullLabel: String {
        switch self {
        case .ethernet: "USB-C Ethernet"
        case .wifi: "Wi-Fi Repeater"
        case .cellular: "Cellular"
        case .none: "No Active WAN"
        default: rawValue.capitalized
        }
    }

    var symbolName: String {
        switch self {
        case .ethernet: "cable.connector"
        case .wifi: "wifi"
        case .cellular: "antenna.radiowaves.left.and.right"
        case .none: "wifi.slash"
        default: "network"
        }
    }

    static func from(source: WanSource?) -> Self {
        guard let source else { return .none }
        switch source {
        case .ethernet: return .ethernet
        case .wifi: return .wifi
        case .cellular: return .cellular
        default: return .unknown(source.rawValue)
        }
    }
}

enum WanHealthTag: Sendable {}
typealias WanHealth = LossyString<WanHealthTag>
extension LossyString where Tag == WanHealthTag {
    static let unknown = Self(rawValue: "unknown")
    static let disabled = Self(rawValue: "disabled")
    static let linkDown = Self(rawValue: "link_down")
    static let noInternet = Self(rawValue: "no_internet")
    static let captivePortal = Self(rawValue: "captive_portal")
    static let healthy = Self(rawValue: "healthy")

    var displayLabel: String {
        switch self {
        case .healthy: "Healthy"
        case .captivePortal: "Captive Portal"
        case .noInternet: "No Internet"
        case .linkDown: "Link Down"
        case .disabled: "Disabled"
        case .unknown: "Checking"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

enum EthernetRoleTag: Sendable {}
typealias EthernetRole = LossyString<EthernetRoleTag>
extension LossyString where Tag == EthernetRoleTag {
    static let wan = Self(rawValue: "wan")
    static let lanTether = Self(rawValue: "lan_tether")

    static let allKnown: [Self] = [.wan, .lanTether]

    var displayLabel: String {
        switch self {
        case .wan: "WAN In"
        case .lanTether: "LAN Out"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

enum EthernetIpModeTag: Sendable {}
typealias EthernetIpMode = LossyString<EthernetIpModeTag>
extension LossyString where Tag == EthernetIpModeTag {
    static let dhcp = Self(rawValue: "dhcp")
    static let staticIp = Self(rawValue: "static")

    static let allKnown: [Self] = [.dhcp, .staticIp]

    var displayLabel: String {
        switch self {
        case .dhcp: "DHCP"
        case .staticIp: "Static"
        default: rawValue.uppercased()
        }
    }
}

enum WanMacSourceTag: Sendable {}
typealias WanMacSource = LossyString<WanMacSourceTag>
extension LossyString where Tag == WanMacSourceTag {
    static let wifi = Self(rawValue: "wifi")
    static let ethernet = Self(rawValue: "ethernet")
}

enum DefaultEthernetIpMode: DefaultValueProvider { static var defaultValue: EthernetIpMode { .dhcp } }

struct EthernetIpConfig: Codable, Sendable, Equatable {
    static let defaultConfig = EthernetIpConfig()

    @CodableDefault<DefaultEthernetIpMode> var mode: EthernetIpMode = .dhcp
    var ipv4Cidr: String? = nil
    var gateway: String? = nil
    @DefaultEmpty var dnsServers: [String] = []
    var domains: String? = nil

    static func parseDnsServers(_ raw: String) -> [String] {
        raw.split(whereSeparator: { $0 == "," || $0.isWhitespace })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    static func parseUnicastIpv4(_ raw: String) -> UInt32? {
        let parts = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4 else { return nil }
        var octets: [UInt32] = []
        for part in parts {
            guard !part.isEmpty, part.count <= 3, part.allSatisfy(\.isASCII), part.allSatisfy(\.isNumber) else {
                return nil
            }
            if part.count > 1 && part.first == "0" { return nil }
            guard let v = UInt32(part), v <= 255 else { return nil }
            octets.append(v)
        }
        let (a, b, c, d) = (octets[0], octets[1], octets[2], octets[3])
        if a == 0 || a == 127 || (224...239).contains(a) { return nil }
        if a == 255 && b == 255 && c == 255 && d == 255 { return nil }
        return (a << 24) | (b << 16) | (c << 8) | d
    }
}

struct WanValidationError: LocalizedError, Sendable, Equatable {
    let message: String
    var errorDescription: String? { message }
}

extension EthernetIpConfig {
    func normalized() -> Result<EthernetIpConfig, WanValidationError> {
        if mode == .dhcp { return .success(.defaultConfig) }
        guard mode == .staticIp else { return .failure(WanValidationError(message: "IPv4 mode must be DHCP or Static.")) }
        let cidr = ipv4Cidr?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let parts = cidr.split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 2,
              let ipVal = Self.parseUnicastIpv4(String(parts[0])),
              let prefix = Int(parts[1]),
              (1...30).contains(prefix) else {
            return .failure(WanValidationError(message: "Enter a valid unicast IPv4 CIDR (prefix 1-30), e.g. 192.168.10.2/24."))
        }
        let mask: UInt32 = prefix == 0 ? 0 : (UInt32.max << UInt32(32 - prefix))
        let host = ipVal & ~mask
        if host == 0 || host == ~mask {
            return .failure(WanValidationError(message: "IPv4 address cannot be the network or broadcast address."))
        }
        let gw = gateway?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard Self.parseUnicastIpv4(gw) != nil else {
            return .failure(WanValidationError(message: "Gateway must be a valid unicast IPv4 address."))
        }
        let cleanDns = dnsServers.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        guard (1...4).contains(cleanDns.count) else {
            return .failure(WanValidationError(message: "Enter 1 to 4 IPv4 DNS servers."))
        }
        if let bad = cleanDns.first(where: { Self.parseUnicastIpv4($0) == nil }) {
            return .failure(WanValidationError(message: "Invalid DNS server \"\(bad)\". Use a unicast IPv4 address."))
        }
        let domTrim = domains?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if domTrim.count > 253 || domTrim.contains(",") || domTrim.unicodeScalars.contains(where: { $0.value < 0x20 || $0.value == 0x7f }) {
            return .failure(WanValidationError(message: "Search domains must be under 253 chars without commas."))
        }
        return .success(EthernetIpConfig(
            mode: .staticIp,
            ipv4Cidr: "\(parts[0].trimmingCharacters(in: .whitespaces))/\(prefix)",
            gateway: gw,
            dnsServers: cleanDns,
            domains: domTrim.isEmpty ? nil : domTrim
        ))
    }

    func validationError() -> String? {
        if case .failure(let err) = normalized() { return err.message }
        return nil
    }
}

struct WanMacUpdateRequest: Codable, Sendable, Equatable {
    var source: WanMacSource
    var mac: String?
}

enum WanMacValidator {
    static func normalizeUnicast(_ raw: String) -> Result<String, WanValidationError> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasColon = trimmed.contains(":")
        let hasDash = trimmed.contains("-")
        guard hasColon != hasDash else {
            return .failure(WanValidationError(message: "Use 6 hex octets separated by ':' or '-'."))
        }
        let sep: Character = hasColon ? ":" : "-"
        let parts = trimmed.split(separator: sep, omittingEmptySubsequences: false)
        guard parts.count == 6,
              parts.allSatisfy({ $0.count == 2 && $0.allSatisfy(\.isASCII) && $0.allSatisfy(\.isHexDigit) }) else {
            return .failure(WanValidationError(message: "MAC address must contain 6 two-digit hex octets."))
        }
        let norm = parts.map { $0.lowercased() }.joined(separator: ":")
        if norm == "00:00:00:00:00:00" { return .failure(WanValidationError(message: "MAC address cannot be all zeros.")) }
        if norm == "ff:ff:ff:ff:ff:ff" { return .failure(WanValidationError(message: "MAC address cannot be broadcast.")) }
        guard let first = UInt8(parts[0], radix: 16), (first & 1) == 0 else {
            return .failure(WanValidationError(message: "MAC address must be unicast (even first octet)."))
        }
        return .success(norm)
    }
}

enum UsbRoleTag: Sendable {}
typealias UsbRole = LossyString<UsbRoleTag>
extension LossyString where Tag == UsbRoleTag {
    static let ufp = Self(rawValue: "ufp")
    static let dfp = Self(rawValue: "dfp")
    static let none = Self(rawValue: "none")

    var displayLabel: String {
        switch self {
        case .ufp: "UFP (Device)"
        case .dfp: "DFP (Host)"
        case .none: "Unplugged"
        default: rawValue.uppercased()
        }
    }
}

enum WifiConcurrencyModeTag: Sendable {}
typealias WifiConcurrencyMode = LossyString<WifiConcurrencyModeTag>
extension LossyString where Tag == WifiConcurrencyModeTag {
    static let idle = Self(rawValue: "idle")
    static let dbdc = Self(rawValue: "dbdc")
    static let scc = Self(rawValue: "scc")
    static let mcc = Self(rawValue: "mcc")

    var displayLabel: String {
        switch self {
        case .idle: "Idle"
        case .dbdc: "DBDC"
        case .scc: "SCC"
        case .mcc: "MCC"
        default: rawValue.uppercased()
        }
    }

    var detailLabel: String {
        switch self {
        case .dbdc: "Opposite bands (full radio)"
        case .scc: "Same channel sharing (CSA)"
        case .mcc: "Multi-channel time sharing"
        case .idle: "Repeater radio idle"
        default: "Unknown concurrency"
        }
    }
}

enum WifiBandTag: Sendable {}
typealias WifiBand = LossyString<WifiBandTag>
extension LossyString where Tag == WifiBandTag {
    static let twoFourGhz = Self(rawValue: "2.4ghz")
    static let fiveGhz = Self(rawValue: "5ghz")

    var displayLabel: String {
        switch self {
        case .twoFourGhz: "2.4 GHz"
        case .fiveGhz: "5 GHz"
        default: rawValue.uppercased()
        }
    }
}

enum WifiSecurityTag: Sendable {}
typealias WifiSecurity = LossyString<WifiSecurityTag>
extension LossyString where Tag == WifiSecurityTag {
    static let open = Self(rawValue: "open")
    static let wep = Self(rawValue: "wep")
    static let wpa2 = Self(rawValue: "wpa2")
    static let wpa3 = Self(rawValue: "wpa3")
    static let wpa2Wpa3 = Self(rawValue: "wpa2_wpa3")
    static let enterprise = Self(rawValue: "enterprise")

    static let selectableForConnect: [Self] = [.wpa2Wpa3, .wpa2, .wpa3, .open, .wep, .enterprise]

    var displayLabel: String {
        switch self {
        case .open: "Open"
        case .wep: "WEP"
        case .wpa2: "WPA2"
        case .wpa3: "WPA3"
        case .wpa2Wpa3: "WPA2/WPA3"
        case .enterprise: "Enterprise"
        default: rawValue.uppercased()
        }
    }

    var requiresPassphrase: Bool {
        self != .open
    }
}

enum CaptivePortalPhaseTag: Sendable {}
typealias CaptivePortalPhase = LossyString<CaptivePortalPhaseTag>
extension LossyString where Tag == CaptivePortalPhaseTag {
    static let clear = Self(rawValue: "clear")
    static let detected = Self(rawValue: "detected")
    static let assistActive = Self(rawValue: "assist_active")
}
