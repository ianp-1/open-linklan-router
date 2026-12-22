import XCTest
@testable import OpenLinklan

final class NetworkingAndSecurityTests: XCTestCase {
    func testNonIdempotentMutationsNeverRetryAndIncludeHeader() async throws {
        let requests = Locked<[URLRequest]>([])
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            requests.withLock { $0.append(request) }
            let body = Data(#"{"code":"modem_busy","message":"Modem busy","retryable":false,"details":null}"#.utf8)
            return (httpResponse(request.url!, status: 503), body)
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(initialToken: "llk_demo_token"), protocolClasses: [MockURLProtocol.self])
        do {
            _ = try await client.rebootRouter()
            XCTFail("Expected rebootRouter to throw ApiError")
        } catch let AgentClientError.api(statusCode, error) {
            XCTAssertEqual(statusCode, 503)
            XCTAssertEqual(error.code, "modem_busy")
        }
        let captured = requests.current
        XCTAssertEqual(captured.count, 1, "Non-idempotent mutation must not auto-retry")
        XCTAssertEqual(captured.first?.value(forHTTPHeaderField: "x-idempotent"), "false")
        XCTAssertEqual(captured.first?.value(forHTTPHeaderField: "Authorization"), "Bearer llk_demo_token")
    }

    func testEndpointPolicyRejectsCleartextTailnetAndAllowsLocalAndHttps() {
        XCTAssertNoThrow(try EndpointPolicy.validate(url: EndpointPolicy.usbURL))
        XCTAssertNoThrow(try EndpointPolicy.validate(url: EndpointPolicy.wifiURL))
        XCTAssertNoThrow(try EndpointPolicy.validate(url: URL(string: "https://router.tailnet.example.ts.net")!))
        XCTAssertThrowsError(try EndpointPolicy.validate(url: URL(string: "http://router.ts.example:9090")!))
        XCTAssertThrowsError(try EndpointPolicy.validate(url: URL(string: "http://100.64.0.42:9090")!))
        XCTAssertThrowsError(try EndpointPolicy.validate(url: URL(string: "http://example.com:9090")!))
        XCTAssertThrowsError(try EndpointPolicy.validate(url: URL(string: "http://la7-5g.local:9090")!))
    }

    func testHttpHealthProberRequiresValidHealthOrApiErrorJson() async {
        let prober = HttpHealthProber(timeoutSeconds: 1.0, protocolClasses: [MockURLProtocol.self])
        let probeURL = URL(string: "http://127.0.0.1:9090")!
        defer { MockURLProtocol.removeHandler(forHost: "127.0.0.1") }

        MockURLProtocol.setHandler(forHost: "127.0.0.1") { (httpResponse($0.url!, status: 404), Data("Not Found".utf8)) }
        let notFound = await prober.isReachable(probeURL)
        XCTAssertFalse(notFound)

        MockURLProtocol.setHandler(forHost: "127.0.0.1") { (httpResponse($0.url!), Data("{\"ok\":true}".utf8)) }
        let arbitrary = await prober.isReachable(probeURL)
        XCTAssertFalse(arbitrary)

        MockURLProtocol.setHandler(forHost: "127.0.0.1") {
            (httpResponse($0.url!, status: 401), Data(#"{"code":"unauthorized","message":"Bearer token required","retryable":false,"details":null}"#.utf8))
        }
        let unauthorized = await prober.isReachable(probeURL)
        XCTAssertTrue(unauthorized)

        MockURLProtocol.setHandler(forHost: "127.0.0.1") {
            let body = #"{"status":"ok","rss_bytes":6815744,"fd_count":34,"uptime_s":100,"active_slot":"a","version":"1.0.0","build_seq":1,"trial_active":false,"trial_seconds_remaining":0,"rild_connected":true,"last_panic_summary":null,"last_rollback_reason":null,"timestamp":"2026-12-17T09:41:18.420Z"}"#
            return (httpResponse($0.url!), Data(body.utf8))
        }
        let validHealth = await prober.isReachable(probeURL)
        XCTAssertTrue(validHealth)
    }

    @MainActor
    func testEndpointDiscoveryFailoverOrderAndDefaultFallback() async {
        let defaultDiscovery = EndpointDiscovery(prober: StubProber(reachable: [EndpointPolicy.wifiURL.absoluteString]))
        XCTAssertNil(defaultDiscovery.tailscaleEndpoint)
        let defaultResolved = await defaultDiscovery.refreshSelection()
        XCTAssertEqual(defaultResolved, ResolvedEndpoint(url: EndpointPolicy.wifiURL, transport: .wifiSoftAp))

        let tailnet = URL(string: "https://router.tailnet.example.ts.net")!
        let wifiOnly = EndpointDiscovery(prober: StubProber(reachable: [EndpointPolicy.wifiURL.absoluteString, tailnet.absoluteString]), tailscaleEndpoint: tailnet)
        let r1 = await wifiOnly.refreshSelection()
        XCTAssertEqual(r1.transport, .wifiSoftAp)

        let usbPreferred = EndpointDiscovery(prober: StubProber(reachable: [EndpointPolicy.usbURL.absoluteString, EndpointPolicy.wifiURL.absoluteString]), tailscaleEndpoint: tailnet)
        let r2 = await usbPreferred.refreshSelection()
        XCTAssertEqual(r2.transport, .usbRndis)

        let customFallback = EndpointDiscovery(prober: StubProber(reachable: [tailnet.absoluteString]), tailscaleEndpoint: tailnet)
        XCTAssertTrue(customFallback.candidateList().contains(ResolvedEndpoint(url: tailnet, transport: .tailnetHttps)))
        let r3 = await customFallback.refreshSelection()
        XCTAssertEqual(r3, ResolvedEndpoint(url: tailnet, transport: .tailnetHttps))
    }

    func testPairingPayloadAndDeepLinkRouting() throws {
        let parsedJson = try PairingPayload.parse(#"{"url":"https://router.tailnet.example.ts.net","token":"llk_test_qr_123"}"#)
        XCTAssertEqual(parsedJson.token, "llk_test_qr_123")
        XCTAssertEqual(parsedJson.endpoint.scheme, "https")

        let parsedUrl = try PairingPayload.parse("openlinklan://pair?url=http%3A%2F%2F192.168.43.1%3A9090&token=llk_test_uri")
        XCTAssertEqual(parsedUrl.endpoint, EndpointPolicy.wifiURL)
        XCTAssertEqual(parsedUrl.token, "llk_test_uri")

        let tailnetDefault = URL(string: "https://router.tailnet.example.ts.net")!
        XCTAssertEqual(try PairingPayload.parse("openlinklan://pair?token=llk_token_only", defaultEndpoint: tailnetDefault).endpoint, tailnetDefault)
        XCTAssertEqual(try PairingPayload.parse("openlinklan://pair?host=router.tailnet.example.ts.net&token=llk_host_only").endpoint.absoluteString, "https://router.tailnet.example.ts.net")
        XCTAssertEqual(try PairingPayload.parse("openlinklan://pair?host=router.ts.example&token=llk_ts").endpoint.absoluteString, "https://router.ts.example")
        XCTAssertThrowsError(try PairingPayload.parse("openlinklan://pair?url=http%3A%2F%2F100.64.0.42%3A9090&token=bad"))
    }

    func testLoginCookieAndOriginPropagateToCreateToken() async throws {
        let requests = Locked<[URLRequest]>([])
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            requests.withLock { $0.append(request) }
            switch request.url?.path {
            case "/api/auth/login":
                return (httpResponse(request.url!, headers: ["Set-Cookie": "linklan_session=sess_abc123; HttpOnly; SameSite=Strict; Path=/"]), Data(#"{"authenticated":true}"#.utf8))
            case "/api/auth/tokens":
                XCTAssertEqual(request.value(forHTTPHeaderField: "Cookie"), "linklan_session=sess_abc123")
                XCTAssertEqual(request.value(forHTTPHeaderField: "Origin"), "http://192.168.43.1:9090")
                XCTAssertNil(request.value(forHTTPHeaderField: "Authorization"))
                return (httpResponse(request.url!, status: 201), Data(#"{"id":"tok_1","label":"iOS","token":"llk_issued_123","qr_payload":"openlinklan://pair?token=llk_issued_123"}"#.utf8))
            default:
                let ota = #"{"active_slot":"a","channel":"stable","current_version":"1.0.0","current_build_seq":42,"pending_version":"1.0.1","trial_active":true,"trial_seconds_remaining":60,"trial_status":"running","boot_stub_version":1,"min_boot_stub_version":1,"boot_stub_update_required":false,"last_rollback_reason":null}"#
                return (httpResponse(request.url!, status: 202), Data(ota.utf8))
            }
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(initialToken: "stale_token"), protocolClasses: [MockURLProtocol.self])
        let loginResp = try await client.login(password: "example-password")
        XCTAssertTrue(loginResp.authenticated)
        let created = try await client.createToken(label: "iOS")
        XCTAssertEqual(created.token, "llk_issued_123")
        let ota = try await client.applyOta(OtaApplyRequest(channel: .stable, version: "1.0.1", buildSeq: 43))
        XCTAssertEqual(ota.pendingVersion, "1.0.1")

        let last = requests.current.last
        XCTAssertEqual(last?.value(forHTTPHeaderField: "Authorization"), "Bearer llk_issued_123")
        XCTAssertNil(last?.value(forHTTPHeaderField: "Cookie"))
        XCTAssertEqual(last?.value(forHTTPHeaderField: "Idempotency-Key")?.count, 36)
        XCTAssertEqual(last?.value(forHTTPHeaderField: "X-Idempotency-Key")?.count, 36)
    }

    @MainActor
    func testAppSessionEndpointsAndDeepLink() async {
        XCTAssertTrue(DemoMode.isRunningUnderXCTest)
        let demo = AppSession()
        XCTAssertTrue(demo.isDemoMode)
        demo.handleDeepLink(URL(string: "openlinklan://sms/thr_001")!)
        XCTAssertEqual(demo.selectedTab, .internet)
        XCTAssertEqual(demo.internetSubTab, .smsInbox)
        XCTAssertEqual(demo.pendingSmsThreadId, "thr_001")

        let tailnet = URL(string: "https://router.tailnet.example.ts.net")!
        let stubHandler: MockURLProtocol.Handler = { req in
            (httpResponse(req.url!, status: 404), Data(#"{"code":"not_found","message":"stub","retryable":false,"details":null}"#.utf8))
        }
        MockURLProtocol.setHandler(forHost: tailnet.host!, handler: stubHandler)
        MockURLProtocol.setHandler(forHost: "192.168.43.1", handler: stubHandler)
        defer {
            MockURLProtocol.removeHandler(forHost: tailnet.host!)
            MockURLProtocol.removeHandler(forHost: "192.168.43.1")
        }
        for (saved, expected, expectedTransport) in [
            (tailnet as URL?, tailnet, EndpointTransportKind.tailnetHttps),
            (nil, EndpointPolicy.wifiURL, EndpointTransportKind.wifiSoftAp),
        ] {
            let session = AppSession(
                demoMode: false,
                tokenStore: InMemoryTokenStore(initialToken: "llk_demo_token", initialEndpoint: saved),
                prober: StubProber(reachable: [expected.absoluteString]),
                protocolClasses: [MockURLProtocol.self]
            )
            await session.bootstrap()
            XCTAssertEqual(session.endpoint, ResolvedEndpoint(url: expected, transport: expectedTransport))
            let clientURL = await session.client.currentBaseURL()
            XCTAssertEqual(clientURL, expected)
            session.discovery.stopMonitoring()
            session.sseClient?.stop()
        }

        let reauth = AppSession(
            demoMode: false,
            tokenStore: InMemoryTokenStore(initialToken: "llk_demo_token"),
            prober: StubProber(reachable: [EndpointPolicy.wifiURL.absoluteString]),
            protocolClasses: [MockURLProtocol.self]
        )
        let before = reauth.reloadGeneration
        await reauth.completeReauth()
        XCTAssertEqual(reauth.reloadGeneration, before + 1)
        reauth.discovery.stopMonitoring()
        reauth.sseClient?.stop()
    }

    func testDeleteSmsBuildsProperQueryItemsWithoutEncodedQuestionMark() async throws {
        let requests = Locked<[URLRequest]>([])
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            requests.withLock { $0.append(request) }
            return (httpResponse(request.url!), Data(#"{"deleted_count":1}"#.utf8))
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(initialToken: "llk_demo_token"), protocolClasses: [MockURLProtocol.self])
        let d1 = try await client.deleteSms(threadId: "thr_001")
        XCTAssertEqual(d1.deletedCount, 1)
        let d2 = try await client.deleteSms(threadId: "thr 1+2", messageId: "msg/a&b=c")
        XCTAssertEqual(d2.deletedCount, 1)

        let captured = requests.current
        XCTAssertEqual(captured.count, 2)
        XCTAssertEqual(captured[0].httpMethod, "DELETE")
        XCTAssertEqual(captured[0].url?.query, "thread_id=thr_001")
        XCTAssertFalse(captured[0].url?.absoluteString.contains("%3F") ?? true)
        XCTAssertEqual(captured[1].url?.query, "thread_id=thr%201%2B2&message_id=msg%2Fa%26b%3Dc")
    }

    func testTailscaleCleartextURLProtocolMatchingAndWireHelpers() throws {
        XCTAssertFalse(TailscaleCleartextURLProtocol.canInit(with: URLRequest(url: URL(string: "http://router.ts.example:9090/api/health")!)))
        XCTAssertFalse(TailscaleCleartextURLProtocol.canInit(with: URLRequest(url: URL(string: "https://router.ts.example/api/health")!)))
        XCTAssertFalse(TailscaleCleartextURLProtocol.canInit(with: URLRequest(url: URL(string: "http://192.168.43.1:9090/api/health")!)))
        XCTAssertFalse(TailscaleCleartextURLProtocol.canInit(with: URLRequest(url: URL(string: "http://example.com:9090/api/health")!)))

        var req = URLRequest(url: URL(string: "http://router.ts.example:9090/api/sms?thread_id=thr_1")!)
        req.httpMethod = "POST"
        let bodyBytes = Data(#"{"password":"secret"}"#.utf8)
        req.httpBodyStream = InputStream(data: bodyBytes)
        let serialized = String(decoding: TailscaleCleartextURLProtocol.serializeRequest(req), as: UTF8.self)
        XCTAssertTrue(serialized.hasPrefix("POST /api/sms?thread_id=thr_1 HTTP/1.1\r\n"))
        XCTAssertTrue(serialized.contains("Host: router.ts.example:9090\r\n"))
        XCTAssertTrue(serialized.contains("Accept-Encoding: identity\r\n"))
        XCTAssertTrue(serialized.contains("Content-Length: \(bodyBytes.count)\r\n"))
        XCTAssertTrue(serialized.hasSuffix("\r\n\r\n{\"password\":\"secret\"}"))

        var gzipReq = URLRequest(url: URL(string: "http://router.ts.example:9090/api/status")!)
        gzipReq.setValue("gzip, deflate", forHTTPHeaderField: "Accept-Encoding")
        let gzipSerialized = String(decoding: TailscaleCleartextURLProtocol.serializeRequest(gzipReq), as: UTF8.self)
        XCTAssertFalse(gzipSerialized.contains("gzip"))
        XCTAssertTrue(gzipSerialized.contains("Accept-Encoding: identity\r\n"))

        let rawHead = Data("HTTP/1.1 401 Unauthorized\r\nSet-Cookie: linklan_session=abc; Path=/\r\nTransfer-Encoding: chunked\r\n".utf8)
        let parsed = try XCTUnwrap(TailscaleCleartextURLProtocol.ParsedResponseHead.parse(data: rawHead, url: req.url!))
        XCTAssertEqual(parsed.response.statusCode, 401)
        XCTAssertTrue(parsed.isChunked)
        XCTAssertEqual(parsed.response.value(forHTTPHeaderField: "Set-Cookie"), "linklan_session=abc; Path=/")

        var decoder = TailscaleCleartextURLProtocol.ChunkedBodyDecoder()
        let out = try decoder.feed(Data("7\r\n: ping\n".utf8)) + decoder.feed(Data("\r\n5\r\nhello\r\n0\r\n\r\n".utf8))
        XCTAssertEqual(String(decoding: out, as: UTF8.self), ": ping\nhello")
        XCTAssertTrue(decoder.isComplete)
    }

    @MainActor
    func testEndpointDiscoveryEarlyExitsAndDeduplicatesConcurrentRefreshes() async {
        actor SlowProber: EndpointProbing {
            var calls = 0
            func isReachable(_ url: URL) async -> Bool {
                calls += 1
                if url == EndpointPolicy.usbURL {
                    try? await Task.sleep(for: .milliseconds(20))
                    return true
                }
                try? await Task.sleep(for: .milliseconds(400))
                return false
            }
            func callCount() -> Int { calls }
        }
        let prober = SlowProber()
        let discovery = EndpointDiscovery(prober: prober, tailscaleEndpoint: URL(string: "https://router.tailnet.example.ts.net")!)
        let start = Date()
        async let r1 = discovery.refreshSelection()
        async let r2 = discovery.refreshSelection()
        let (a, b) = await (r1, r2)
        let elapsed = Date().timeIntervalSince(start)
        XCTAssertEqual(a, ResolvedEndpoint(url: EndpointPolicy.usbURL, transport: .usbRndis))
        XCTAssertEqual(b, a)
        XCTAssertLessThan(elapsed, 0.25)
        let count = await prober.callCount()
        XCTAssertEqual(count, discovery.candidateList().count)
    }

    func testAgentClientCachesCoalescesAndInvalidatesOnMutationAnd401() async throws {
        let hits = Locked<Int>(0)
        let statusCode = Locked<Int>(200)
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            hits.withLock { $0 += 1 }
            let code = statusCode.current
            if code == 401 {
                return (httpResponse(request.url!, status: 401), Data(#"{"code":"unauthorized","message":"nope","retryable":false,"details":null}"#.utf8))
            }
            if request.httpMethod == "PUT" {
                return (httpResponse(request.url!), Data(#"{"otp_overlay_enabled":false,"stealth":true,"brightness":128,"screen_timeout_s":60}"#.utf8))
            }
            return (httpResponse(request.url!), Data(#"{"otp_overlay_enabled":true,"stealth":false,"brightness":128,"screen_timeout_s":60}"#.utf8))
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(initialToken: "llk_cache_test"), protocolClasses: [MockURLProtocol.self])
        async let a = client.fetchLcdSettings()
        async let b = client.fetchLcdSettings()
        let (r1, r2) = try await (a, b)
        XCTAssertEqual(r1, r2)
        XCTAssertEqual(hits.current, 1)

        _ = try await client.fetchLcdSettings()
        XCTAssertEqual(hits.current, 1)

        _ = try await client.updateLcdSettings(LcdSettingsUpdateRequest(otpOverlayEnabled: false, stealth: true, brightness: 128, screenTimeoutS: 60))
        XCTAssertEqual(hits.current, 2)

        _ = try await client.fetchLcdSettings()
        XCTAssertEqual(hits.current, 3)

        statusCode.withLock { $0 = 401 }
        do {
            _ = try await client.fetchLcdSettings(forceRefresh: true)
            XCTFail("Expected unauthorized")
        } catch AgentClientError.unauthorized {}
        statusCode.withLock { $0 = 200 }
        _ = try await client.fetchLcdSettings()
        XCTAssertEqual(hits.current, 5)
    }

    func testAgentClientScopedInvalidationPreservesEuiccAcrossTelemetryAndSms() async throws {
        let euiccHits = Locked<Int>(0)
        let smsHits = Locked<Int>(0)
        let telemetryHits = Locked<Int>(0)
        MockURLProtocol.setHandler(forHost: "192.168.43.1") { request in
            switch request.url?.path {
            case "/api/esim/euicc":
                euiccHits.withLock { $0 += 1 }
                guard let body = try? TestFixtures.data("esim-euicc.json") else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                return (httpResponse(request.url!), body)
            case "/api/sms", "/api/sms/read":
                smsHits.withLock { $0 += 1 }
                guard let body = try? TestFixtures.data("sms-threads.json") else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                return (httpResponse(request.url!), body)
            case "/api/telemetry/ingest":
                telemetryHits.withLock { $0 += 1 }
                return (httpResponse(request.url!), Data(#"{"enabled":false,"accepted_spans":0,"accepted_logs":0,"dropped":0}"#.utf8))
            default:
                let body = #"{"ok":true,"iccid":"8901000000000000000F","refresh_required":true,"message":"ok"}"#
                return (httpResponse(request.url!), Data(body.utf8))
            }
        }
        defer { MockURLProtocol.removeHandler(forHost: "192.168.43.1") }

        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(initialToken: "llk_scope_test"), protocolClasses: [MockURLProtocol.self])
        _ = try await client.fetchEuicc()
        _ = try await client.fetchSmsThreads()
        XCTAssertEqual(euiccHits.current, 1)
        XCTAssertEqual(smsHits.current, 1)

        _ = try await client.ingestClientTelemetry(ClientTelemetryBatch(source: .ios, appVersion: "1.0.0", spans: [], logs: []))
        _ = try await client.fetchEuicc()
        XCTAssertEqual(telemetryHits.current, 1)
        XCTAssertEqual(euiccHits.current, 1)

        _ = try await client.markSmsRead(threadId: "thr_001")
        _ = try await client.fetchEuicc()
        _ = try await client.fetchSmsThreads()
        XCTAssertEqual(euiccHits.current, 1)
        XCTAssertEqual(smsHits.current, 3)

        _ = try await client.enableEsimProfile(iccid: "8901000000000000000F")
        _ = try await client.fetchEuicc()
        XCTAssertEqual(euiccHits.current, 2)
    }

    func testForceRefreshGetInvalidatedMidFlightDoesNotOverwriteCache() async throws {
        DeferredEuiccURLProtocol.reset()
        let client = AgentClient(baseURL: EndpointPolicy.wifiURL, tokenStore: InMemoryTokenStore(initialToken: "llk_force_test"), protocolClasses: [DeferredEuiccURLProtocol.self])
        let staleFetch = Task { try await client.fetchEuicc(forceRefresh: true) }
        await DeferredEuiccURLProtocol.waitForFirstEuicc()
        _ = try await client.enableEsimProfile(iccid: "8901000000000000000F")
        DeferredEuiccURLProtocol.releaseFirstEuicc()
        _ = try await staleFetch.value
        _ = try await client.fetchEuicc()
        XCTAssertEqual(DeferredEuiccURLProtocol.euiccHits.current, 2)
    }

    func testSmdpClientBundlesFiveGsmaRootAnchors() {
        XCTAssertEqual(SmdpClient.bundledGsmaAnchorCount, 5)
    }

    func testSmdpClientCellularFallbackTriggersOnlyOnTransportErrors() async throws {
        XCTAssertTrue(SmdpClient.shouldFallbackToCellular(for: URLError(.notConnectedToInternet)))
        XCTAssertTrue(SmdpClient.shouldFallbackToCellular(for: URLError(.timedOut)))
        XCTAssertTrue(SmdpClient.shouldFallbackToCellular(for: URLError(.cannotFindHost)))
        XCTAssertFalse(SmdpClient.shouldFallbackToCellular(for: URLError(.serverCertificateUntrusted)))
        XCTAssertFalse(SmdpClient.shouldFallbackToCellular(for: URLError(.secureConnectionFailed)))
        XCTAssertFalse(SmdpClient.shouldFallbackToCellular(for: URLError(.cancelled)))
        XCTAssertFalse(SmdpClient.shouldFallbackToCellular(for: CancellationError()))

        let mode = Locked<URLError.Code>(.notConnectedToInternet)
        let fallbackHits = Locked<Int>(0)
        MockURLProtocol.setHandler(forHost: "fallback.smdp.example") { _ in
            throw URLError(mode.current)
        }
        defer { MockURLProtocol.removeHandler(forHost: "fallback.smdp.example") }

        let client = SmdpClient(
            protocolClasses: [MockURLProtocol.self],
            cellularFallback: { req, _ in
                fallbackHits.withLock { $0 += 1 }
                let body = #"{"header":{"functionExecutionStatus":{"status":"Executed-Success"}},"transactionId":"0011","serverSigned1":"MA==","serverSignature1":"XzcA","euiccCiPKIdToBeUsed":"BAA=","serverCertificate":"MA=="}"#
                return (Data(body.utf8), httpResponse(req.url!))
            }
        )
        let resp = try await client.initiateAuthentication(
            smdpHost: "fallback.smdp.example",
            req: SmdpInitiateAuthRequest(euiccChallenge: "AQ==", euiccInfo1: "Ag==", smdpAddress: "fallback.smdp.example")
        )
        XCTAssertEqual(resp.transactionId, "0011")
        XCTAssertEqual(fallbackHits.current, 1)

        mode.withLock { $0 = .serverCertificateUntrusted }
        do {
            _ = try await client.initiateAuthentication(
                smdpHost: "fallback.smdp.example",
                req: SmdpInitiateAuthRequest(euiccChallenge: "AQ==", euiccInfo1: "Ag==", smdpAddress: "fallback.smdp.example")
            )
            XCTFail("Expected TLS error not to fall back to cellular")
        } catch let error as URLError {
            XCTAssertEqual(error.code, .serverCertificateUntrusted)
        }
        XCTAssertEqual(fallbackHits.current, 1)
    }

    func testWave2ModemAndEsimEndpointsInDemoMode() async throws {
        let client = AgentClient(demoMode: true)
        let plmn = try await client.selectPlmn(PlmnSelectRequest(mode: .manual, mccMnc: "00102", rat: "LTE"))
        XCTAssertTrue(plmn.ok)
        XCTAssertEqual(plmn.mode, .manual)

        let autoPlmn = try await client.selectPlmn(PlmnSelectRequest(mode: .auto))
        XCTAssertEqual(autoPlmn.mode, .auto)

        _ = try await client.setModemBands(SetModemBandsRequest(lteBands: [1], nrBands: [78]))
        let resetBands = try await client.resetModemBands()
        XCTAssertTrue(resetBands.lteBands.filter(\.supported).allSatisfy(\.enabled))

        let defaults = try await client.resetModemDefaults()
        XCTAssertTrue(defaults.ok)
        XCTAssertEqual(defaults.nrMode, .saNsa)
        XCTAssertFalse(defaults.cellLock.locked)

        let added = try await client.saveApn(UpdateApnRequest(
            id: nil,
            name: "Demo Extra",
            apn: "extra.apn",
            user: "demo",
            password: "secret",
            authType: 1,
            proxy: "127.0.0.1",
            port: 8080,
            mcc: "001",
            mnc: "01"
        ))
        let created = try XCTUnwrap(added.apns.last)
        XCTAssertEqual(created.hasPassword, true)
        let deleted = try await client.deleteApn(id: created.id)
        XCTAssertFalse(deleted.apns.contains(where: { $0.id == created.id }))

        let euicc = try await client.fetchEuicc()
        XCTAssertNotNil(euicc.euiccInfo2?.svn)

        let cancel = try await client.cancelEsimDownload()
        XCTAssertTrue(cancel.cancelled)
    }
}

private final class DeferredEuiccURLProtocol: URLProtocol, @unchecked Sendable {
    static let euiccHits = Locked<Int>(0)
    private static let entered = Locked<CheckedContinuation<Void, Never>?>(nil)
    private static let pending = Locked<(@Sendable () -> Void)?>(nil)
    private static let didEnter = Locked<Bool>(false)

    static func reset() {
        euiccHits.withLock { $0 = 0 }
        entered.withLock { $0 = nil }
        pending.withLock { $0 = nil }
        didEnter.withLock { $0 = false }
    }

    static func waitForFirstEuicc() async {
        await withCheckedContinuation { cont in
            let already = didEnter.withLock { flag -> Bool in
                if flag { return true }
                entered.withLock { $0 = cont }
                return false
            }
            if already { cont.resume() }
        }
    }

    static func releaseFirstEuicc() {
        pending.withLock { cb -> (@Sendable () -> Void)? in
            let current = cb
            cb = nil
            return current
        }?()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url else { return }
        if url.path == "/api/esim/euicc" {
            let hit = Self.euiccHits.withLock { count -> Int in
                count += 1
                return count
            }
            if hit == 1 {
                let finish: @Sendable () -> Void = {
                    let data = (try? TestFixtures.data("esim-euicc.json")) ?? Data()
                    self.client?.urlProtocol(self, didReceive: httpResponse(url), cacheStoragePolicy: .notAllowed)
                    self.client?.urlProtocol(self, didLoad: data)
                    self.client?.urlProtocolDidFinishLoading(self)
                }
                Self.pending.withLock { $0 = finish }
                let cont = Self.didEnter.withLock { flag -> CheckedContinuation<Void, Never>? in
                    flag = true
                    return Self.entered.withLock { c -> CheckedContinuation<Void, Never>? in
                        let saved = c
                        c = nil
                        return saved
                    }
                }
                cont?.resume()
                return
            }
            let data = (try? TestFixtures.data("esim-euicc.json")) ?? Data()
            client?.urlProtocol(self, didReceive: httpResponse(url), cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        let body = Data(#"{"ok":true,"iccid":"8901000000000000000F","refresh_required":true,"message":"ok"}"#.utf8)
        client?.urlProtocol(self, didReceive: httpResponse(url), cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
