import Darwin
import Foundation
import Network
import Observation

struct LocalInterfaceAddress: Sendable, Equatable, Hashable {
    var name: String
    var ipv4: String
}

protocol LocalInterfaceProviding: Sendable {
    func activeLocalIPv4Interfaces() -> [LocalInterfaceAddress]
}

struct SystemLocalInterfaceProvider: LocalInterfaceProviding {
    func activeLocalIPv4Interfaces() -> [LocalInterfaceAddress] {
        var ifaddrPointer: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddrPointer) == 0, let first = ifaddrPointer else { return [] }
        defer { freeifaddrs(ifaddrPointer) }

        var results: [LocalInterfaceAddress] = []
        var cursor: UnsafeMutablePointer<ifaddrs>? = first
        while let interface = cursor?.pointee {
            cursor = interface.ifa_next
            let flags = Int32(interface.ifa_flags)
            let isUp = (flags & IFF_UP) != 0
            let isRunning = (flags & IFF_RUNNING) != 0
            let isLoopback = (flags & IFF_LOOPBACK) != 0
            guard isUp, isRunning, !isLoopback, let addr = interface.ifa_addr else { continue }
            guard addr.pointee.sa_family == UInt8(AF_INET) else { continue }

            let name = String(cString: interface.ifa_name)
            var buffer = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            let converted = addr.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { sinPtr in
                var sinAddr = sinPtr.pointee.sin_addr
                return inet_ntop(AF_INET, &sinAddr, &buffer, socklen_t(INET_ADDRSTRLEN))
            }
            if converted != nil {
                let ip = buffer.withUnsafeBufferPointer { buf -> String in
                    guard let base = buf.baseAddress else { return "" }
                    return String(cString: base)
                }
                if !ip.isEmpty {
                    results.append(LocalInterfaceAddress(name: name, ipv4: ip))
                }
            }
        }
        return results
    }
}

enum EndpointPolicy {
    static let usbURL = URL(string: "http://192.168.42.1:9090")!
    static let wifiURL = URL(string: "http://192.168.43.1:9090")!
    static let legacyDhcpOctetRange: ClosedRange<Int> = 42...49
    static let legacyDhcpRouterHosts: Set<String> = Set(legacyDhcpOctetRange.map { "192.168.\($0).1" })
    static var directLanRangeHint: String {
        let port = wifiURL.port.map { ":\($0)" } ?? ""
        return "192.168.\(legacyDhcpOctetRange.lowerBound)-\(legacyDhcpOctetRange.upperBound).1\(port)"
    }
    private static let allowedCleartextHosts: Set<String> = legacyDhcpRouterHosts.union([
        "127.0.0.1", "localhost",
    ])

    static func isRouterLocalHost(_ host: String?) -> Bool {
        guard let host = host?.lowercased() else { return false }
        return legacyDhcpRouterHosts.contains(host)
    }

    static func directRouterCandidates(from interfaces: [LocalInterfaceAddress]) -> [ResolvedEndpoint] {
        var octets: Set<Int> = []
        for iface in interfaces where iface.name.hasPrefix("en") {
            let parts = iface.ipv4.split(separator: ".", omittingEmptySubsequences: false)
            guard parts.count == 4,
                  let a = Int(parts[0]), a == 192,
                  let b = Int(parts[1]), b == 168,
                  let c = Int(parts[2]), legacyDhcpOctetRange.contains(c),
                  let d = Int(parts[3]), (1...254).contains(d) else {
                continue
            }
            octets.insert(c)
        }
        return octets.sorted().compactMap { octet in
            guard let url = URL(string: "http://192.168.\(octet).1:9090") else { return nil }
            let transport: EndpointTransportKind = octet == 42 ? .usbRndis : .wifiSoftAp
            return ResolvedEndpoint(url: url, transport: transport)
        }
    }

    static func validate(url: URL) throws {
        guard let scheme = url.scheme?.lowercased(), let host = url.host?.lowercased(), !host.isEmpty else {
            throw KeychainError.insecureEndpoint(url.absoluteString)
        }
        // Match App-Info.plist ATS policy: cleartext HTTP is allowed only for router IPs and loopback.
        if scheme == "https" || (scheme == "http" && allowedCleartextHosts.contains(host)) {
            return
        }
        throw KeychainError.insecureEndpoint(url.absoluteString)
    }

    static func isTailscaleEndpoint(_ url: URL) -> Bool {
        url.scheme?.lowercased() == "https"
    }

    static func configureProtocolClasses(on config: URLSessionConfiguration, override: [AnyClass]?) {
        config.protocolClasses = override ?? ([TailscaleCleartextURLProtocol.self] + (config.protocolClasses ?? []))
    }

    static func transportKind(for url: URL, isSimOverride: Bool = false) -> EndpointTransportKind {
        if isSimOverride { return .simOverride }
        if url.host == "192.168.42.1" { return .usbRndis }
        if isTailscaleEndpoint(url) { return .tailnetHttps }
        return .wifiSoftAp
    }

    static func simOverrideURL(
        arguments: [String] = CommandLine.arguments,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> URL? {
        #if DEBUG
        if let arg = extractLaunchArgument("-sim-url", from: arguments) { return validateSimOverrideURL(arg) }
        return environment["LINKLAN_SIM_URL"].flatMap(validateSimOverrideURL)
        #else
        return nil
        #endif
    }

    static func validateSimOverrideURL(_ raw: String) -> URL? {
        #if DEBUG
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains(where: \.isWhitespace),
              let comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(), scheme == "http" || scheme == "https",
              let host = comps.host, !host.isEmpty,
              comps.user == nil, comps.password == nil,
              comps.port.map({ (1...65535).contains($0) }) ?? true,
              let url = comps.url,
              (try? validate(url: url)) != nil else { return nil }
        return url
        #else
        return nil
        #endif
    }

    private static func extractLaunchArgument(_ flag: String, from arguments: [String]) -> String? {
        let prefix = "\(flag)="
        for (i, arg) in arguments.enumerated() {
            if arg == flag { return i + 1 < arguments.count ? arguments[i + 1] : "" }
            if arg.hasPrefix(prefix) { return String(arg.dropFirst(prefix.count)) }
        }
        return nil
    }
}

enum EndpointTransportKind: String, Sendable, Equatable {
    case usbRndis = "USB RNDIS"
    case wifiSoftAp = "Wi-Fi SoftAP"
    case tailnetHttps = "Tailscale"
    case simOverride = "Sim Override"
    case demo = "Demo Fixtures"

    var isDirect: Bool {
        self == .usbRndis || self == .wifiSoftAp
    }

    var shortBadgeLabel: String {
        switch self {
        case .usbRndis: "Direct USB"
        case .wifiSoftAp: "Direct Wi-Fi"
        case .tailnetHttps: "Tailscale"
        case .simOverride: "Sim"
        case .demo: "Demo"
        }
    }
}

enum EndpointProbePriority: Sendable, Equatable {
    case directAttached
    case directSpeculative
    case remote
}

struct ResolvedEndpoint: Sendable, Equatable {
    var url: URL
    var transport: EndpointTransportKind
}

struct ProbeCandidate: Sendable, Equatable {
    var endpoint: ResolvedEndpoint
    var priority: EndpointProbePriority
}

protocol EndpointProbing: Sendable {
    func isReachable(_ url: URL) async -> Bool
    func isReachable(_ url: URL, priority: EndpointProbePriority) async -> Bool
}

extension EndpointProbing {
    func isReachable(_ url: URL, priority: EndpointProbePriority) async -> Bool {
        await isReachable(url)
    }
}

struct HttpHealthProber: EndpointProbing {
    private let attachedLocalSession: URLSession
    private let localSession: URLSession
    private let remoteSession: URLSession
    private let decoder = ContractDateCodec.makeDecoder()

    init(
        timeoutSeconds: TimeInterval = 3.0,
        localTimeoutSeconds: TimeInterval = 0.45,
        attachedLocalTimeoutSeconds: TimeInterval = 2.0,
        protocolClasses: [AnyClass]? = nil
    ) {
        attachedLocalSession = Self.makeSession(timeout: attachedLocalTimeoutSeconds, protocolClasses: protocolClasses)
        localSession = Self.makeSession(timeout: localTimeoutSeconds, protocolClasses: protocolClasses)
        remoteSession = Self.makeSession(timeout: timeoutSeconds, protocolClasses: protocolClasses)
    }

    private static func makeSession(timeout: TimeInterval, protocolClasses: [AnyClass]?) -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = timeout
        config.timeoutIntervalForResource = timeout
        config.waitsForConnectivity = false
        EndpointPolicy.configureProtocolClasses(on: config, override: protocolClasses)
        return URLSession(configuration: config)
    }

    func isReachable(_ url: URL) async -> Bool {
        let priority: EndpointProbePriority = EndpointPolicy.isRouterLocalHost(url.host) ? .directSpeculative : .remote
        return await isReachable(url, priority: priority)
    }

    func isReachable(_ url: URL, priority: EndpointProbePriority) async -> Bool {
        do {
            try EndpointPolicy.validate(url: url)
            var req = URLRequest(url: url.appending(path: "api/health"))
            req.httpMethod = "GET"
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            let session: URLSession = switch priority {
            case .directAttached: attachedLocalSession
            case .directSpeculative: localSession
            case .remote: remoteSession
            }
            let (data, response) = try await session.data(for: req)
            guard let http = response as? HTTPURLResponse else { return false }
            if http.statusCode == 200 { return (try? decoder.decode(HealthStatus.self, from: data)) != nil }
            if http.statusCode == 401 { return (try? decoder.decode(ApiError.self, from: data)) != nil }
            return false
        } catch {
            return false
        }
    }
}

@MainActor
@Observable
final class EndpointDiscovery {
    private(set) var activeEndpoint: ResolvedEndpoint
    private(set) var isNetworkSatisfied = true
    var directEndpoint: URL?
    var tailscaleEndpoint: URL?
    var simOverrideURL: URL?
    var onEndpointChanged: (@MainActor (ResolvedEndpoint) async -> Void)?

    private let prober: any EndpointProbing
    private let interfaceProvider: any LocalInterfaceProviding
    private let telemetry: TelemetryClient?
    private var pathMonitor: NWPathMonitor?
    private var lastPathFingerprint: String?
    private var activeRefreshTask: Task<ResolvedEndpoint, Never>?
    private var refreshDirty = false

    init(
        prober: any EndpointProbing = HttpHealthProber(),
        directEndpoint: URL? = nil,
        tailscaleEndpoint: URL? = nil,
        simOverrideURL: URL? = nil,
        interfaceProvider: any LocalInterfaceProviding = SystemLocalInterfaceProvider(),
        telemetry: TelemetryClient? = nil
    ) {
        self.prober = prober
        self.directEndpoint = directEndpoint.flatMap {
            ((try? EndpointPolicy.validate(url: $0)) != nil && EndpointPolicy.isRouterLocalHost($0.host)) ? $0 : nil
        }
        self.tailscaleEndpoint = tailscaleEndpoint
        self.interfaceProvider = interfaceProvider
        self.telemetry = telemetry

        var initial = tailscaleEndpoint.map { ResolvedEndpoint(url: $0, transport: .tailnetHttps) }
            ?? ResolvedEndpoint(url: EndpointPolicy.wifiURL, transport: .wifiSoftAp)
        #if DEBUG
        if let simOverrideURL, (try? EndpointPolicy.validate(url: simOverrideURL)) != nil {
            self.simOverrideURL = simOverrideURL
            initial = ResolvedEndpoint(url: simOverrideURL, transport: EndpointPolicy.transportKind(for: simOverrideURL, isSimOverride: true))
            self.activeEndpoint = initial
            return
        }
        #endif
        if let attached = EndpointPolicy.directRouterCandidates(from: interfaceProvider.activeLocalIPv4Interfaces()).first {
            initial = attached
        }
        self.activeEndpoint = initial
    }

    func setActiveEndpoint(_ endpoint: ResolvedEndpoint) {
        activeEndpoint = endpoint
    }

    func preferredDirectURL() -> URL {
        if let attached = EndpointPolicy.directRouterCandidates(from: interfaceProvider.activeLocalIPv4Interfaces()).first {
            return attached.url
        }
        if let directEndpoint, (try? EndpointPolicy.validate(url: directEndpoint)) != nil {
            return directEndpoint
        }
        return EndpointPolicy.wifiURL
    }

    static func resolveBestEndpoint(
        savedEndpoint: URL?,
        prober: any EndpointProbing = HttpHealthProber(),
        interfaceProvider: any LocalInterfaceProviding = SystemLocalInterfaceProvider()
    ) async -> ResolvedEndpoint {
        let validSaved = savedEndpoint.flatMap { (try? EndpointPolicy.validate(url: $0)) != nil ? $0 : nil }
        let savedDirect = validSaved.flatMap { EndpointPolicy.isRouterLocalHost($0.host) ? $0 : nil }
        let savedTailscale = validSaved.flatMap { EndpointPolicy.isTailscaleEndpoint($0) ? $0 : nil }
        let discovery = EndpointDiscovery(
            prober: prober,
            directEndpoint: savedDirect,
            tailscaleEndpoint: savedTailscale,
            interfaceProvider: interfaceProvider
        )
        return await discovery.refreshSelection()
    }

    func startMonitoring() {
        guard pathMonitor == nil else { return }
        let monitor = NWPathMonitor()
        monitor.pathUpdateHandler = { [weak self] path in
            let satisfied = path.status == .satisfied
            let interfaceTypes: [String] = [
                path.usesInterfaceType(.wifi) ? "wifi" : nil,
                path.usesInterfaceType(.wiredEthernet) ? "ethernet" : nil,
                path.usesInterfaceType(.cellular) ? "cellular" : nil,
                path.usesInterfaceType(.other) ? "other" : nil,
            ].compactMap { $0 }
            Task { @MainActor [weak self] in
                guard let self else { return }
                let localAddrs = self.interfaceProvider.activeLocalIPv4Interfaces()
                    .map { "\($0.name)=\($0.ipv4)" }
                    .sorted()
                    .joined(separator: ",")
                let fingerprint = "\(satisfied)|\(interfaceTypes.joined(separator: ","))|\(localAddrs)"
                let previousFingerprint = self.lastPathFingerprint
                self.lastPathFingerprint = fingerprint
                let changed = self.isNetworkSatisfied != satisfied
                self.isNetworkSatisfied = satisfied
                if changed, let t = self.telemetry {
                    await t.recordLog(
                        severity: satisfied ? .info : .warn,
                        body: satisfied ? "Network path became satisfied" : "Network path became unsatisfied",
                        attributes: ["network.satisfied": String(satisfied)]
                    )
                }
                if satisfied && (previousFingerprint == nil || previousFingerprint != fingerprint) {
                    await self.refreshSelection(forceReprobe: previousFingerprint != nil)
                }
            }
        }
        monitor.start(queue: DispatchQueue(label: "com.openlinklan.ios.pathmonitor"))
        pathMonitor = monitor
    }

    func stopMonitoring() {
        pathMonitor?.cancel()
        pathMonitor = nil
    }

    func prioritizedCandidates() -> [ProbeCandidate] {
        #if DEBUG
        if let simOverrideURL, (try? EndpointPolicy.validate(url: simOverrideURL)) != nil {
            let endpoint = ResolvedEndpoint(url: simOverrideURL, transport: EndpointPolicy.transportKind(for: simOverrideURL, isSimOverride: true))
            return [ProbeCandidate(endpoint: endpoint, priority: .remote)]
        }
        #endif
        var seen: Set<URL> = []
        var candidates: [ProbeCandidate] = []
        func append(_ endpoint: ResolvedEndpoint, priority: EndpointProbePriority) {
            guard seen.insert(endpoint.url).inserted else { return }
            candidates.append(ProbeCandidate(endpoint: endpoint, priority: priority))
        }

        for attached in EndpointPolicy.directRouterCandidates(from: interfaceProvider.activeLocalIPv4Interfaces()) {
            append(attached, priority: .directAttached)
        }
        if let directEndpoint,
           (try? EndpointPolicy.validate(url: directEndpoint)) != nil,
           EndpointPolicy.isRouterLocalHost(directEndpoint.host) {
            append(ResolvedEndpoint(url: directEndpoint, transport: EndpointPolicy.transportKind(for: directEndpoint)), priority: .directSpeculative)
        }
        append(ResolvedEndpoint(url: EndpointPolicy.usbURL, transport: .usbRndis), priority: .directSpeculative)
        append(ResolvedEndpoint(url: EndpointPolicy.wifiURL, transport: .wifiSoftAp), priority: .directSpeculative)

        if let tailscaleEndpoint, (try? EndpointPolicy.validate(url: tailscaleEndpoint)) != nil {
            append(ResolvedEndpoint(url: tailscaleEndpoint, transport: .tailnetHttps), priority: .remote)
        }
        return candidates
    }

    func candidateList() -> [ResolvedEndpoint] {
        prioritizedCandidates().map(\.endpoint)
    }

    @discardableResult
    func refreshSelection(forceReprobe: Bool = false) async -> ResolvedEndpoint {
        if let existing = activeRefreshTask {
            if forceReprobe { refreshDirty = true }
            return await existing.value
        }
        let task = Task { @MainActor in
            var selected = self.activeEndpoint
            for pass in 0..<3 {
                self.refreshDirty = false
                selected = await self.performRefreshSelection()
                if !self.refreshDirty || pass == 2 { break }
            }
            self.refreshDirty = false
            return selected
        }
        activeRefreshTask = task
        let selected = await task.value
        activeRefreshTask = nil
        return selected
    }

    private func performRefreshSelection() async -> ResolvedEndpoint {
        let candidates = prioritizedCandidates()
        guard !candidates.isEmpty else { return activeEndpoint }
        let trace = TraceContext.generate()
        let startNs = TelemetryClient.nowUnixNs()
        let prober = self.prober
        var bestIndex: Int?
        var results: [Int: Bool] = [:]
        await withTaskGroup(of: (Int, Bool).self) { group in
            for (index, candidate) in candidates.enumerated() {
                let url = candidate.endpoint.url
                let priority = candidate.priority
                group.addTask { (index, await prober.isReachable(url, priority: priority)) }
            }
            for await (index, reachable) in group {
                results[index] = reachable
                if let winner = (0..<candidates.count).first(where: { idx in
                    results[idx] == true && (0..<idx).allSatisfy { results[$0] == false }
                }) {
                    bestIndex = winner
                    group.cancelAll()
                    break
                }
            }
        }
        let selected = bestIndex.map { candidates[$0].endpoint }
        let changed = selected.map { activeEndpoint != $0 } ?? false
        if let selected { activeEndpoint = selected }
        if let telemetry {
            var attrs = ["discovery.candidate_count": String(candidates.count), "discovery.transport": activeEndpoint.transport.rawValue]
            if selected != nil { attrs["discovery.changed"] = String(changed) }
            await telemetry.recordSpan(
                trace: trace,
                name: "discovery.probe",
                kind: "client",
                startUnixNs: startNs,
                endUnixNs: TelemetryClient.nowUnixNs(),
                isError: selected == nil,
                statusMessage: selected == nil ? "All endpoint candidates unreachable" : nil,
                attributes: attrs,
                logSeverity: selected == nil ? .warn : .info,
                logBody: selected.map { "Discovery selected \($0.transport.rawValue) (\(candidates.count) probed)" }
                    ?? "Discovery found no reachable endpoint (\(candidates.count) probed)"
            )
        }
        if let selected, changed, let onEndpointChanged {
            await onEndpointChanged(selected)
        }
        return activeEndpoint
    }
}
