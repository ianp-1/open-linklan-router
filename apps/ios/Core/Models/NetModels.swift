import Foundation

struct PingRequest: Codable, Sendable, Equatable {
    var target: String
    var count: Int? = nil
    var timeoutS: Int? = nil
    var interfaceName: String? = nil

    enum CodingKeys: String, CodingKey {
        case target, count, timeoutS
        case interfaceName = "interface"
    }
}

struct PingResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var target: String
    var transmitted: Int
    var received: Int
    var packetLossPct: Double
    var avgRttMs: Double?
    var output: String
    var durationMs: UInt64
}

struct TracerouteRequest: Codable, Sendable, Equatable {
    var target: String
    var maxHops: Int? = nil
    var timeoutS: Int? = nil
    var interfaceName: String? = nil

    enum CodingKeys: String, CodingKey {
        case target, maxHops, timeoutS
        case interfaceName = "interface"
    }
}

struct TracerouteHop: Codable, Sendable, Equatable, Identifiable {
    var id: Int { hop }
    var hop: Int
    var address: String?
    var rttMs: Double?
    var timedOut: Bool
}

struct TracerouteResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var target: String
    var hops: [TracerouteHop]
    var output: String
    var durationMs: UInt64
}

enum DnsRecordType: String, Codable, CaseIterable, Sendable, Equatable, Identifiable {
    case a = "A"
    case aaaa = "AAAA"
    case txt = "TXT"

    var id: String { rawValue }
}

struct DnsLookupRequest: Codable, Sendable, Equatable {
    var hostname: String
    var server: String? = nil
    var recordType: DnsRecordType? = nil
}

struct DnsLookupResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var hostname: String
    var recordType: String
    var server: String
    var records: [String]
    var durationMs: UInt64
    var error: String?
}

struct NetConfig: Codable, Sendable, Equatable {
    var ipv6TetherEnabled: Bool
    var customDnsServers: [String]
}

enum PortForwardProto: String, Codable, CaseIterable, Sendable, Equatable, Identifiable {
    case tcp
    case udp
    case both

    var id: String { rawValue }

    var displayLabel: String {
        switch self {
        case .tcp: "TCP"
        case .udp: "UDP"
        case .both: "TCP + UDP"
        }
    }
}

struct PortForwardRule: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var proto: PortForwardProto
    var externalPort: Int
    var internalIp: String
    var internalPort: Int
    var enabled: Bool
}

struct UserFirewallConfig: Codable, Sendable, Equatable {
    var firewallEnabled: Bool
    var ipBlocklist: [String]
    var portForwards: [PortForwardRule]
    var dmzHost: String?
}
