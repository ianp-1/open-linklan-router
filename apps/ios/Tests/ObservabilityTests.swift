import XCTest
@testable import OpenLinklan

final class ObservabilityTests: XCTestCase {
    func testObservabilityStatusDecodesSnakeCaseContract() throws {
        let json = """
        {
          "enabled": true,
          "endpoint": "https://otel.example.com",
          "service_name": "linklan-agent",
          "traces_enabled": true,
          "logs_enabled": true,
          "metrics_enabled": true,
          "log_level": "warn",
          "metrics_interval_s": 60,
          "headers_configured": true,
          "header_keys": ["Authorization"],
          "last_export_ok_at": "2026-12-18T09:00:00.000Z",
          "last_error": null,
          "exported_spans": 12,
          "exported_logs": 4,
          "exported_metrics": 2,
          "dropped_items": 0,
          "env_override": false
        }
        """.data(using: .utf8)!

        let decoded = try ContractDateCodec.makeDecoder().decode(ObservabilityStatus.self, from: json)
        XCTAssertTrue(decoded.enabled)
        XCTAssertEqual(decoded.serviceName, "linklan-agent")
        XCTAssertEqual(decoded.logLevel, .warn)
        XCTAssertEqual(decoded.headerKeys, ["Authorization"])
        XCTAssertEqual(decoded.exportedSpans, 12)
        XCTAssertFalse(decoded.envOverride)
        let lcdEncoded = try JSONEncoder().encode(TelemetryClientSource.lcd)
        XCTAssertEqual(String(data: lcdEncoded, encoding: .utf8), "\"lcd\"")
    }

    func testAgentClientAttachesTraceparentAndRecordsBoundedTelemetry() async throws {
        let state = Locked<(traceparent: String?, ingestCount: Int)>((nil, 0))
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            let path = request.url?.path ?? ""
            let tp = request.value(forHTTPHeaderField: "traceparent")
            state.withLock { box in
                if let tp { box.traceparent = tp }
                if path == "/api/telemetry/ingest" { box.ingestCount += 1 }
            }
            if path == "/api/telemetry/ingest" {
                let data = """
                {"enabled":true,"accepted_spans":1,"accepted_logs":1,"dropped":0}
                """.data(using: .utf8)!
                return (httpResponse(request.url!), data)
            }
            let health = try ContractDateCodec.makeEncoder().encode(DemoFixtures.health)
            return (httpResponse(request.url!), health)
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let telemetry = TelemetryClient(protocolClasses: [MockURLProtocol.self])
        await telemetry.setRouterEnabled(true)
        let client = AgentClient(
            baseURL: EndpointPolicy.wifiURL,
            tokenStore: InMemoryTokenStore(),
            protocolClasses: [MockURLProtocol.self],
            telemetry: telemetry
        )

        _ = try await client.fetchHealth()
        let captured = state.current
        XCTAssertNotNil(captured.traceparent)
        XCTAssertTrue(captured.traceparent?.hasPrefix("00-") == true)

        await telemetry.recordLog(severity: .error, body: "ios test token=secret123")
        let counts = await telemetry.queueCounts()
        XCTAssertEqual(counts.spans, 1)
        XCTAssertEqual(counts.logs, 2)

        await telemetry.flush(using: client)
        let after = await telemetry.queueCounts()
        let flushed = state.current
        XCTAssertEqual(after.spans, 0)
        XCTAssertEqual(after.logs, 0)
        XCTAssertEqual(flushed.ingestCount, 1)
    }

    func testDirectOtlpFallbackRequiresHttpsAndFormatsPayload() async throws {
        let suiteName = "ObservabilityTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let telemetry = TelemetryClient(defaultsSuiteName: suiteName)
        do {
            try await telemetry.configureDirectFallback(enabled: true, endpoint: "http://insecure.example.com")
            XCTFail("Expected insecure endpoint error")
        } catch {
            // Expected
        }

        try await telemetry.configureDirectFallback(enabled: true, endpoint: "https://otel.example.com/")
        let saved = await telemetry.directFallbackEndpointString()
        XCTAssertEqual(saved, "https://otel.example.com")

        let ctx = TraceContext.generate()
        let span = ClientSpanEvent(
            traceId: ctx.traceId,
            spanId: ctx.spanId,
            parentSpanId: nil,
            name: "GET /api/health",
            kind: "client",
            startUnixNs: 1000,
            endUnixNs: 2000,
            statusCode: "ok",
            statusMessage: nil,
            attributes: ["url.path": "/api/health"]
        )
        let payload = TelemetryClient.buildDirectOtlpTracesPayload(appVersion: "1.0.0", spans: [span])
        XCTAssertNotNil(payload["resourceSpans"])
        XCTAssertEqual(TelemetryClient.redact("token=abc123 ok"), "token=[REDACTED] ok")
    }

    func testPendingLaunchBufferingFlushesOnEnable() async {
        let suiteName = "ObservabilityTests.pending.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let counter = Locked(0)
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            counter.withLock { $0 += 1 }
            let data = """
            {"enabled":true,"accepted_spans":1,"accepted_logs":1,"dropped":0}
            """.data(using: .utf8)!
            return (httpResponse(request.url!), data)
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let telemetry = TelemetryClient(
            protocolClasses: [MockURLProtocol.self],
            defaultsSuiteName: suiteName,
            allowDefaultDirectFallback: true
        )
        let client = AgentClient(
            baseURL: EndpointPolicy.wifiURL,
            tokenStore: InMemoryTokenStore(),
            protocolClasses: [MockURLProtocol.self],
            telemetry: telemetry
        )
        let initialMode = await telemetry.currentMode()
        XCTAssertEqual(initialMode, .pending)

        await telemetry.attachClient(client)
        await telemetry.recordNavigationSpan(screen: "dashboard")
        let buffered = await telemetry.queueCounts()
        XCTAssertEqual(buffered.spans, 1)
        XCTAssertEqual(buffered.logs, 1)

        await telemetry.flush(using: client)
        let stillBuffered = await telemetry.queueCounts()
        XCTAssertEqual(stillBuffered.spans, 1)
        XCTAssertEqual(stillBuffered.logs, 1)
        XCTAssertEqual(counter.current, 0)

        await telemetry.setRouterEnabled(true)
        for _ in 0..<50 {
            let counts = await telemetry.queueCounts()
            if counts.spans == 0 && counts.logs == 0 && counter.current == 1 { break }
            try? await Task.sleep(for: .milliseconds(20))
        }
        let after = await telemetry.queueCounts()
        XCTAssertEqual(after.spans, 0)
        XCTAssertEqual(after.logs, 0)
        XCTAssertEqual(counter.current, 1)
    }

    func testSetRouterEnabledFalsePersistsOptOutAndSuppressesFallback() async {
        let suiteName = "ObservabilityTests.optout.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let telemetry = TelemetryClient(
            protocolClasses: [MockURLProtocol.self],
            defaultsSuiteName: suiteName,
            allowDefaultDirectFallback: true
        )
        await telemetry.recordLog(severity: .info, body: "boot")
        let before = await telemetry.queueCounts()
        XCTAssertEqual(before.logs, 1)

        await telemetry.setRouterEnabled(false)
        let mode = await telemetry.currentMode()
        let counts = await telemetry.queueCounts()
        let fallback = await telemetry.directFallbackEnabled()
        XCTAssertEqual(mode, .disabled)
        XCTAssertEqual(counts.spans, 0)
        XCTAssertEqual(counts.logs, 0)
        XCTAssertFalse(fallback)

        await telemetry.recordLog(severity: .error, body: "ignored after opt out")
        let afterOptOut = await telemetry.queueCounts()
        XCTAssertEqual(afterOptOut.logs, 0)

        let reloaded = TelemetryClient(
            protocolClasses: [MockURLProtocol.self],
            defaultsSuiteName: suiteName,
            allowDefaultDirectFallback: true
        )
        let reloadedMode = await reloaded.currentMode()
        let reloadedFallback = await reloaded.directFallbackEnabled()
        XCTAssertEqual(reloadedMode, .disabled)
        XCTAssertFalse(reloadedFallback)
    }

    func testDefaultDirectFallbackFiresOnRouterFailureAndRespectsSuppression() async {
        XCTAssertTrue(TelemetryClient.defaultDirectEndpoint.isEmpty)
        let serverCollector = "https://otel.example.com"
        let collectorHost = URL(string: serverCollector)!.host!
        let recorder = Locked<[String]>([])
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            (httpResponse(request.url!, status: 503), Data())
        }
        MockURLProtocol.setHandler(forHost: collectorHost) { request in
            recorder.withLock { $0.append(request.url?.path ?? "") }
            return (httpResponse(request.url!), Data())
        }
        defer {
            MockURLProtocol.removeHandler(forHost: "192.168.43.1")
            MockURLProtocol.removeHandler(forHost: collectorHost)
        }

        let allowedSuite = "ObservabilityTests.fallback.on.\(UUID().uuidString)"
        let allowedDefaults = UserDefaults(suiteName: allowedSuite)!
        defer { allowedDefaults.removePersistentDomain(forName: allowedSuite) }

        let allowedTelemetry = TelemetryClient(
            protocolClasses: [MockURLProtocol.self],
            defaultsSuiteName: allowedSuite,
            allowDefaultDirectFallback: true
        )
        let emptyEndpoint = await allowedTelemetry.directFallbackEndpointString()
        let emptyEnabled = await allowedTelemetry.directFallbackEnabled()
        XCTAssertTrue(emptyEndpoint.isEmpty)
        XCTAssertFalse(emptyEnabled)

        await allowedTelemetry.setServerEndpoint(serverCollector)
        let client = AgentClient(
            baseURL: EndpointPolicy.wifiURL,
            tokenStore: InMemoryTokenStore(),
            protocolClasses: [MockURLProtocol.self],
            telemetry: allowedTelemetry
        )
        await allowedTelemetry.setRouterEnabled(true)
        await allowedTelemetry.recordApiSpan(
            trace: TraceContext.generate(),
            method: "GET",
            path: "/api/status",
            statusCode: 200,
            startUnixNs: 1_000_000,
            endUnixNs: 6_000_000
        )
        await allowedTelemetry.flush(using: client)
        let sentPaths = recorder.current
        XCTAssertEqual(sentPaths, ["/v1/traces", "/v1/logs"])

        let suppressedSuite = "ObservabilityTests.fallback.off.\(UUID().uuidString)"
        let suppressedDefaults = UserDefaults(suiteName: suppressedSuite)!
        defer { suppressedDefaults.removePersistentDomain(forName: suppressedSuite) }

        let suppressedTelemetry = TelemetryClient(
            protocolClasses: [MockURLProtocol.self],
            defaultsSuiteName: suppressedSuite,
            allowDefaultDirectFallback: false
        )
        await suppressedTelemetry.setServerEndpoint(serverCollector)
        let suppressedClient = AgentClient(
            baseURL: EndpointPolicy.wifiURL,
            tokenStore: InMemoryTokenStore(),
            protocolClasses: [MockURLProtocol.self],
            telemetry: suppressedTelemetry
        )
        await suppressedTelemetry.setRouterEnabled(true)
        await suppressedTelemetry.recordApiSpan(
            trace: TraceContext.generate(),
            method: "GET",
            path: "/api/status",
            statusCode: 200,
            startUnixNs: 1_000_000,
            endUnixNs: 6_000_000
        )
        await suppressedTelemetry.flush(using: suppressedClient)
        XCTAssertEqual(recorder.current, ["/v1/traces", "/v1/logs"])
    }

    func testNavigationSpanSseTransitionOtlpOsTypeAndRedaction() async {
        let suiteName = "ObservabilityTests.corr.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let telemetry = TelemetryClient(
            protocolClasses: [MockURLProtocol.self],
            defaultsSuiteName: suiteName,
            allowDefaultDirectFallback: true
        )
        await telemetry.recordNavigationSpan(screen: "cellular", attributes: ["token": "ok"])
        await telemetry.recordSseStateTransition(from: .connecting, to: .live)
        await telemetry.recordSseStateTransition(from: .live, to: .offline)
        let counts = await telemetry.queueCounts()
        XCTAssertEqual(counts.spans, 1)
        XCTAssertEqual(counts.logs, 3)

        let raw = "token=abc token=def password=pw1 passphrase=pp1 bearer tokA Authorization: Bearer tokB llk_111, llk_222"
        let redacted = TelemetryClient.redact(raw)
        XCTAssertFalse(redacted.contains("abc"))
        XCTAssertFalse(redacted.contains("def"))
        XCTAssertFalse(redacted.contains("pw1"))
        XCTAssertFalse(redacted.contains("pp1"))
        XCTAssertFalse(redacted.contains("tokA"))
        XCTAssertFalse(redacted.contains("tokB"))
        XCTAssertFalse(redacted.contains("111"))
        XCTAssertFalse(redacted.contains("222"))
        XCTAssertTrue(redacted.contains("llk_[REDACTED]"))

        let tracePayload = TelemetryClient.buildDirectOtlpTracesPayload(appVersion: "1.0.0", spans: [])
        let logPayload = TelemetryClient.buildDirectOtlpLogsPayload(appVersion: "1.0.0", logs: [])
        let traceAttrs = ((tracePayload["resourceSpans"] as? [[String: Any]])?.first?["resource"] as? [String: Any])?["attributes"] as? [[String: Any]]
        let logAttrs = ((logPayload["resourceLogs"] as? [[String: Any]])?.first?["resource"] as? [String: Any])?["attributes"] as? [[String: Any]]
        XCTAssertTrue(traceAttrs?.contains(where: { ($0["key"] as? String) == "os.type" && (($0["value"] as? [String: String])?["stringValue"] == "ios") }) == true)
        XCTAssertTrue(logAttrs?.contains(where: { ($0["key"] as? String) == "os.type" && (($0["value"] as? [String: String])?["stringValue"] == "ios") }) == true)
        XCTAssertTrue(traceAttrs?.contains(where: { ($0["key"] as? String) == "os.version" && !((($0["value"] as? [String: String])?["stringValue"] ?? "").isEmpty) }) == true)
        XCTAssertTrue(logAttrs?.contains(where: { ($0["key"] as? String) == "os.version" && !((($0["value"] as? [String: String])?["stringValue"] ?? "").isEmpty) }) == true)
    }

    func testExpandedRedactionSessionIdAndBufferLimits() async throws {
        XCTAssertEqual(TelemetryClient.maxBufferedSpans, 120)
        XCTAssertEqual(TelemetryClient.maxBufferedLogs, 160)

        let raw = [
            "psk=wifiSecret1",
            "pre_shared_key=pskSecret2",
            "wpa_passphrase=wpaSecret3",
            "imsi=310410999888777",
            "msisdn=+15550199999",
            "cookie=abcCookie",
            "linklan_session=lsess999",
            "session=sess888",
            "tskey-auth-k123-secret456",
            "LPA:1$smdp.example.com$MATCH-XYZ-789",
            "lpa:1$smdp.lower.test$LOWER-456",
        ].joined(separator: " ")
        let redacted = TelemetryClient.redact(raw)
        for secret in ["wifiSecret1", "pskSecret2", "wpaSecret3", "310410999888777", "+15550199999", "abcCookie", "lsess999", "sess888", "auth-k123-secret456", "MATCH-XYZ-789", "LOWER-456"] {
            XCTAssertFalse(redacted.contains(secret), "Secret leaked: \(secret) in \(redacted)")
        }
        XCTAssertTrue(redacted.contains("tskey-[REDACTED]"))
        XCTAssertTrue(redacted.contains("LPA:1$[REDACTED]"))
        XCTAssertTrue(redacted.contains("lpa:1$[REDACTED]"))

        let suiteName = "ObservabilityTests.session.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let captured = Locked<[ClientLogEvent]>([])
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            if request.url?.path == "/api/telemetry/ingest",
               let body = Self.readRequestBody(request),
               let batch = try? ContractDateCodec.makeDecoder().decode(ClientTelemetryBatch.self, from: body) {
                captured.withLock { $0.append(contentsOf: batch.logs) }
            }
            return (httpResponse(request.url!), Data(#"{"enabled":true,"accepted_spans":0,"accepted_logs":1,"dropped":0}"#.utf8))
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let telemetry = TelemetryClient(protocolClasses: [MockURLProtocol.self], defaultsSuiteName: suiteName, allowDefaultDirectFallback: true)
        await telemetry.setRouterEnabled(true)
        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(), protocolClasses: [MockURLProtocol.self], telemetry: telemetry)
        let sessionId = await telemetry.sessionId
        XCTAssertTrue(sessionId.hasPrefix("ios-"))

        let longBody = String(repeating: "x", count: 2500)
        await telemetry.recordLog(severity: .info, body: longBody)
        await telemetry.flush(using: client)

        let logs = captured.current
        XCTAssertEqual(logs.count, 1)
        XCTAssertEqual(logs.first?.attributes["session.id"], sessionId)
        XCTAssertEqual(logs.first?.body.count, 2048)
    }

    func testDiagnosticsCollectorCrashShipUncleanTerminationAndDemoIsolation() async throws {
        let suiteName = "ObservabilityTests.diag.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let captured = Locked<[ClientLogEvent]>([])
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            if request.url?.path == "/api/telemetry/ingest",
               let body = Self.readRequestBody(request),
               let batch = try? ContractDateCodec.makeDecoder().decode(ClientTelemetryBatch.self, from: body) {
                captured.withLock { $0.append(contentsOf: batch.logs) }
            }
            return (httpResponse(request.url!), Data(#"{"enabled":true,"accepted_spans":0,"accepted_logs":1,"dropped":0}"#.utf8))
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        DiagnosticsCollector.persistCrash(
            name: "NSInvalidArgumentException",
            reason: "bad token=secretTok psk=wifiPw tskey-auth-999",
            callStack: (0..<15).map { "frame_\($0) imsi=310410111222333" },
            suiteName: suiteName
        )

        // Demo Mode must neither emit nor clear persisted crash state.
        let demoTelemetry = TelemetryClient(protocolClasses: [MockURLProtocol.self], defaultsSuiteName: suiteName, allowDefaultDirectFallback: false, demoMode: true)
        let demoCollector = DiagnosticsCollector(telemetry: demoTelemetry, defaultsSuiteName: suiteName, demoMode: true, installSystemHooks: false)
        await demoCollector.start()
        XCTAssertNotNil(defaults.object(forKey: DiagnosticsCollector.lastCrashKey))
        let demoCounts = await demoTelemetry.queueCounts()
        XCTAssertEqual(demoCounts.logs, 0)

        // Non-demo ships crash once (redacted) and clears it.
        let telemetry = TelemetryClient(protocolClasses: [MockURLProtocol.self], defaultsSuiteName: suiteName, allowDefaultDirectFallback: true)
        await telemetry.setRouterEnabled(true)
        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(), protocolClasses: [MockURLProtocol.self], telemetry: telemetry)
        let collector1 = DiagnosticsCollector(telemetry: telemetry, defaultsSuiteName: suiteName, demoMode: false, installSystemHooks: false)
        await collector1.start()
        await telemetry.flush(using: client)
        XCTAssertNil(defaults.object(forKey: DiagnosticsCollector.lastCrashKey))

        let crashLogs = captured.current
        XCTAssertEqual(crashLogs.count, 1)
        XCTAssertEqual(crashLogs[0].severity, .error)
        XCTAssertEqual(crashLogs[0].attributes["log.source"], "crash")
        XCTAssertFalse(crashLogs[0].body.contains("secretTok"))
        XCTAssertFalse(crashLogs[0].body.contains("wifiPw"))
        XCTAssertFalse(crashLogs[0].body.contains("auth-999"))
        XCTAssertFalse(crashLogs[0].body.contains("310410111222333"))
        XCTAssertTrue(crashLogs[0].body.contains("frame_11"))
        XCTAssertFalse(crashLogs[0].body.contains("frame_12"))

        // Unclean termination: sessionActive stayed true without .background -> emits .warn.
        captured.withLock { $0.removeAll() }
        defaults.set("0.9.0", forKey: DiagnosticsCollector.lastAppVersionKey)
        defaults.set("26.5.0", forKey: DiagnosticsCollector.lastOsVersionKey)
        let collector2 = DiagnosticsCollector(telemetry: telemetry, defaultsSuiteName: suiteName, demoMode: false, installSystemHooks: false)
        await collector2.start()
        await telemetry.flush(using: client)

        let uncleanLogs = captured.current
        XCTAssertEqual(uncleanLogs.count, 1)
        XCTAssertEqual(uncleanLogs[0].severity, .warn)
        XCTAssertTrue(uncleanLogs[0].body.contains("Previous session terminated unexpectedly"))
        XCTAssertEqual(uncleanLogs[0].attributes["previous.app_version"], "0.9.0")
        XCTAssertEqual(uncleanLogs[0].attributes["previous.os_version"], "26.5.0")

        // Clean background shutdown clears sessionActive -> next launch emits nothing.
        captured.withLock { $0.removeAll() }
        await collector2.handleScenePhase(.background)
        XCTAssertFalse(defaults.bool(forKey: DiagnosticsCollector.sessionActiveKey))
        let collector3 = DiagnosticsCollector(telemetry: telemetry, defaultsSuiteName: suiteName, demoMode: false, installSystemHooks: false)
        await collector3.start()
        await telemetry.flush(using: client)
        XCTAssertTrue(captured.current.isEmpty)
    }

    func testAgentClientLogsApiErrorDetailsFor4xx5xxAndUrlError() async throws {
        let suiteName = "ObservabilityTests.apierr.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let captured = Locked<(spans: [ClientSpanEvent], logs: [ClientLogEvent])>(([], []))
        let mode = Locked(422)
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            if request.url?.path == "/api/telemetry/ingest" {
                if let body = Self.readRequestBody(request),
                   let batch = try? ContractDateCodec.makeDecoder().decode(ClientTelemetryBatch.self, from: body) {
                    captured.withLock {
                        $0.spans.append(contentsOf: batch.spans)
                        $0.logs.append(contentsOf: batch.logs)
                    }
                }
                return (httpResponse(request.url!), Data(#"{"enabled":true,"accepted_spans":1,"accepted_logs":1,"dropped":0}"#.utf8))
            }
            switch mode.current {
            case 422:
                return (
                    httpResponse(request.url!, status: 422, headers: ["X-Request-Id": "req-422"]),
                    Data(#"{"code":"invalid_band","message":"Band 99 not supported","retryable":false,"details":null}"#.utf8)
                )
            case 503:
                return (
                    httpResponse(request.url!, status: 503, headers: ["X-Request-Id": "req-503"]),
                    Data(#"{"code":"modem_busy","message":"Modem busy token=hidden","retryable":true,"details":null}"#.utf8)
                )
            default:
                throw URLError(.timedOut)
            }
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let telemetry = TelemetryClient(protocolClasses: [MockURLProtocol.self], defaultsSuiteName: suiteName, allowDefaultDirectFallback: true)
        await telemetry.setRouterEnabled(true)
        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(), protocolClasses: [MockURLProtocol.self], telemetry: telemetry)

        mode.withLock { $0 = 422 }
        do { _ = try await client.fetchStatus(); XCTFail("Expected 422") } catch {}
        mode.withLock { $0 = 503 }
        do { _ = try await client.fetchStatus(); XCTFail("Expected 503") } catch {}
        mode.withLock { $0 = 0 }
        do { _ = try await client.fetchStatus(); XCTFail("Expected timeout") } catch {}

        await telemetry.flush(using: client)
        let result = captured.current
        XCTAssertEqual(result.spans.count, 3)
        XCTAssertEqual(result.logs.count, 3)

        XCTAssertEqual(result.spans[0].statusCode, "ok")
        XCTAssertEqual(result.spans[0].statusMessage, "[invalid_band] Band 99 not supported")
        XCTAssertEqual(result.logs[0].severity, .warn)
        XCTAssertEqual(result.logs[0].attributes["api.code"], "invalid_band")
        XCTAssertEqual(result.logs[0].attributes["api.request_id"], "req-422")
        XCTAssertTrue(result.logs[0].body.contains("[invalid_band] Band 99 not supported"))

        XCTAssertEqual(result.spans[1].statusCode, "error")
        XCTAssertEqual(result.logs[1].severity, .error)
        XCTAssertEqual(result.logs[1].attributes["api.code"], "modem_busy")
        XCTAssertEqual(result.logs[1].attributes["api.request_id"], "req-503")
        XCTAssertFalse(result.logs[1].body.contains("hidden"))

        XCTAssertEqual(result.spans[2].statusCode, "error")
        XCTAssertEqual(result.logs[2].severity, .error)
        XCTAssertEqual(result.logs[2].attributes["url_error.code"], String(URLError.timedOut.rawValue))
        XCTAssertEqual(result.logs[2].attributes["url_error.domain"], URLError.errorDomain)
    }

    private static func readRequestBody(_ request: URLRequest) -> Data? {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count <= 0 { break }
            data.append(buffer, count: count)
        }
        return data
    }
}
