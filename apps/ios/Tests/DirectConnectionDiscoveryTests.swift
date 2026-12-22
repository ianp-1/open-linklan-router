import XCTest
@testable import OpenLinklan

private final class StubLocalInterfaceProvider: LocalInterfaceProviding, @unchecked Sendable {
    private let storage: Locked<[LocalInterfaceAddress]>

    init(_ interfaces: [LocalInterfaceAddress]) {
        self.storage = Locked(interfaces)
    }

    func set(_ interfaces: [LocalInterfaceAddress]) {
        storage.withLock { $0 = interfaces }
    }

    func activeLocalIPv4Interfaces() -> [LocalInterfaceAddress] {
        storage.current
    }
}

private final class PriorityRecordingProber: EndpointProbing, @unchecked Sendable {
    struct ProbeCall: Sendable, Equatable {
        var url: URL
        var priority: EndpointProbePriority
    }

    private let callsStorage = Locked<[ProbeCall]>([])
    private let reachableStorage: Locked<Set<String>>
    private let delaysMs: [String: UInt64]

    init(reachable: Set<String>, delaysMs: [String: UInt64] = [:]) {
        self.reachableStorage = Locked(reachable)
        self.delaysMs = delaysMs
    }

    func setReachable(_ reachable: Set<String>) {
        reachableStorage.withLock { $0 = reachable }
    }

    var calls: [ProbeCall] { callsStorage.current }

    func isReachable(_ url: URL) async -> Bool {
        await isReachable(url, priority: .remote)
    }

    func isReachable(_ url: URL, priority: EndpointProbePriority) async -> Bool {
        callsStorage.withLock { $0.append(ProbeCall(url: url, priority: priority)) }
        if let ms = delaysMs[url.absoluteString] {
            try? await Task.sleep(for: .milliseconds(ms))
        }
        return reachableStorage.current.contains(url.absoluteString)
    }
}

final class DirectConnectionDiscoveryTests: XCTestCase {
    func testDirectRouterCandidatesExtractsAndOrdersLinklanSubnets() {
        let interfaces = [
            LocalInterfaceAddress(name: "lo0", ipv4: "127.0.0.1"),
            LocalInterfaceAddress(name: "utun3", ipv4: "192.168.43.5"),
            LocalInterfaceAddress(name: "pdp_ip0", ipv4: "192.168.44.9"),
            LocalInterfaceAddress(name: "en0", ipv4: "10.0.1.50"),
            LocalInterfaceAddress(name: "en1", ipv4: "192.168.1.20"),
            LocalInterfaceAddress(name: "en0", ipv4: "192.168.45.18"),
            LocalInterfaceAddress(name: "en2", ipv4: "192.168.43.42"),
            LocalInterfaceAddress(name: "en3", ipv4: "192.168.43.43"),
            LocalInterfaceAddress(name: "en4", ipv4: "192.168.42.99"),
            LocalInterfaceAddress(name: "en5", ipv4: "192.168.49.254"),
            LocalInterfaceAddress(name: "en6", ipv4: "192.168.50.10"),
        ]

        let candidates = EndpointPolicy.directRouterCandidates(from: interfaces)
        XCTAssertEqual(
            candidates,
            [
                ResolvedEndpoint(url: URL(string: "http://192.168.42.1:9090")!, transport: .usbRndis),
                ResolvedEndpoint(url: URL(string: "http://192.168.43.1:9090")!, transport: .wifiSoftAp),
                ResolvedEndpoint(url: URL(string: "http://192.168.45.1:9090")!, transport: .wifiSoftAp),
                ResolvedEndpoint(url: URL(string: "http://192.168.49.1:9090")!, transport: .wifiSoftAp),
            ]
        )
    }

    @MainActor
    func testDiscoveryPrefersAttachedDirectOverTailscaleWithAttachedPriority() async {
        let remoteURL = URL(string: "https://router.tailnet.example.ts.net")!
        let relocated = URL(string: "http://192.168.45.1:9090")!
        let interfaces = StubLocalInterfaceProvider([
            LocalInterfaceAddress(name: "en0", ipv4: "192.168.45.20"),
        ])
        let prober = PriorityRecordingProber(
            reachable: [relocated.absoluteString, remoteURL.absoluteString],
            delaysMs: [
                relocated.absoluteString: 80,
                remoteURL.absoluteString: 5,
            ]
        )
        let discovery = EndpointDiscovery(
            prober: prober,
            tailscaleEndpoint: remoteURL,
            interfaceProvider: interfaces
        )

        let prioritized = discovery.prioritizedCandidates()
        XCTAssertEqual(
            prioritized.first,
            ProbeCandidate(
                endpoint: ResolvedEndpoint(url: relocated, transport: .wifiSoftAp),
                priority: .directAttached
            )
        )
        XCTAssertEqual(discovery.activeEndpoint.url, relocated)
        XCTAssertTrue(discovery.activeEndpoint.transport.isDirect)

        let selected = await discovery.refreshSelection()
        XCTAssertEqual(selected, ResolvedEndpoint(url: relocated, transport: .wifiSoftAp))
        XCTAssertEqual(
            prober.calls.first(where: { $0.url == relocated })?.priority,
            .directAttached
        )
        XCTAssertEqual(
            prober.calls.first(where: { $0.url == remoteURL })?.priority,
            .remote
        )
    }

    @MainActor
    func testDiscoveryFallsBackToTailscaleWhenAttachedDirectUnreachable() async {
        let remoteURL = URL(string: "https://router.tailnet.example.ts.net")!
        let interfaces = StubLocalInterfaceProvider([
            LocalInterfaceAddress(name: "en0", ipv4: "192.168.43.20"),
        ])
        let prober = PriorityRecordingProber(reachable: [remoteURL.absoluteString])
        let discovery = EndpointDiscovery(
            prober: prober,
            tailscaleEndpoint: remoteURL,
            interfaceProvider: interfaces
        )

        let selected = await discovery.refreshSelection()
        XCTAssertEqual(selected, ResolvedEndpoint(url: remoteURL, transport: .tailnetHttps))
        XCTAssertEqual(
            prober.calls.first(where: { $0.url == EndpointPolicy.wifiURL })?.priority,
            .directAttached
        )
    }

    @MainActor
    func testForceReprobeQueuesFreshPassAfterInFlightProbe() async {
        let remoteURL = URL(string: "https://router.tailnet.example.ts.net")!
        let relocated = URL(string: "http://192.168.44.1:9090")!
        let interfaces = StubLocalInterfaceProvider([])
        let started = Locked<CheckedContinuation<Void, Never>?>(nil)
        let release = Locked<CheckedContinuation<Void, Never>?>(nil)
        let passCount = Locked<Int>(0)

        struct GatedProber: EndpointProbing {
            let started: Locked<CheckedContinuation<Void, Never>?>
            let release: Locked<CheckedContinuation<Void, Never>?>
            let passCount: Locked<Int>
            let interfaces: StubLocalInterfaceProvider
            let relocated: URL
            let remoteURL: URL

            func isReachable(_ url: URL) async -> Bool {
                await isReachable(url, priority: .remote)
            }

            func isReachable(_ url: URL, priority: EndpointProbePriority) async -> Bool {
                if url == remoteURL {
                    let count = passCount.withLock { c -> Int in
                        c += 1
                        return c
                    }
                    if count == 1 {
                        started.withLock { cont in
                            let current = cont
                            cont = nil
                            return current
                        }?.resume()
                        await withCheckedContinuation { cont in
                            release.withLock { $0 = cont }
                        }
                    }
                    return true
                }
                if url == relocated {
                    return interfaces.activeLocalIPv4Interfaces().contains { $0.ipv4 == "192.168.44.10" }
                }
                return false
            }
        }

        let discovery = EndpointDiscovery(
            prober: GatedProber(
                started: started,
                release: release,
                passCount: passCount,
                interfaces: interfaces,
                relocated: relocated,
                remoteURL: remoteURL
            ),
            tailscaleEndpoint: remoteURL,
            interfaceProvider: interfaces
        )

        let firstTask = Task { @MainActor in
            await discovery.refreshSelection()
        }
        await withCheckedContinuation { cont in
            if passCount.current >= 1 {
                cont.resume()
            } else {
                started.withLock { $0 = cont }
            }
        }

        interfaces.set([LocalInterfaceAddress(name: "en0", ipv4: "192.168.44.10")])
        let secondTask = Task { @MainActor in
            await discovery.refreshSelection(forceReprobe: true)
        }
        try? await Task.sleep(for: .milliseconds(25))

        release.withLock { cont in
            let current = cont
            cont = nil
            return current
        }?.resume()

        let first = await firstTask.value
        let second = await secondTask.value
        XCTAssertEqual(first, ResolvedEndpoint(url: relocated, transport: .wifiSoftAp))
        XCTAssertEqual(second, ResolvedEndpoint(url: relocated, transport: .wifiSoftAp))
        XCTAssertEqual(discovery.activeEndpoint, ResolvedEndpoint(url: relocated, transport: .wifiSoftAp))
    }

    @MainActor
    func testAppSessionRestoresSavedDirectEndpointAndUpgradesOnForeground() async throws {
        let remoteURL = URL(string: "https://router.tailnet.example.ts.net")!
        let savedDirect = URL(string: "http://192.168.44.1:9090")!
        let stubHandler: MockURLProtocol.Handler = { req in
            (httpResponse(req.url!, status: 404), Data(#"{"code":"not_found","message":"stub","retryable":false,"details":null}"#.utf8))
        }
        MockURLProtocol.setHandler(forHost: remoteURL.host!, handler: stubHandler)
        MockURLProtocol.setHandler(forHost: "192.168.44.1", handler: stubHandler)
        defer {
            MockURLProtocol.removeHandler(forHost: remoteURL.host!)
            MockURLProtocol.removeHandler(forHost: "192.168.44.1")
        }
        let interfaces = StubLocalInterfaceProvider([])
        let prober = PriorityRecordingProber(reachable: [remoteURL.absoluteString])
        let tokenStore = InMemoryTokenStore(initialToken: "llk_demo_token", initialEndpoint: savedDirect)
        let session = AppSession(
            demoMode: false,
            tokenStore: tokenStore,
            prober: prober,
            interfaceProvider: interfaces,
            protocolClasses: [MockURLProtocol.self]
        )
        session.discovery.tailscaleEndpoint = remoteURL

        await session.bootstrap()
        XCTAssertEqual(session.discovery.directEndpoint, savedDirect)
        XCTAssertEqual(session.endpoint, ResolvedEndpoint(url: remoteURL, transport: .tailnetHttps))

        // Manual switch to Tailscale keeps discovery synchronized.
        try await session.applyManualEndpoint(remoteURL)
        XCTAssertEqual(session.discovery.activeEndpoint, ResolvedEndpoint(url: remoteURL, transport: .tailnetHttps))

        // Joining Linklan Wi-Fi and returning to foreground upgrades automatically to Direct.
        interfaces.set([LocalInterfaceAddress(name: "en0", ipv4: "192.168.44.22")])
        prober.setReachable([savedDirect.absoluteString, remoteURL.absoluteString])
        session.handleScenePhase(.active)

        for _ in 0..<40 where session.endpoint.url != savedDirect {
            try? await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(session.endpoint, ResolvedEndpoint(url: savedDirect, transport: .wifiSoftAp))

        // Explicit Auto-Detect & Reconnect also switches back when leaving Linklan Wi-Fi.
        interfaces.set([])
        prober.setReachable([remoteURL.absoluteString])
        await session.rediscoverAndRefresh()
        XCTAssertEqual(session.endpoint, ResolvedEndpoint(url: remoteURL, transport: .tailnetHttps))

        session.discovery.stopMonitoring()
        session.sseClient?.stop()
    }

    func testPairingPayloadSupportsRelocatedRouterLocalHosts() throws {
        let parsed = try PairingPayload.parse("openlinklan://pair?host=192.168.45.1&token=llk_reloc")
        XCTAssertEqual(parsed.endpoint, URL(string: "http://192.168.45.1:9090")!)
        XCTAssertEqual(parsed.token, "llk_reloc")

        let parsedWithPort = try PairingPayload.parse("openlinklan://pair?host=192.168.48.1:9090&token=llk_reloc2")
        XCTAssertEqual(parsedWithPort.endpoint, URL(string: "http://192.168.48.1:9090")!)
        XCTAssertEqual(parsedWithPort.token, "llk_reloc2")
    }
}
