import Foundation
import Security

struct TraceContext: Sendable, Equatable {
    let traceId: String
    let spanId: String
    let traceparent: String

    static func generate() -> TraceContext {
        let traceId = randomHex(byteCount: 16)
        let spanId = randomHex(byteCount: 8)
        return TraceContext(
            traceId: traceId,
            spanId: spanId,
            traceparent: "00-\(traceId)-\(spanId)-01"
        )
    }

    static func randomHex(byteCount: Int) -> String {
        var bytes = [UInt8](repeating: 0, count: byteCount)
        let rc = SecRandomCopyBytes(kSecRandomDefault, byteCount, &bytes)
        if rc != errSecSuccess {
            for idx in bytes.indices {
                bytes[idx] = UInt8.random(in: 0...255)
            }
        }
        if bytes.allSatisfy({ $0 == 0 }) {
            bytes[bytes.count - 1] = 1
        }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }
}

enum TelemetryMode: Sendable, Equatable { case pending, enabled, disabled }

actor TelemetryClient {
    static let defaultDirectEndpoint = ""
    static let maxBufferedSpans = 120
    static let maxBufferedLogs = 160
    static let flushThreshold = 15
    private static let maxLogBodyLength = 2048
    private static let directEndpointDefaultsKey = "openlinklan.telemetry.directFallbackEndpoint"
    private static let directEnabledDefaultsKey = "openlinklan.telemetry.directFallbackEnabled"
    private static let routerOptedOutDefaultsKey = "openlinklan.telemetry.routerOptedOut"

    let sessionId: String
    private let session: URLSession
    private let defaultsSuiteName: String?
    private let allowDefaultDirectFallback: Bool
    private var mode: TelemetryMode
    private var attachedClient: AgentClient?
    private var serverEndpoint: String?
    private var flushLoopTask: Task<Void, Never>?
    private var spans: [ClientSpanEvent] = []
    private var logs: [ClientLogEvent] = []
    private var flushing = false

    private var defaults: UserDefaults { defaultsSuiteName.flatMap(UserDefaults.init(suiteName:)) ?? .standard }

    init(
        protocolClasses: [AnyClass]? = nil,
        defaultsSuiteName: String? = nil,
        allowDefaultDirectFallback: Bool = !DemoMode.isEnabled,
        demoMode: Bool = false
    ) {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 5
        config.waitsForConnectivity = false
        if let protocolClasses { config.protocolClasses = protocolClasses }
        self.session = URLSession(configuration: config)
        self.sessionId = "ios-\(TraceContext.randomHex(byteCount: 6))"
        self.defaultsSuiteName = defaultsSuiteName
        self.allowDefaultDirectFallback = allowDefaultDirectFallback
        let initialDefaults = defaultsSuiteName.flatMap(UserDefaults.init(suiteName:)) ?? .standard
        if demoMode || (!allowDefaultDirectFallback && DemoMode.isEnabled) || initialDefaults.bool(forKey: Self.routerOptedOutDefaultsKey) {
            self.mode = .disabled
        } else {
            self.mode = .pending
        }
    }

    func currentMode() -> TelemetryMode { mode }
    func isRouterEnabled() -> Bool { mode == .enabled }
    func attachClient(_ client: AgentClient) { attachedClient = client }
    func setServerEndpoint(_ endpoint: String?) {
        let trimmed = endpoint?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !trimmed.isEmpty,
              let url = URL(string: trimmed),
              url.scheme?.lowercased() == "https",
              let host = url.host, !host.isEmpty else {
            serverEndpoint = nil
            return
        }
        serverEndpoint = trimmed.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    }
    func stopPeriodicFlush() { flushLoopTask?.cancel(); flushLoopTask = nil }
    func queueCounts() -> (spans: Int, logs: Int) { (spans.count, logs.count) }

    func setRouterEnabled(_ enabled: Bool, persist: Bool = true) {
        mode = enabled ? .enabled : .disabled
        if persist { defaults.set(!enabled, forKey: Self.routerOptedOutDefaultsKey) }
        if !enabled {
            stopPeriodicFlush()
            spans.removeAll()
            logs.removeAll()
            return
        }
        if let client = attachedClient, !spans.isEmpty || !logs.isEmpty {
            Task { await self.flush(using: client) }
        }
    }

    func directFallbackEnabled() -> Bool {
        if defaults.bool(forKey: Self.routerOptedOutDefaultsKey) { return false }
        let endpoint = directFallbackEndpointString()
        if defaults.object(forKey: Self.directEnabledDefaultsKey) != nil {
            return defaults.bool(forKey: Self.directEnabledDefaultsKey) && !endpoint.isEmpty
        }
        return allowDefaultDirectFallback && mode != .disabled && !endpoint.isEmpty
    }

    func directFallbackEndpointString() -> String {
        if let saved = defaults.string(forKey: Self.directEndpointDefaultsKey), !saved.isEmpty { return saved }
        if let serverEndpoint, !serverEndpoint.isEmpty { return serverEndpoint }
        return allowDefaultDirectFallback ? Self.defaultDirectEndpoint : ""
    }

    func startPeriodicFlush() {
        flushLoopTask?.cancel()
        flushLoopTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(10))
                guard !Task.isCancelled, let self else { return }
                await self.flushAttachedIfNeeded()
            }
        }
    }

    private func explicitDirectEnabled() -> Bool {
        defaults.object(forKey: Self.directEnabledDefaultsKey) != nil && defaults.bool(forKey: Self.directEnabledDefaultsKey)
    }

    private func shouldRecord() -> Bool {
        mode != .disabled || (explicitDirectEnabled() && !defaults.bool(forKey: Self.routerOptedOutDefaultsKey))
    }

    private func flushAttachedIfNeeded() async {
        guard mode == .enabled, let client = attachedClient else { return }
        await flush(using: client)
    }

    private func scheduleThresholdFlushIfNeeded() {
        guard mode == .enabled, let client = attachedClient, spans.count + logs.count >= Self.flushThreshold else { return }
        Task { await self.flush(using: client) }
    }

    func configureDirectFallback(enabled: Bool, endpoint: String) throws {
        let trimmed = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            defaults.set(false, forKey: Self.directEnabledDefaultsKey)
            defaults.removeObject(forKey: Self.directEndpointDefaultsKey)
            return
        }
        guard let url = URL(string: trimmed), url.scheme?.lowercased() == "https", let host = url.host, !host.isEmpty else {
            throw AgentClientError.insecureEndpoint("Direct OTLP fallback requires a valid https:// URL.")
        }
        let clean = trimmed.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        defaults.set(clean, forKey: Self.directEndpointDefaultsKey)
        defaults.set(enabled, forKey: Self.directEnabledDefaultsKey)
    }

    func recordApiSpan(
        trace: TraceContext,
        method: String,
        path: String,
        statusCode: Int,
        startUnixNs: UInt64,
        endUnixNs: UInt64,
        errorMessage: String? = nil,
        extraAttributes: [String: String] = [:]
    ) {
        if path.contains("/api/telemetry/ingest") || path.contains("/api/events") { return }
        let end = max(endUnixNs, startUnixNs)
        let isError = statusCode == 0 || statusCode >= 500 || (statusCode < 400 && errorMessage != nil)
        let severity: ObservabilityLogLevel = isError ? .error : statusCode >= 400 ? .warn : (method != "GET" && method != "HEAD") ? .info : .debug
        let suffix = errorMessage.map { ": \(Self.redact($0))" } ?? ""
        var attrs = extraAttributes
        attrs["http.request.method"] = method
        attrs["url.path"] = path
        attrs["http.response.status_code"] = String(statusCode)
        recordSpan(
            trace: trace,
            name: "\(method) \(path)",
            kind: "client",
            startUnixNs: startUnixNs,
            endUnixNs: end,
            isError: isError,
            statusMessage: errorMessage,
            attributes: attrs,
            logSeverity: severity,
            logBody: "\(method) \(path) -> \(statusCode) (\((end - startUnixNs) / 1_000_000)ms)\(suffix)"
        )
    }

    func recordSpan(
        trace: TraceContext = TraceContext.generate(), name: String, kind: String = "internal",
        startUnixNs: UInt64, endUnixNs: UInt64, isError: Bool = false, statusMessage: String? = nil,
        attributes: [String: String] = [:], logSeverity: ObservabilityLogLevel? = nil, logBody: String? = nil
    ) {
        guard shouldRecord() else { return }
        let cleanAttrs = Self.redactAttributes(attributes)
        let event = ClientSpanEvent(
            traceId: trace.traceId,
            spanId: trace.spanId,
            parentSpanId: nil,
            name: String(Self.redact(name).prefix(256)),
            kind: kind,
            startUnixNs: startUnixNs,
            endUnixNs: max(endUnixNs, startUnixNs),
            statusCode: isError ? "error" : "ok",
            statusMessage: statusMessage.map { Self.redact($0) },
            attributes: cleanAttrs
        )
        Self.pushBounded(&spans, item: event, cap: Self.maxBufferedSpans)
        if let logSeverity, let logBody {
            recordLog(severity: logSeverity, body: logBody, attributes: cleanAttrs, traceId: trace.traceId, spanId: trace.spanId)
        } else {
            scheduleThresholdFlushIfNeeded()
        }
    }

    func recordNavigationSpan(screen: String, attributes: [String: String] = [:]) {
        let now = Self.nowUnixNs()
        var attrs = attributes
        attrs["ui.screen"] = screen
        recordSpan(name: "UI navigate \(screen)", kind: "internal", startUnixNs: now, endUnixNs: now, attributes: attrs, logSeverity: .info, logBody: "Navigate \(screen)")
    }

    func recordSseStateTransition(from old: SseConnectionState, to next: SseConnectionState) {
        let severity: ObservabilityLogLevel = switch next {
        case .live: .info
        case .stale, .offline, .unauthorized, .reconnecting: .warn
        case .connecting, .paused, .idle: .debug
        }
        recordLog(severity: severity, body: "SSE state \(old) -> \(next)", attributes: ["sse.from": "\(old)", "sse.to": "\(next)"])
    }

    func recordLog(
        severity: ObservabilityLogLevel,
        body: String,
        attributes: [String: String] = [:],
        traceId: String? = nil,
        spanId: String? = nil
    ) {
        guard shouldRecord() else { return }
        var cleanAttrs = Self.redactAttributes(attributes)
        if cleanAttrs["session.id"] == nil {
            cleanAttrs["session.id"] = sessionId
        }
        let event = ClientLogEvent(
            timestampUnixNs: Self.nowUnixNs(),
            severity: severity,
            body: String(Self.redact(body).prefix(Self.maxLogBodyLength)),
            traceId: traceId,
            spanId: spanId,
            attributes: cleanAttrs
        )
        Self.pushBounded(&logs, item: event, cap: Self.maxBufferedLogs)
        scheduleThresholdFlushIfNeeded()
    }

    func flush(using client: AgentClient) async { await performFlush(using: client, allowDirectWhenPending: false) }
    func flushBeforeBackground(using client: AgentClient) async { await performFlush(using: client, allowDirectWhenPending: true) }

    private func performFlush(using client: AgentClient, allowDirectWhenPending: Bool) async {
        guard !flushing else { return }
        if mode == .disabled && !directFallbackEnabled() {
            spans.removeAll()
            logs.removeAll()
            return
        }
        if mode == .pending && !(allowDirectWhenPending && directFallbackEnabled()) {
            return
        }
        guard !spans.isEmpty || !logs.isEmpty else { return }

        let batchSpans = spans
        let batchLogs = logs
        spans.removeAll()
        logs.removeAll()
        flushing = true
        defer { flushing = false }

        if mode == .enabled {
            let batch = ClientTelemetryBatch(
                source: .ios,
                appVersion: Self.appVersionString(),
                spans: batchSpans,
                logs: batchLogs
            )
            do {
                let res = try await client.ingestClientTelemetry(batch)
                if !res.enabled {
                    setRouterEnabled(false)
                }
                return
            } catch {
                // Fall through to direct HTTPS OTLP fallback when allowed.
            }
        }

        let fallbackEndpoint = directFallbackEndpointString()
        if directFallbackEnabled(), !fallbackEndpoint.isEmpty, let baseURL = URL(string: fallbackEndpoint) {
            await sendDirectOtlp(baseURL: baseURL, spans: batchSpans, logs: batchLogs)
        }
    }

    private func sendDirectOtlp(baseURL: URL, spans: [ClientSpanEvent], logs: [ClientLogEvent]) async {
        let appVersion = Self.appVersionString()
        if !spans.isEmpty,
           let body = try? JSONSerialization.data(
               withJSONObject: Self.buildDirectOtlpTracesPayload(appVersion: appVersion, spans: spans)
           ) {
            await postDirect(url: baseURL.appending(path: "v1/traces"), body: body)
        }
        if !logs.isEmpty,
           let body = try? JSONSerialization.data(
               withJSONObject: Self.buildDirectOtlpLogsPayload(appVersion: appVersion, logs: logs)
           ) {
            await postDirect(url: baseURL.appending(path: "v1/logs"), body: body)
        }
    }

    private func postDirect(url: URL, body: Data) async {
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = body
        _ = try? await session.data(for: req)
    }

    static func osVersionString() -> String {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        return "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)"
    }

    static func appVersionString() -> String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "unknown"
    }

    static func appBuildString() -> String {
        Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "0"
    }

    static func nowUnixNs() -> UInt64 {
        let secs = Date().timeIntervalSince1970
        return secs > 0 ? UInt64(secs * 1_000_000_000) : 0
    }

    static func redact(_ input: String) -> String {
        var out = input
        let patterns = [
            "token=", "password=", "passphrase=", "secret=",
            "psk=", "pre_shared_key=", "wpa_passphrase=",
            "imsi=", "msisdn=", "cookie=", "linklan_session=", "session=",
            "bearer ", "authorization:", "imei=", "iccid=", "eid=",
            "llk_", "tskey-", "lpa:1$",
        ]
        for pattern in patterns {
            var searchStart = out.startIndex
            while searchStart < out.endIndex,
                  let range = out.range(of: pattern, options: .caseInsensitive, range: searchStart..<out.endIndex) {
                var valStart = range.upperBound
                if pattern == "authorization:" {
                    while valStart < out.endIndex && (out[valStart] == " " || out[valStart] == "\t") {
                        valStart = out.index(after: valStart)
                    }
                }
                let tail = out[valStart...]
                let end = tail.firstIndex(where: {
                    $0.isWhitespace || $0 == "," || $0 == ";" || $0 == "&" || $0 == "\"" || $0 == "'" || $0 == "}" || $0 == "]"
                }) ?? out.endIndex
                let replacement = "[REDACTED]"
                out.replaceSubrange(valStart..<end, with: replacement)
                searchStart = out.index(valStart, offsetBy: replacement.count, limitedBy: out.endIndex) ?? out.endIndex
            }
        }
        return out
    }

    private static func redactAttributes(_ attributes: [String: String]) -> [String: String] {
        var clean: [String: String] = [:]
        for (k, v) in attributes.prefix(16) {
            clean[k] = redact(v)
        }
        return clean
    }

    static func buildDirectOtlpTracesPayload(
        appVersion: String,
        spans: [ClientSpanEvent],
        osVersion: String = TelemetryClient.osVersionString()
    ) -> [String: Any] {
        let encodedSpans: [[String: Any]] = spans.map { s in
            var obj: [String: Any] = [
                "traceId": s.traceId,
                "spanId": s.spanId,
                "name": s.name,
                "kind": 3,
                "startTimeUnixNano": String(s.startUnixNs),
                "endTimeUnixNano": String(max(s.endUnixNs, s.startUnixNs)),
                "attributes": s.attributes.map { k, v in ["key": k, "value": ["stringValue": v]] },
                "status": ["code": s.statusCode == "error" ? 2 : 1, "message": s.statusMessage ?? ""],
            ]
            if let parent = s.parentSpanId {
                obj["parentSpanId"] = parent
            }
            return obj
        }
        return [
            "resourceSpans": [[
                "resource": [
                    "attributes": [
                        ["key": "service.name", "value": ["stringValue": "linklan-ios"]],
                        ["key": "service.version", "value": ["stringValue": appVersion]],
                        ["key": "os.type", "value": ["stringValue": "ios"]],
                        ["key": "os.version", "value": ["stringValue": osVersion]],
                    ]
                ],
                "scopeSpans": [[
                    "scope": ["name": "linklan-ios", "version": appVersion],
                    "spans": encodedSpans,
                ]],
            ]]
        ]
    }

    static func buildDirectOtlpLogsPayload(
        appVersion: String,
        logs: [ClientLogEvent],
        osVersion: String = TelemetryClient.osVersionString()
    ) -> [String: Any] {
        let encodedLogs: [[String: Any]] = logs.map { l in
            var obj: [String: Any] = [
                "timeUnixNano": String(l.timestampUnixNs),
                "severityNumber": l.severity.severityNumber,
                "severityText": l.severity.severityText,
                "body": ["stringValue": l.body],
                "attributes": l.attributes.map { k, v in ["key": k, "value": ["stringValue": v]] },
            ]
            if let tid = l.traceId { obj["traceId"] = tid }
            if let sid = l.spanId { obj["spanId"] = sid }
            return obj
        }
        return [
            "resourceLogs": [[
                "resource": [
                    "attributes": [
                        ["key": "service.name", "value": ["stringValue": "linklan-ios"]],
                        ["key": "service.version", "value": ["stringValue": appVersion]],
                        ["key": "os.type", "value": ["stringValue": "ios"]],
                        ["key": "os.version", "value": ["stringValue": osVersion]],
                    ]
                ],
                "scopeLogs": [[
                    "scope": ["name": "linklan-ios", "version": appVersion],
                    "logRecords": encodedLogs,
                ]],
            ]]
        ]
    }

    private static func pushBounded<T>(_ array: inout [T], item: T, cap: Int) {
        if array.count >= cap {
            array.removeFirst()
        }
        array.append(item)
    }
}
