import Foundation

// MARK: - Data-Plane, Tuner, BPF Offload, HTB QoS & TTL/HL Models

struct BpfOffloadStatus: Codable, Sendable, Equatable {
    var activeFilters: [String]
    var settingDisabled: Bool
    var effectivelyBypassed: Bool
    var bypassOwners: [String]
}

struct TunerStatus: Codable, Sendable, Equatable {
    var applied: Bool
    var tcpCongestion: String
    var ipv6TcpmssClamped: Bool
    var rpsIfaces: [String]
    var irqDistributed: Bool
    var tailscaleGomemlimit: String
    var tailscaleGogc: Int
    var lastAppliedAt: Date? = nil
    var warnings: [String]
}

struct QosClientCap: Codable, Sendable, Equatable, Identifiable {
    var clientId: String
    var ip: String? = nil
    var mac: String? = nil
    var downloadMbps: Int? = nil
    var uploadMbps: Int? = nil

    var id: String { clientId }
}

struct QosConfig: Codable, Sendable, Equatable {
    var enabled: Bool
    var uploadMbps: Int
    var downloadMbps: Int
    var wanIface: String? = nil
    var clientCaps: [QosClientCap]
}

struct TtlConfig: Codable, Sendable, Equatable {
    var enabled: Bool
    var ipv4Ttl: Int
    var ipv6Hl: Int
}

struct DataplaneStatus: Codable, Sendable, Equatable {
    var tuner: TunerStatus
    var bpfOffload: BpfOffloadStatus
    var qos: QosConfig
    var ttl: TtlConfig
}

struct DataplaneUpdateRequest: Codable, Sendable, Equatable {
    var reapplyTuner: Bool? = nil
    var qos: QosConfig? = nil
    var ttl: TtlConfig? = nil
}

// MARK: - Wi-Fi Auto Channel Selection (ACS) Models

struct WifiAcsChannelScore: Codable, Sendable, Equatable, Identifiable {
    var channel: Int
    var freqMhz: Int
    var band: String
    var bssCount: Int
    var maxRssiDbm: Int? = nil
    var score: Int

    var id: String { "\(band)-\(channel)-\(freqMhz)" }
}

struct WifiAcsRequest: Codable, Sendable, Equatable {
    var apply: Bool? = nil
    var band: SoftApBand? = nil
    var force: Bool? = nil
}

struct WifiAcsResponse: Codable, Sendable, Equatable {
    var suppressed: Bool
    var suppressionReason: String? = nil
    var currentChannel: Int? = nil
    var recommendedChannel: Int? = nil
    var recommendedFreqMhz: Int? = nil
    var switched: Bool
    var scannedAt: Date
    var candidates: [WifiAcsChannelScore]
}

// MARK: - DNS Ad-Blocker & Local .lan DNS Models

struct AdblockStatus: Codable, Sendable, Equatable {
    var enabled: Bool
    var localLanDns: Bool
    var blocklistEntries: Int
    var estimatedRssBytes: Int
    var maxRssBytes: Int
    var queriesBlocked: Int
    var customDeny: [String]
    var customAllow: [String]
    var lastUpdatedAt: Date? = nil
}

struct AdblockUpdateRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var localLanDns: Bool? = nil
    var customDeny: [String]? = nil
    var customAllow: [String]? = nil
    var blocklistDomains: [String]? = nil
}

// MARK: - Multi-Profile WireGuard, Kill Switch & Per-Client VPN Policy Models

struct WireGuardProfileSummary: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var active: Bool
    var endpoint: String
    var interfaceAddress: String
    var peerPublicKey: String
    var allowedIps: [String]
    var dns: [String]
    var mtu: Int
    var persistentKeepalive: Int? = nil
    var privateKeyConfigured: Bool
    var presharedKeyConfigured: Bool
}

struct WireGuardProfilesResponse: Codable, Sendable, Equatable {
    var activeProfileId: String? = nil
    var killSwitch: Bool
    var profiles: [WireGuardProfileSummary]
}

struct WireGuardProfileUpsertRequest: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var id: String? = nil
    var name: String
    var endpoint: String
    var interfaceAddress: String
    var peerPublicKey: String
    var privateKey: String? = nil
    var presharedKey: String? = nil
    var allowedIps: [String]
    var dns: [String] = []
    var mtu: Int? = nil
    var persistentKeepalive: Int? = nil
    var activate: Bool? = nil

    var description: String {
        "WireGuardProfileUpsertRequest(id: \(String(describing: id)), name: \(name), endpoint: \(endpoint), interfaceAddress: \(interfaceAddress), peerPublicKey: \(peerPublicKey), privateKey: \(privateKey == nil ? "nil" : "<redacted>"), presharedKey: \(presharedKey == nil ? "nil" : "<redacted>"), allowedIps: \(allowedIps), dns: \(dns), mtu: \(String(describing: mtu)), persistentKeepalive: \(String(describing: persistentKeepalive)), activate: \(String(describing: activate)))"
    }
    var debugDescription: String { description }
}

struct WireGuardImportConfRequest: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var id: String? = nil
    var name: String? = nil
    var conf: String
    var activate: Bool? = nil

    var description: String {
        "WireGuardImportConfRequest(id: \(String(describing: id)), name: \(String(describing: name)), conf: <redacted>, activate: \(String(describing: activate)))"
    }
    var debugDescription: String { description }
}

enum VpnPolicyTargetTag: Sendable {}
typealias VpnPolicyTarget = LossyString<VpnPolicyTargetTag>
extension LossyString where Tag == VpnPolicyTargetTag {
    static let defaultPolicy = Self(rawValue: "default")
    static let wireguard = Self(rawValue: "wireguard")
    static let tailscale = Self(rawValue: "tailscale")
    static let direct = Self(rawValue: "direct")

    static let allKnown: [Self] = [.defaultPolicy, .wireguard, .tailscale, .direct]

    var displayLabel: String {
        switch self {
        case .defaultPolicy: "Default"
        case .wireguard: "WireGuard"
        case .tailscale: "Tailscale"
        case .direct: "Direct"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var shortDescription: String {
        switch self {
        case .defaultPolicy: "Follows the router's default WAN or active VPN routing."
        case .wireguard: "Forces this client's internet traffic through the WireGuard tunnel."
        case .tailscale: "Routes this client through the Tailscale exit node when active."
        case .direct: "Bypasses VPN tunnels and sends traffic directly over WAN."
        default: "Custom VPN routing policy."
        }
    }
}

struct ClientVpnPolicyEntry: Codable, Sendable, Equatable, Identifiable {
    var clientId: String
    var mac: String? = nil
    var ip: String? = nil
    var policy: VpnPolicyTarget
    var table: String? = nil
    var pref: Int? = nil

    var id: String { clientId }
}

struct ClientVpnPolicyRequest: Codable, Sendable, Equatable {
    var clientId: String? = nil
    var mac: String? = nil
    var ip: String? = nil
    var policy: VpnPolicyTarget
}

struct VpnKillSwitchRequest: Codable, Sendable, Equatable {
    var enabled: Bool
}
