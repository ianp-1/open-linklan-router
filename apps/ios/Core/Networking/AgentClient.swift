import Foundation

enum AgentClientError: Error, Sendable, Equatable {
    case unauthorized
    case insecureEndpoint(String)
    case api(statusCode: Int, error: ApiError)
    case httpStatus(Int)
    case invalidResponse
    case decodingFailed(String)
    case transport(String)
}

enum HttpMethod: String, Sendable {
    case get = "GET", post = "POST", put = "PUT", patch = "PATCH", delete = "DELETE"
}

actor AgentClient {
    struct CacheEntry {
        let storedAt: Date
        let data: Data
    }

    private var baseURL: URL
    private let session: URLSession
    private let tokenStore: any TokenStoring
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()
    private var sessionCookieHeader: String?
    var getCache: [String: CacheEntry] = [:]
    var inFlightGets: [String: (id: UInt64, generation: UInt64, task: Task<Data, Error>)] = [:]
    var activeForceGets: [String: UInt64] = [:]
    private var nextInFlightId: UInt64 = 0
    private var cacheGeneration: UInt64 = 0
    let demoMode: Bool
    let demoStore = DemoStateStore()
    private let telemetry: TelemetryClient?

    init(
        baseURL: URL = EndpointPolicy.wifiURL,
        tokenStore: any TokenStoring = KeychainTokenStore(),
        protocolClasses: [AnyClass]? = nil,
        timeoutSeconds: TimeInterval = 15,
        demoMode: Bool = false,
        telemetry: TelemetryClient? = nil
    ) {
        self.baseURL = baseURL
        self.tokenStore = tokenStore
        self.demoMode = demoMode
        self.telemetry = telemetry

        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = timeoutSeconds
        config.timeoutIntervalForResource = max(timeoutSeconds, 65)
        config.waitsForConnectivity = false
        config.httpShouldSetCookies = false
        EndpointPolicy.configureProtocolClasses(on: config, override: protocolClasses)
        self.session = URLSession(configuration: config)
    }

    func clearCache() {
        cacheGeneration &+= 1
        getCache.removeAll()
        inFlightGets.removeAll()
        activeForceGets.removeAll()
    }

    func updateBaseURL(_ newURL: URL) throws {
        try EndpointPolicy.validate(url: newURL)
        if baseURL != newURL {
            clearCache()
        }
        baseURL = newURL
    }

    func currentBaseURL() -> URL { baseURL }

    func demoGet<R: Decodable & Sendable>(
        _ path: String,
        query: [URLQueryItem] = [],
        forceRefresh: Bool = false,
        _ demo: @Sendable (DemoStateStore) async throws -> R
    ) async throws -> R {
        if demoMode { return try await demo(demoStore) }
        return try await send(path: path, method: .get, queryItems: query, forceRefresh: forceRefresh)
    }

    func demoSend<R: Decodable & Sendable>(
        _ path: String,
        _ method: HttpMethod = .post,
        query: [URLQueryItem] = [],
        _ demo: @Sendable (DemoStateStore) async throws -> R
    ) async throws -> R {
        if demoMode { return try await demo(demoStore) }
        return try await send(path: path, method: method, queryItems: query, idempotent: false)
    }

    func demoSend<B: Encodable & Sendable, R: Decodable & Sendable>(
        _ path: String,
        _ method: HttpMethod = .post,
        body: B,
        _ demo: @Sendable (DemoStateStore) async throws -> R
    ) async throws -> R {
        if demoMode { return try await demo(demoStore) }
        return try await send(path: path, method: method, body: body, idempotent: false)
    }

    func demoSendNoContent(
        _ path: String,
        _ method: HttpMethod = .delete,
        query: [URLQueryItem] = [],
        _ demo: @Sendable (DemoStateStore) async throws -> Void
    ) async throws {
        if demoMode {
            try await demo(demoStore)
            return
        }
        try await sendNoContent(path: path, method: method, queryItems: query, idempotent: false)
    }

    func setupAuth(password: String) async throws -> AuthSetupResponse {
        if demoMode { return AuthSetupResponse(setupComplete: true, user: "admin") }
        let resp: AuthSetupResponse = try await send(path: "/api/auth/setup", method: .post, body: ["password": password], idempotent: false)
        clearCache()
        return resp
    }

    func login(password: String) async throws -> AuthSessionResponse {
        if demoMode { return AuthSessionResponse(authenticated: true) }
        let resp: AuthSessionResponse = try await send(path: "/api/auth/login", method: .post, body: ["password": password], idempotent: false)
        clearCache()
        if resp.authenticated {
            try? await tokenStore.deleteToken(account: KeychainTokenStore.defaultAccount)
        }
        return resp
    }

    func logout() async throws -> AuthSessionResponse {
        if demoMode {
            try? await tokenStore.deleteToken(account: KeychainTokenStore.defaultAccount)
            clearCache()
            return AuthSessionResponse(authenticated: false)
        }
        let resp: AuthSessionResponse = try await send(path: "/api/auth/logout", method: .post, idempotent: false)
        sessionCookieHeader = nil
        clearCache()
        return resp
    }

    func createToken(label: String, expiresInDays: Int? = 365, saveToKeychain: Bool = true) async throws -> AuthTokenCreatedResponse {
        if demoMode {
            return await demoStore.createAuthToken(label: label, expiresInDays: expiresInDays)
        }
        let created: AuthTokenCreatedResponse = try await send(
            path: "/api/auth/tokens",
            method: .post,
            body: CreateAuthTokenRequest(label: label, expiresInDays: expiresInDays),
            idempotent: false
        )
        if saveToKeychain {
            try await tokenStore.saveToken(created.token, account: KeychainTokenStore.defaultAccount)
            try await tokenStore.saveEndpoint(baseURL)
            sessionCookieHeader = nil
        }
        clearCache()
        return created
    }

    func clearLocalAuth() async throws {
        sessionCookieHeader = nil
        try await tokenStore.deleteToken(account: KeychainTokenStore.defaultAccount)
        clearCache()
    }

    static let pathSegmentAllowed: CharacterSet = {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return allowed
    }()

    static func encodePathSegment(_ raw: String) -> String {
        raw.addingPercentEncoding(withAllowedCharacters: pathSegmentAllowed) ?? raw
    }

    static func buildURL(baseURL: URL, path: String, queryItems: [URLQueryItem] = []) -> URL {
        let pathURL = baseURL.appending(path: path.hasPrefix("/") ? String(path.dropFirst()) : path)
        guard !queryItems.isEmpty, var comps = URLComponents(url: pathURL, resolvingAgainstBaseURL: false) else {
            return pathURL
        }
        let encoded = queryItems.map { item in
            URLQueryItem(
                name: encodePathSegment(item.name),
                value: item.value.map(encodePathSegment)
            )
        }
        comps.percentEncodedQueryItems = (comps.percentEncodedQueryItems ?? []) + encoded
        return comps.url ?? pathURL
    }

    func send<Response: Decodable & Sendable>(
        path: String,
        method: HttpMethod = .get,
        queryItems: [URLQueryItem] = [],
        idempotent: Bool = true,
        forceRefresh: Bool = false
    ) async throws -> Response {
        try await performRequest(path: path, method: method, queryItems: queryItems, bodyData: nil, idempotent: idempotent, forceRefresh: forceRefresh)
    }

    func send<Body: Encodable & Sendable, Response: Decodable & Sendable>(
        path: String,
        method: HttpMethod,
        queryItems: [URLQueryItem] = [],
        body: Body,
        idempotent: Bool = false
    ) async throws -> Response {
        try await performRequest(path: path, method: method, queryItems: queryItems, bodyData: try encoder.encode(body), idempotent: idempotent, forceRefresh: true)
    }

    func sendNoContent(
        path: String,
        method: HttpMethod = .delete,
        queryItems: [URLQueryItem] = [],
        idempotent: Bool = false
    ) async throws {
        _ = try await performRawRequest(
            path: path,
            method: method,
            queryItems: queryItems,
            bodyData: nil,
            idempotent: idempotent,
            forceRefresh: true
        )
    }

    private func performRequest<Response: Decodable & Sendable>(
        path: String,
        method: HttpMethod,
        queryItems: [URLQueryItem],
        bodyData: Data?,
        idempotent: Bool,
        forceRefresh: Bool
    ) async throws -> Response {
        let data = try await performRawRequest(
            path: path,
            method: method,
            queryItems: queryItems,
            bodyData: bodyData,
            idempotent: idempotent,
            forceRefresh: forceRefresh
        )
        do {
            return try decoder.decode(Response.self, from: data)
        } catch {
            if path != "/api/telemetry/ingest" && path != "/api/events", let telemetry {
                await telemetry.recordLog(
                    severity: .warn,
                    body: "Decode failed for \(method.rawValue) \(path): \(error.localizedDescription)",
                    attributes: ["http.request.method": method.rawValue, "url.path": path]
                )
            }
            throw AgentClientError.decodingFailed(error.localizedDescription)
        }
    }

    private func performRawRequest(
        path: String,
        method: HttpMethod,
        queryItems: [URLQueryItem],
        bodyData: Data?,
        idempotent: Bool,
        forceRefresh: Bool
    ) async throws -> Data {
        do { try EndpointPolicy.validate(url: baseURL) }
        catch { throw AgentClientError.insecureEndpoint(baseURL.absoluteString) }

        let targetURL = Self.buildURL(baseURL: baseURL, path: path, queryItems: queryItems)
        let ttl = method == .get ? Self.cacheTTL(for: path) : nil
        let cacheKey = targetURL.absoluteString
        let data: Data

        if let ttl, !forceRefresh {
            if let entry = getCache[cacheKey], Date().timeIntervalSince(entry.storedAt) < ttl {
                data = entry.data
            } else if let existing = inFlightGets[cacheKey], existing.generation == cacheGeneration {
                data = try await existing.task.value
            } else {
                let startGen = cacheGeneration
                nextInFlightId &+= 1
                let reqId = nextInFlightId
                let task = Task<Data, Error> {
                    try await self.executeRaw(targetURL: targetURL, path: path, method: method, bodyData: bodyData, idempotent: idempotent)
                }
                inFlightGets[cacheKey] = (reqId, startGen, task)
                do {
                    data = try await task.value
                    if cacheGeneration == startGen, inFlightGets[cacheKey]?.id == reqId {
                        inFlightGets.removeValue(forKey: cacheKey)
                        getCache[cacheKey] = CacheEntry(storedAt: Date(), data: data)
                    }
                } catch {
                    if cacheGeneration == startGen, inFlightGets[cacheKey]?.id == reqId {
                        inFlightGets.removeValue(forKey: cacheKey)
                    }
                    throw error
                }
            }
        } else if method == .get, ttl != nil {
            let startGen = cacheGeneration
            nextInFlightId &+= 1
            let reqId = nextInFlightId
            activeForceGets[cacheKey] = reqId
            do {
                data = try await executeRaw(targetURL: targetURL, path: path, method: method, bodyData: bodyData, idempotent: idempotent)
                if cacheGeneration == startGen, activeForceGets[cacheKey] == reqId {
                    activeForceGets.removeValue(forKey: cacheKey)
                    getCache[cacheKey] = CacheEntry(storedAt: Date(), data: data)
                }
            } catch {
                if cacheGeneration == startGen, activeForceGets[cacheKey] == reqId {
                    activeForceGets.removeValue(forKey: cacheKey)
                }
                throw error
            }
        } else {
            data = try await executeRaw(targetURL: targetURL, path: path, method: method, bodyData: bodyData, idempotent: idempotent)
            if method != .get {
                invalidateCache(for: path)
            }
        }
        return data
    }

    private func executeRaw(
        targetURL: URL,
        path: String,
        method: HttpMethod,
        bodyData: Data?,
        idempotent: Bool
    ) async throws -> Data {
        var request = URLRequest(url: targetURL)
        request.httpMethod = method.rawValue
        if method == .post && (path == "/api/ota/apply" || path == "/api/diagnostics/speedtest") {
            request.timeoutInterval = 60
        }
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let traceCtx = TraceContext.generate()
        request.setValue(traceCtx.traceparent, forHTTPHeaderField: "traceparent")
        let startNs = TelemetryClient.nowUnixNs()
        let shouldRecordSpan = path != "/api/telemetry/ingest" && path != "/api/events"

        // Mark non-idempotent writes explicitly so callers and proxies never auto-retry mutations.
        if !(idempotent && method == .get) {
            let idemKey = UUID().uuidString.lowercased()
            request.setValue("false", forHTTPHeaderField: "x-idempotent")
            request.setValue(idemKey, forHTTPHeaderField: "Idempotency-Key")
            request.setValue(idemKey, forHTTPHeaderField: "X-Idempotency-Key")
        }
        if let bodyData {
            request.httpBody = bodyData
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }

        if let token = try? await tokenStore.loadToken(account: KeychainTokenStore.defaultAccount), !token.isEmpty {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        } else if let sessionCookieHeader, !sessionCookieHeader.isEmpty {
            request.setValue(sessionCookieHeader, forHTTPHeaderField: "Cookie")
            if method != .get, let origin = Self.originHeader(for: baseURL) {
                request.setValue(origin, forHTTPHeaderField: "Origin")
            }
        }

        let data: Data
        let response: URLResponse
        do { (data, response) = try await session.data(for: request) }
        catch {
            if shouldRecordSpan, let telemetry {
                let nsError = error as NSError
                let domain: String
                let code: Int
                if let urlError = error as? URLError {
                    domain = URLError.errorDomain
                    code = urlError.code.rawValue
                } else {
                    domain = nsError.domain
                    code = nsError.code
                }
                await telemetry.recordApiSpan(
                    trace: traceCtx,
                    method: method.rawValue,
                    path: path,
                    statusCode: 0,
                    startUnixNs: startNs,
                    endUnixNs: TelemetryClient.nowUnixNs(),
                    errorMessage: "\(domain)(\(code)): \(error.localizedDescription)",
                    extraAttributes: [
                        "url_error.code": String(code),
                        "url_error.domain": domain,
                    ]
                )
            }
            throw AgentClientError.transport(error.localizedDescription)
        }

        guard let http = response as? HTTPURLResponse else { throw AgentClientError.invalidResponse }
        let isSuccess = (200...299).contains(http.statusCode)
        let decodedApiError: ApiError? = isSuccess ? nil : (try? decoder.decode(ApiError.self, from: data))
        if shouldRecordSpan, let telemetry {
            var errorMessage: String?
            var extraAttrs: [String: String] = [:]
            if let apiErr = decodedApiError {
                errorMessage = "[\(apiErr.code)] \(apiErr.message)"
                extraAttrs["api.code"] = apiErr.code
            } else if !isSuccess {
                errorMessage = "HTTP \(http.statusCode)"
            }
            if !isSuccess, let reqId = http.value(forHTTPHeaderField: "x-request-id"), !reqId.isEmpty {
                extraAttrs["api.request_id"] = reqId
            }
            await telemetry.recordApiSpan(
                trace: traceCtx,
                method: method.rawValue,
                path: path,
                statusCode: http.statusCode,
                startUnixNs: startNs,
                endUnixNs: TelemetryClient.nowUnixNs(),
                errorMessage: errorMessage,
                extraAttributes: extraAttrs
            )
        }
        captureSessionCookie(from: http, for: targetURL)
        if http.statusCode == 401 {
            clearCache()
            throw AgentClientError.unauthorized
        }
        guard isSuccess else {
            if let apiErr = decodedApiError {
                throw AgentClientError.api(statusCode: http.statusCode, error: apiErr)
            }
            throw AgentClientError.httpStatus(http.statusCode)
        }
        return data
    }

    private func captureSessionCookie(from response: HTTPURLResponse, for url: URL) {
        let headers = Dictionary(uniqueKeysWithValues: response.allHeaderFields.compactMap { k, v in
            (k as? String).flatMap { key in (v as? String).map { (key, $0) } }
        })
        if let cookie = HTTPCookie.cookies(withResponseHeaderFields: headers, for: url).first(where: { $0.name == "linklan_session" }) {
            sessionCookieHeader = cookie.value.isEmpty ? nil : "\(cookie.name)=\(cookie.value)"
        }
    }

    private static func originHeader(for url: URL) -> String? {
        guard let scheme = url.scheme?.lowercased(), let host = url.host else { return nil }
        return url.port.map { "\(scheme)://\(host):\($0)" } ?? "\(scheme)://\(host)"
    }
}
