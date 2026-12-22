import Foundation

// MARK: - Lossless JSON Value (no Any)

enum JsonValue: Codable, Sendable, Equatable {
    case string(String), number(Double), bool(Bool), object([String: JsonValue]), array([JsonValue]), null

    init(from decoder: any Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let v = try? c.decode(Bool.self) { self = .bool(v) }
        else if let v = try? c.decode(Double.self) { self = .number(v) }
        else if let v = try? c.decode(String.self) { self = .string(v) }
        else if let v = try? c.decode([JsonValue].self) { self = .array(v) }
        else if let v = try? c.decode([String: JsonValue].self) { self = .object(v) }
        else { throw DecodingError.dataCorruptedError(in: c, debugDescription: "Unsupported JSON value") }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .null: try c.encodeNil()
        case .bool(let v): try c.encode(v)
        case .number(let v):
            // Emit exact JSON integers so backend integer config validation accepts them.
            if v.isFinite, v.rounded() == v, v >= Double(Int64.min), v < Double(Int64.max) {
                try c.encode(Int64(v))
            } else {
                try c.encode(v)
            }
        case .string(let v): try c.encode(v)
        case .array(let v): try c.encode(v)
        case .object(let v): try c.encode(v)
        }
    }
}

// MARK: - Forward-Compatible Plugin Enums (LossyString)

enum PluginCapabilityTag: Sendable {}
typealias PluginCapability = LossyString<PluginCapabilityTag>
extension LossyString where Tag == PluginCapabilityTag {
    static let uiProxy = Self(rawValue: "ui_proxy")
    static let dns = Self(rawValue: "dns")
    static let tun = Self(rawValue: "tun")
    static let vpn = Self(rawValue: "vpn")
    static let background = Self(rawValue: "background")
}

enum PluginStateTag: Sendable {}
typealias PluginState = LossyString<PluginStateTag>
extension LossyString where Tag == PluginStateTag {
    static let stopped = Self(rawValue: "stopped")
    static let starting = Self(rawValue: "starting")
    static let running = Self(rawValue: "running")
    static let stopping = Self(rawValue: "stopping")
    static let backoff = Self(rawValue: "backoff")
    static let failed = Self(rawValue: "failed")
}

enum PluginConfigFieldTypeTag: Sendable {}
typealias PluginConfigFieldType = LossyString<PluginConfigFieldTypeTag>
extension LossyString where Tag == PluginConfigFieldTypeTag {
    static let string = Self(rawValue: "string")
    static let secret = Self(rawValue: "secret")
    static let integer = Self(rawValue: "integer")
    static let boolean = Self(rawValue: "boolean")
    static let select = Self(rawValue: "select")
}

// MARK: - Plugin DTOs

struct PluginConfigField: Codable, Sendable, Equatable, Identifiable {
    var key: String
    var label: String
    var fieldType: PluginConfigFieldType
    var defaultValue: JsonValue? = nil
    @CodableDefault<DefaultFalse> var required: Bool = false
    @CodableDefault<DefaultEmptyString> var description: String = ""
    @DefaultEmpty var options: [String] = []
    var id: String { key }

    enum CodingKeys: String, CodingKey {
        case key, label, fieldType, required, description, options
        case defaultValue = "default"
    }
}

struct PluginManifest: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var version: String
    var description: String = ""
    var binary: String
    var sha256: String
    var args: [String] = []
    var capabilities: [PluginCapability] = []
    var uiPort: Int? = nil
    var dnsPort: Int? = nil
    var maxRssMb: Int? = nil
    var autostart: Bool = false
    var env: [String: String] = [:]
    var configFields: [PluginConfigField] = []
}

struct PluginRuntimeStatus: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var state: PluginState
    var pid: Int? = nil
    var rssBytes: UInt64? = nil
    var maxRssMb: Int? = nil
    var overRssLimit: Bool
    var restartCount: Int
    var backoffSecs: UInt64? = nil
    var lastExitCode: Int? = nil
    var lastError: String? = nil
    var startedAt: Date? = nil
}

struct PluginSummary: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var version: String
    var capabilities: [PluginCapability]
    var state: PluginState
    var uiEnabled: Bool
    var uiPort: Int? = nil
    var autostart: Bool
    var overRssLimit: Bool
}

struct PluginDetail: Codable, Sendable, Equatable, Identifiable {
    var manifest: PluginManifest
    var status: PluginRuntimeStatus
    var id: String { manifest.id }
}

struct PluginConfigEntry: Codable, Sendable, Equatable, Identifiable {
    var key: String
    var label: String
    var fieldType: PluginConfigFieldType
    var required: Bool
    var description: String
    var options: [String]
    var value: JsonValue? = nil
    var isSet: Bool
    var id: String { key }
}

struct PluginConfigView: Codable, Sendable, Equatable {
    var pluginId: String
    var entries: [PluginConfigEntry]
    var values: [String: JsonValue]
    var secretPresent: [String: Bool]
}

struct PluginsListResponse: Codable, Sendable, Equatable {
    var plugins: [PluginDetail]
    var totalRssBytes: UInt64
}

struct PluginInstallRequest: Codable, Sendable, Equatable { var manifestToml: String }
struct PluginLogsResponse: Codable, Sendable, Equatable { var id: String; var lines: [String] }
struct PluginConfigUpdateRequest: Codable, Sendable, Equatable { var values: [String: JsonValue] }

// MARK: - VPN, Routing, DNS Coordinator & Diagnostics DTOs

struct VpnStatus: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var kind: String
    var running: Bool
    var connected: Bool
    var tunnelIface: String
    var bypassPref: Int
    var bypassFwmark: String
    var endpoint: String? = nil
    var lastError: String? = nil
}

struct BypassOwnerInfo: Codable, Sendable, Equatable, Identifiable {
    var owner: String
    var pref: Int
    var fwmark: String
    var tunnelIface: String? = nil
    var id: String { "\(owner):\(pref)" }
}

struct ClientRouteEntry: Codable, Sendable, Equatable, Identifiable {
    var ip: String
    var table: String
    var pref: Int
    var id: String { ip }
}

struct NetPlaneSnapshot: Codable, Sendable, Equatable {
    var ipv4WanTable: String? = nil
    var ipv6WanTable: String? = nil
    var offloadDisabled: Bool
    var offloadOwners: [String]
    var v6LeakOwners: [String]
    var lanInterfaces: [String]
    var registeredVpns: [BypassOwnerInfo]
    var clientRoutes: [ClientRouteEntry]
    var chainCounters: [String]
}

enum DnsOwner: Codable, Sendable, Equatable {
    case stock, doh(port: Int), vpnDns(backend: String, port: Int), plugin(id: String, port: Int), unknown(String)
    enum CodingKeys: String, CodingKey { case kind, port, backend, id }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "stock": self = .stock
        case "doh": self = .doh(port: try c.decode(Int.self, forKey: .port))
        case "vpn_dns": self = .vpnDns(backend: try c.decode(String.self, forKey: .backend), port: try c.decode(Int.self, forKey: .port))
        case "plugin": self = .plugin(id: try c.decode(String.self, forKey: .id), port: try c.decode(Int.self, forKey: .port))
        default: self = .unknown(kind)
        }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .stock: try c.encode("stock", forKey: .kind)
        case .doh(let port): try c.encode("doh", forKey: .kind); try c.encode(port, forKey: .port)
        case .vpnDns(let backend, let port):
            try c.encode("vpn_dns", forKey: .kind); try c.encode(backend, forKey: .backend); try c.encode(port, forKey: .port)
        case .plugin(let id, let port):
            try c.encode("plugin", forKey: .kind); try c.encode(id, forKey: .id); try c.encode(port, forKey: .port)
        case .unknown(let kind): try c.encode(kind, forKey: .kind)
        }
    }
}

struct DnsCoordSnapshot: Codable, Sendable, Equatable {
    var desiredOwner: DnsOwner
    var effectiveOwner: DnsOwner
    var captiveBypass: Bool
    var lanInterfaces: [String]
}

struct CommandAuditEntryDto: Codable, Sendable, Equatable {
    var timestamp: Date
    var tool: String
    var argsRedacted: String
    var exitCode: Int? = nil
    var durationMs: UInt64
}

struct NetDiagnosticsResponse: Codable, Sendable, Equatable {
    var netPlane: NetPlaneSnapshot
    var dns: DnsCoordSnapshot
    var recentCommands: [CommandAuditEntryDto]
    var plugins: [PluginSummary]
    var timestamp: Date
}

struct VpnListResponse: Codable, Sendable, Equatable {
    var backends: [VpnStatus]
    var clientRoutes: [ClientRouteEntry]
    var killSwitch: Bool? = nil
    var clientPolicies: [ClientVpnPolicyEntry]? = nil
}

struct WireGuardConfigStatus: Codable, Sendable, Equatable {
    var enabled: Bool
    var autoStart: Bool
    var endpoint: String
    var interfaceAddress: String
    var peerPublicKey: String
    var allowedIps: [String]
    var mtu: Int? = nil
    var persistentKeepalive: Int? = nil
    var privateKeyConfigured: Bool
    var presharedKeyConfigured: Bool
    var status: VpnStatus
    var killSwitch: Bool? = nil
    var activeProfileId: String? = nil
}

struct WireGuardUpdateRequest: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var endpoint: String
    var interfaceAddress: String
    var peerPublicKey: String
    var privateKey: String? = nil
    var presharedKey: String? = nil
    var allowedIps: [String]
    var mtu: Int? = nil
    var persistentKeepalive: Int? = nil
    var enabled: Bool
    var autoStart: Bool
    var killSwitch: Bool? = nil

    var description: String {
        "WireGuardUpdateRequest(endpoint: \(endpoint), interfaceAddress: \(interfaceAddress), peerPublicKey: \(peerPublicKey), privateKey: \(privateKey == nil ? "nil" : "<redacted>"), presharedKey: \(presharedKey == nil ? "nil" : "<redacted>"), allowedIps: \(allowedIps), mtu: \(String(describing: mtu)), persistentKeepalive: \(String(describing: persistentKeepalive)), enabled: \(enabled), autoStart: \(autoStart), killSwitch: \(String(describing: killSwitch)))"
    }
    var debugDescription: String { description }
}

struct ClientRouteRequest: Codable, Sendable, Equatable { var ip: String; var table: String }
