import Foundation
import Security

protocol TokenStoring: Sendable {
    func saveToken(_ token: String, account: String) async throws
    func loadToken(account: String) async throws -> String?
    func deleteToken(account: String) async throws
    func saveEndpoint(_ url: URL) async throws
    func loadEndpoint() async throws -> URL?
}

enum KeychainError: Error, Sendable, Equatable {
    case unexpectedStatus(OSStatus)
    case invalidData
    case invalidPairingPayload
    case insecureEndpoint(String)
}

struct PairingPayload: Sendable, Equatable {
    var endpoint: URL
    var token: String

    static func parse(_ raw: String, defaultEndpoint: URL = EndpointPolicy.wifiURL) throws -> PairingPayload {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("{"), let data = trimmed.data(using: .utf8) {
            struct JsonPairing: Decodable { var url: String?; var endpoint: String?; var host: String?; var token: String? }
            if let d = try? JSONDecoder().decode(JsonPairing.self, from: data), let token = d.token, !token.isEmpty {
                return PairingPayload(endpoint: try resolveEndpoint(rawURL: d.url ?? d.endpoint, rawHost: d.host, defaultEndpoint: defaultEndpoint), token: token)
            }
        }
        if let comps = URLComponents(string: trimmed),
           comps.scheme?.lowercased() == "openlinklan",
           comps.host?.lowercased() == "pair",
           let items = comps.queryItems,
           let token = items.first(where: { $0.name == "token" })?.value, !token.isEmpty {
            let rawURL = items.first(where: { $0.name == "url" || $0.name == "endpoint" })?.value
            let rawHost = items.first(where: { $0.name == "host" })?.value
            return PairingPayload(endpoint: try resolveEndpoint(rawURL: rawURL, rawHost: rawHost, defaultEndpoint: defaultEndpoint), token: token)
        }
        throw KeychainError.invalidPairingPayload
    }

    private static func resolveEndpoint(rawURL: String?, rawHost: String?, defaultEndpoint: URL) throws -> URL {
        let candidate: URL
        if let s = rawURL?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty {
            guard let url = URL(string: s) else { throw KeychainError.invalidPairingPayload }
            candidate = url
        } else if let h = rawHost?.trimmingCharacters(in: .whitespacesAndNewlines), !h.isEmpty {
            let str: String
            if h.contains("://") {
                str = h
            } else {
                let hostOnly = h.split(separator: ":").first.map { String($0).lowercased() } ?? ""
                let isLocal = EndpointPolicy.isRouterLocalHost(hostOnly)
                    || ["127.0.0.1", "localhost"].contains(hostOnly)
                str = isLocal ? (h.contains(":") ? "http://\(h)" : "http://\(h):9090") : "https://\(h)"
            }
            guard let url = URL(string: str) else { throw KeychainError.invalidPairingPayload }
            candidate = url
        } else {
            candidate = defaultEndpoint
        }
        try EndpointPolicy.validate(url: candidate)
        return candidate
    }
}

actor KeychainTokenStore: TokenStoring {
    static let defaultAccount = "active_bearer_token"
    private static let endpointAccount = "active_endpoint_url"
    private let service: String

    init(service: String = "com.openlinklan.ios.auth") { self.service = service }

    func saveToken(_ token: String, account: String = KeychainTokenStore.defaultAccount) throws {
        guard let data = token.data(using: .utf8) else { throw KeychainError.invalidData }
        try upsert(data: data, account: account)
    }

    func loadToken(account: String = KeychainTokenStore.defaultAccount) throws -> String? {
        guard let data = try read(account: account) else { return nil }
        guard let value = String(data: data, encoding: .utf8) else { throw KeychainError.invalidData }
        return value
    }

    func deleteToken(account: String = KeychainTokenStore.defaultAccount) throws {
        let status = SecItemDelete(baseQuery(account) as CFDictionary)
        if status != errSecSuccess && status != errSecItemNotFound { throw KeychainError.unexpectedStatus(status) }
    }

    func saveEndpoint(_ url: URL) throws {
        try EndpointPolicy.validate(url: url)
        guard let data = url.absoluteString.data(using: .utf8) else { throw KeychainError.invalidData }
        try upsert(data: data, account: Self.endpointAccount)
    }

    func loadEndpoint() throws -> URL? {
        guard let data = try read(account: Self.endpointAccount), let raw = String(data: data, encoding: .utf8) else { return nil }
        return URL(string: raw)
    }

    private func baseQuery(_ account: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
    }

    private func upsert(data: Data, account: String) throws {
        let base = baseQuery(account)
        let attrs: [String: Any] = [kSecValueData as String: data, kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        let status = SecItemUpdate(base as CFDictionary, attrs as CFDictionary)
        if status == errSecSuccess { return }
        guard status == errSecItemNotFound else { throw KeychainError.unexpectedStatus(status) }
        var add = base
        attrs.forEach { add[$0.key] = $0.value }
        let addStatus = SecItemAdd(add as CFDictionary, nil)
        guard addStatus == errSecSuccess else { throw KeychainError.unexpectedStatus(addStatus) }
    }

    private func read(account: String) throws -> Data? {
        var query = baseQuery(account)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw KeychainError.unexpectedStatus(status) }
        guard let data = result as? Data else { throw KeychainError.invalidData }
        return data
    }
}

actor InMemoryTokenStore: TokenStoring {
    private var tokens: [String: String] = [:]
    private var endpoint: URL?

    init(initialToken: String? = nil, initialEndpoint: URL? = nil) {
        if let initialToken { tokens[KeychainTokenStore.defaultAccount] = initialToken }
        endpoint = initialEndpoint
    }

    func saveToken(_ token: String, account: String = KeychainTokenStore.defaultAccount) async throws { tokens[account] = token }
    func loadToken(account: String = KeychainTokenStore.defaultAccount) async throws -> String? { tokens[account] }
    func deleteToken(account: String = KeychainTokenStore.defaultAccount) async throws { tokens.removeValue(forKey: account) }
    func saveEndpoint(_ url: URL) async throws { try EndpointPolicy.validate(url: url); endpoint = url }
    func loadEndpoint() async throws -> URL? { endpoint }
}
