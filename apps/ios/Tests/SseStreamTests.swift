import XCTest
@testable import OpenLinklan

final class SseStreamTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let baseURL = URL(string: "http://127.0.0.1:9090")!

    func testGoldenSseFixturesOneByteChunked() throws {
        for (fileName, expectedEvents) in [("telemetry-and-heartbeat.txt", 4), ("esim-download-progress.txt", 5), ("sms-otp-and-ota.txt", 7)] {
            var parser = SseFrameParser()
            var frames: [SseFrame] = []
            for byte in try TestFixtures.data(fileName, subdirectory: "fixtures/sse") {
                frames.append(contentsOf: parser.feed([byte]))
            }
            frames.append(contentsOf: parser.finish())
            let eventFrames = frames.filter { !$0.isCommentPing && $0.data != nil }
            XCTAssertEqual(eventFrames.count, expectedEvents, "Unexpected event count for \(fileName)")
            XCTAssertFalse(frames.filter(\.isCommentPing).isEmpty)
            var sawWanState = false
            var sawControlsEvent = false
            var sawRouterAlert = false
            for frame in eventFrames {
                let decoded = try decoder.decode(SseEvent.self, from: try XCTUnwrap(frame.data?.data(using: .utf8)))
                if case .unknown(let typeName) = decoded { XCTFail("Unexpected unknown SSE event \(typeName)") }
                if case .wanState = decoded { sawWanState = true }
                if case .controlsEvent = decoded { sawControlsEvent = true }
                if case .routerAlert = decoded { sawRouterAlert = true }
            }
            if fileName == "sms-otp-and-ota.txt" {
                XCTAssertTrue(sawWanState, "Expected WanState frame in sms-otp-and-ota.txt")
                XCTAssertTrue(sawControlsEvent, "Expected ControlsEvent frame in sms-otp-and-ota.txt")
                XCTAssertTrue(sawRouterAlert, "Expected RouterAlert frame in sms-otp-and-ota.txt")
            }
        }
    }

    func testSplitMultibyteUtf8CrlfAndLaggedComment() {
        let bytes = Array("id: 42\r\nevent: Telemetry\r\ndata: {\"marker\":\"53.6°C\"}\r\n\r\n".utf8)
        var parser = SseFrameParser()
        var frames: [SseFrame] = []
        for idx in stride(from: 0, to: bytes.count, by: 2) {
            frames.append(contentsOf: parser.feed(bytes[idx..<min(idx + 2, bytes.count)]))
        }
        frames.append(contentsOf: parser.finish())
        XCTAssertEqual(frames.first?.id, "42")
        XCTAssertEqual(frames.first?.event, "Telemetry")
        XCTAssertEqual(frames.first?.data, "{\"marker\":\"53.6°C\"}")

        var p2 = SseFrameParser()
        let comments = p2.feed(Data(": ping\n\n: lagged 14\n\n".utf8)) + p2.finish()
        XCTAssertEqual(comments.count, 2)
        XCTAssertFalse(comments[0].isLaggedComment)
        XCTAssertTrue(comments[1].isLaggedComment)
    }

    @MainActor
    func testSseClientHaltsOn401AndSendsLastEventIdOnReconnect() async throws {
        let seen = Locked<[(String?, String?)]>([])
        let ssePayload = try TestFixtures.data("telemetry-and-heartbeat.txt", subdirectory: "fixtures/sse")
        MockURLProtocol.setHandler(forHost: "127.0.0.1:9090") { req in
            let attempt = seen.withLock { arr -> Int in
                arr.append((req.value(forHTTPHeaderField: "Last-Event-ID"), req.value(forHTTPHeaderField: "Authorization")))
                return arr.count
            }
            return attempt == 1
                ? (httpResponse(req.url!, headers: ["Content-Type": "text/event-stream"]), ssePayload)
                : (httpResponse(req.url!, status: 401), Data())
        }
        defer { MockURLProtocol.removeHandler(forHost: "127.0.0.1:9090") }

        let events = Locked<[SseEvent]>([])
        let client = SseStreamClient(
            tokenStore: InMemoryTokenStore(initialToken: "test-token"),
            protocolClasses: [MockURLProtocol.self],
            heartbeatTimeout: .seconds(5),
            baseRetryDelaySeconds: 0.05,
            onEvent: { event in events.withLock { $0.append(event) } }
        )
        client.start(baseURL: baseURL)
        for _ in 0..<50 where client.state != .unauthorized { try await Task.sleep(for: .milliseconds(30)) }
        XCTAssertEqual(client.state, .unauthorized)
        XCTAssertEqual(seen.current.count, 2)
        XCTAssertNil(seen.current[0].0)
        XCTAssertEqual(seen.current[1].0, "4")
        XCTAssertEqual(seen.current[0].1, "Bearer test-token")
        XCTAssertEqual(events.current.count, 4)
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(seen.current.count, 2, "401 must halt reconnect loop")
        client.stop()
    }

    @MainActor
    func testSseScenePhaseWatchdogAndOfflineRecovery() async throws {
        let refreshed = Locked(false)
        MockURLProtocol.setHandler(forHost: "127.0.0.1:9090") {
            (httpResponse($0.url!, headers: ["Content-Type": "text/event-stream"]), Data(": ping\n\n".utf8))
        }
        defer { MockURLProtocol.removeHandler(forHost: "127.0.0.1:9090") }

        let client = SseStreamClient(
            tokenStore: InMemoryTokenStore(),
            protocolClasses: [MockURLProtocol.self],
            heartbeatTimeout: .seconds(5),
            baseRetryDelaySeconds: 0.5,
            onEvent: { _ in },
            onForegroundRefresh: { refreshed.withLock { $0 = true } }
        )
        client.start(baseURL: baseURL)
        try await Task.sleep(for: .milliseconds(50))
        client.handleScenePhase(.background)
        XCTAssertEqual(client.state, .paused)
        client.handleScenePhase(.active)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(refreshed.current)
        client.stop()

        let observed = Locked<[SseConnectionState]>([])
        let silent = SseStreamClient(tokenStore: InMemoryTokenStore(), protocolClasses: [SilentStreamURLProtocol.self], heartbeatTimeout: .milliseconds(120), baseRetryDelaySeconds: 0.2, onEvent: { _ in })
        silent.start(baseURL: baseURL)
        for _ in 0..<40 {
            observed.withLock { $0.append(silent.state) }
            if silent.state == .stale { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertTrue(observed.current.contains(.stale))
        silent.stop()

        let recovery = SseStreamClient(tokenStore: InMemoryTokenStore(), protocolClasses: [MockURLProtocol.self], heartbeatTimeout: .seconds(5), baseRetryDelaySeconds: 0.1, onEvent: { _ in })
        recovery.start(baseURL: URL(string: "http://example.com:9090")!)
        for _ in 0..<20 where recovery.state != .offline { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(recovery.state, .offline)
        recovery.updateBaseURL(baseURL)
        for _ in 0..<30 where recovery.state != .live { try await Task.sleep(for: .milliseconds(25)) }
        XCTAssertEqual(recovery.state, .live)
        recovery.stop()
    }

    @MainActor
    func testSseLaggedAndDecodeFailureTriggerRefresh() async throws {
        for payload in [": lagged 12\n\n", "id: 9\nevent: Telemetry\ndata: {\"type\":\"Telemetry\",\"data\":{\"broken\":true}}\n\n"] {
            let count = Locked(0)
            MockURLProtocol.setHandler(forHost: "127.0.0.1:9090") { req in
                let n = count.withLock { $0 += 1; return $0 }
                return n == 1
                    ? (httpResponse(req.url!, headers: ["Content-Type": "text/event-stream"]), Data(payload.utf8))
                    : (httpResponse(req.url!, status: 401), Data())
            }
            defer { MockURLProtocol.removeHandler(forHost: "127.0.0.1:9090") }

            let refreshed = Locked(false)
            let events = Locked<[SseEvent]>([])
            let client = SseStreamClient(
                tokenStore: InMemoryTokenStore(initialToken: "test-token"),
                protocolClasses: [MockURLProtocol.self],
                heartbeatTimeout: .seconds(5),
                baseRetryDelaySeconds: 0.05,
                onEvent: { event in events.withLock { $0.append(event) } },
                onForegroundRefresh: { refreshed.withLock { $0 = true } }
            )
            client.start(baseURL: baseURL)
            for _ in 0..<50 where client.state != .unauthorized || !refreshed.current {
                try await Task.sleep(for: .milliseconds(25))
            }
            XCTAssertTrue(refreshed.current)
            XCTAssertEqual(events.current.count, 0)
            client.stop()
        }
    }

    @MainActor
    func testTelemetryStoreRetainsEsimProgressAndServingCellFields() throws {
        let store = TelemetryStore(hydrated: nil)
        let services = ServicesStore(isDemoMode: true, hydrated: nil)
        let liveActivity = LiveActivityCoordinator()

        let progressJson = #"{"type":"EsimProgress","data":{"timestamp":"2026-12-17T09:42:08.115Z","session_id":"esim_sess_01","active":true,"phase":"installing","step":4,"total_steps":5,"phase_label":"Writing BoundProfilePackage (80 E2)","iccid_masked":"8901...5678","error_message":null}}"#
        let progressEvent = try decoder.decode(SseEvent.self, from: Data(progressJson.utf8))
        store.apply(event: progressEvent, servicesStore: services, liveActivity: liveActivity)

        XCTAssertEqual(store.lastEsimProgress?.phase, .installing)
        XCTAssertEqual(store.lastEsimProgress?.active, true)
        XCTAssertEqual(store.lastEsimProgress?.step, 4)
        XCTAssertEqual(store.lastEsimProgress?.totalSteps, 5)
        XCTAssertEqual(store.lastEsimProgress?.phaseLabel, "Writing BoundProfilePackage (80 E2)")
        XCTAssertEqual(store.lastEsimProgress?.iccidMasked, "8901...5678")

        let telJson = #"{"type":"Telemetry","data":{"timestamp":"2026-12-17T09:41:18.420Z","dl_mbps":120.5,"ul_mbps":25.0,"rsrp":-84,"sinr":16,"rsrq":-9,"rssi":-65,"signal_quality":"strong","ca_summary":"n78","primary_band":"n78","carrier_name":"TestCarrier","network_mode":"5G NR SA","event_marker":null,"serving_pci":215,"serving_arfcn":632628,"serving_rat":78,"lte_rsrp":-92,"lte_sinr":10,"nr_rsrp":-84,"nr_sinr":16}}"#
        let telEvent = try decoder.decode(SseEvent.self, from: Data(telJson.utf8))
        store.apply(event: telEvent, servicesStore: services, liveActivity: liveActivity)

        XCTAssertEqual(store.status.servingPci, 215)
        XCTAssertEqual(store.status.servingArfcn, 632628)
        XCTAssertEqual(store.status.lteRsrp, -92)
        XCTAssertEqual(store.status.nrRsrp, -84)
        XCTAssertEqual(store.status.nrSinr, 16)
    }
}

private final class SilentStreamURLProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        client?.urlProtocol(self, didReceive: httpResponse(request.url!, headers: ["Content-Type": "text/event-stream"]), cacheStoragePolicy: .notAllowed)
    }
    override func stopLoading() {}
}
