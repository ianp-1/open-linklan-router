import Foundation
import Network
import Observation
import OSLog
import SwiftUI

struct SseFrame: Sendable, Equatable {
    var id: String?
    var event: String?
    var data: String?
    var isCommentPing = false
    var comment: String?

    var isLaggedComment: Bool {
        comment.map(Self.isLaggedText) ?? false
    }

    static func isLaggedText(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespaces).lowercased()
        return trimmed == "lagged" || trimmed.hasPrefix("lagged ")
    }
}

struct SseFrameParser: Sendable {
    private var lineBuffer: [UInt8] = []
    private var pendingCR = false
    private var currentId: String?
    private var currentEvent: String?
    private var dataLines: [String] = []
    private var sawComment = false
    private var lastComment: String?

    mutating func feed(_ bytes: some Sequence<UInt8>) -> [SseFrame] {
        var frames: [SseFrame] = []
        let handled = bytes.withContiguousStorageIfAvailable { buf -> Bool in
            feedBuffer(buf, into: &frames)
            return true
        } ?? false
        if !handled {
            if let data = bytes as? Data {
                data.withUnsafeBytes { raw in
                    feedBuffer(raw.bindMemory(to: UInt8.self), into: &frames)
                }
            } else {
                for byte in bytes {
                    feedSingleByte(byte, into: &frames)
                }
            }
        }
        return frames
    }

    private mutating func feedBuffer(_ buf: UnsafeBufferPointer<UInt8>, into frames: inout [SseFrame]) {
        let count = buf.count
        var i = 0
        while i < count {
            if pendingCR {
                pendingCR = false
                if buf[i] == 0x0A { i += 1; continue }
            }
            var j = i
            while j < count {
                let b = buf[j]
                if b == 0x0A || b == 0x0D { break }
                j += 1
            }
            if j < count {
                let delim = buf[j]
                pendingCR = (delim == 0x0D)
                if lineBuffer.isEmpty {
                    if let frame = processLineSlice(UnsafeBufferPointer(rebasing: buf[i..<j])) {
                        frames.append(frame)
                    }
                } else {
                    if j > i { lineBuffer.append(contentsOf: buf[i..<j]) }
                    if let frame = processLineBytes() { frames.append(frame) }
                }
                i = j + 1
            } else {
                lineBuffer.append(contentsOf: buf[i..<count])
                break
            }
        }
    }

    private mutating func feedSingleByte(_ byte: UInt8, into frames: inout [SseFrame]) {
        if pendingCR {
            pendingCR = false
            if byte == 0x0A { return }
        }
        if byte == 0x0D || byte == 0x0A {
            pendingCR = (byte == 0x0D)
            if let frame = processLineBytes() { frames.append(frame) }
        } else {
            lineBuffer.append(byte)
        }
    }

    mutating func finish() -> [SseFrame] {
        var frames: [SseFrame] = []
        if !lineBuffer.isEmpty, let frame = processLineBytes() { frames.append(frame) }
        if let frame = flushFrame() { frames.append(frame) }
        return frames
    }

    private mutating func processLineBytes() -> SseFrame? {
        defer { lineBuffer.removeAll(keepingCapacity: true) }
        return lineBuffer.withUnsafeBufferPointer { processLineSlice($0) }
    }

    private mutating func processLineSlice(_ slice: UnsafeBufferPointer<UInt8>) -> SseFrame? {
        if slice.isEmpty { return flushFrame() }
        if slice[0] == 0x3A { // ':'
            sawComment = true
            let trimmed = String(decoding: slice.dropFirst(), as: UTF8.self).trimmingCharacters(in: .whitespaces)
            if lastComment == nil || SseFrame.isLaggedText(trimmed) || !SseFrame.isLaggedText(lastComment ?? "") {
                lastComment = trimmed
            }
            return nil
        }
        let colonIdx = slice.firstIndex(of: 0x3A)
        let fieldBytes = colonIdx.map { slice[..<$0] } ?? slice[...]
        let valueBytes: Slice<UnsafeBufferPointer<UInt8>>
        if let colonIdx {
            let afterColon = colonIdx + 1
            let start = (afterColon < slice.count && slice[afterColon] == 0x20) ? afterColon + 1 : afterColon
            valueBytes = slice[start..<slice.count]
        } else {
            valueBytes = slice[slice.count..<slice.count]
        }
        if fieldBytes.elementsEqual("data".utf8) {
            dataLines.append(String(decoding: valueBytes, as: UTF8.self))
        } else if fieldBytes.elementsEqual("event".utf8) {
            currentEvent = String(decoding: valueBytes, as: UTF8.self)
        } else if fieldBytes.elementsEqual("id".utf8) {
            if !valueBytes.contains(0) {
                currentId = String(decoding: valueBytes, as: UTF8.self)
            }
        }
        return nil
    }

    private mutating func flushFrame() -> SseFrame? {
        defer {
            currentEvent = nil
            dataLines.removeAll(keepingCapacity: true)
            sawComment = false
            lastComment = nil
            currentId = nil
        }
        if !dataLines.isEmpty {
            return SseFrame(id: currentId, event: currentEvent, data: dataLines.joined(separator: "\n"), isCommentPing: false, comment: lastComment)
        }
        return sawComment ? SseFrame(id: nil, event: nil, data: nil, isCommentPing: true, comment: lastComment) : nil
    }
}

enum SseConnectionState: Sendable, Equatable {
    case idle, connecting, live, stale, paused, offline, unauthorized
    case reconnecting(attempt: Int)
}

private enum SseWirePacket: Sendable {
    case response(Int), chunk(Data), completed
}

private final class SseTaskDelegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let continuation: AsyncStream<SseWirePacket>.Continuation
    init(continuation: AsyncStream<SseWirePacket>.Continuation) { self.continuation = continuation }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        continuation.yield(.response(status))
        completionHandler((200...299).contains(status) ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        if !data.isEmpty { continuation.yield(.chunk(data)) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        continuation.yield(.completed)
        continuation.finish()
    }
}

@MainActor
@Observable
final class SseStreamClient {
    private(set) var state: SseConnectionState = .idle {
        didSet {
            guard oldValue != state, let t = telemetry else { return }
            let next = state
            Task { await t.recordSseStateTransition(from: oldValue, to: next) }
        }
    }
    private(set) var lastEventId: String?
    private(set) var lastHeartbeatAt: Date?

    private static let logger = Logger(subsystem: "com.openlinklan.ios", category: "sse")

    private let tokenStore: any TokenStoring
    private let protocolClasses: [AnyClass]?
    private let decoder = ContractDateCodec.makeDecoder()
    private let heartbeatTimeout: Duration
    private let baseRetryDelaySeconds: Double
    private let telemetry: TelemetryClient?
    private let onEvent: @Sendable (SseEvent) async -> Void
    private let onForegroundRefresh: (@Sendable () async -> Void)?
    private let onConnectionLost: (@Sendable () async -> Void)?

    private var activeURL: URL?
    private var streamTask: Task<Void, Never>?
    private var activeSession: URLSession?
    private var activeContinuation: AsyncStream<SseWirePacket>.Continuation?
    private var activeLoopId = UUID()
    private var pathMonitor: NWPathMonitor?
    private var networkSatisfied = true
    private var shouldRun = false

    init(
        tokenStore: any TokenStoring = KeychainTokenStore(),
        protocolClasses: [AnyClass]? = nil,
        heartbeatTimeout: Duration = .seconds(25),
        baseRetryDelaySeconds: Double = 1.0,
        telemetry: TelemetryClient? = nil,
        onEvent: @escaping @Sendable (SseEvent) async -> Void,
        onForegroundRefresh: (@Sendable () async -> Void)? = nil,
        onConnectionLost: (@Sendable () async -> Void)? = nil
    ) {
        self.tokenStore = tokenStore
        self.protocolClasses = protocolClasses
        self.heartbeatTimeout = heartbeatTimeout
        self.baseRetryDelaySeconds = baseRetryDelaySeconds
        self.telemetry = telemetry
        self.onEvent = onEvent
        self.onForegroundRefresh = onForegroundRefresh
        self.onConnectionLost = onConnectionLost
    }

    func start(baseURL: URL) {
        activeURL = baseURL
        shouldRun = true
        startPathMonitorIfNeeded()
        launchStreamLoop()
    }

    func updateBaseURL(_ newURL: URL) {
        guard activeURL != newURL else { return }
        activeURL = newURL
        guard shouldRun, state != .unauthorized, state != .paused else { return }
        launchStreamLoop(overrideURL: newURL)
    }

    func stop() {
        shouldRun = false
        cancelStreamTask()
        pathMonitor?.cancel()
        pathMonitor = nil
        state = .idle
    }

    func handleScenePhase(_ phase: ScenePhase) {
        switch phase {
        case .background:
            cancelStreamTask()
            if shouldRun && state != .unauthorized { state = .paused }
        case .active:
            guard shouldRun, state != .unauthorized else { return }
            if streamTask == nil { launchStreamLoop() }
            if let onForegroundRefresh { Task { await onForegroundRefresh() } }
        default:
            break
        }
    }

    func resumeAfterReauth(baseURL: URL? = nil) {
        if let baseURL { activeURL = baseURL }
        guard let targetURL = activeURL else { return }
        shouldRun = true
        state = .connecting
        startPathMonitorIfNeeded()
        launchStreamLoop(overrideURL: targetURL)
    }

    private func cancelStreamTask() {
        activeLoopId = UUID()
        streamTask?.cancel()
        streamTask = nil
        activeContinuation?.finish()
        activeContinuation = nil
        activeSession?.invalidateAndCancel()
        activeSession = nil
    }

    private func startPathMonitorIfNeeded() {
        guard pathMonitor == nil else { return }
        let monitor = NWPathMonitor()
        monitor.pathUpdateHandler = { [weak self] path in
            let satisfied = path.status == .satisfied
            Task { @MainActor [weak self] in
                guard let self else { return }
                networkSatisfied = satisfied
                guard shouldRun, state != .unauthorized else { return }
                if !satisfied {
                    cancelStreamTask()
                    state = .offline
                } else if streamTask == nil && state != .paused {
                    launchStreamLoop()
                }
            }
        }
        monitor.start(queue: DispatchQueue(label: "com.openlinklan.ios.sse.network"))
        pathMonitor = monitor
    }

    private func launchStreamLoop(overrideURL: URL? = nil) {
        cancelStreamTask()
        guard let url = overrideURL ?? activeURL else { return }
        let loopId = UUID()
        activeLoopId = loopId
        streamTask = Task { [weak self] in
            await self?.runLoop(baseURL: url, loopId: loopId)
        }
    }

    private func runLoop(baseURL: URL, loopId: UUID) async {
        defer { if activeLoopId == loopId { streamTask = nil } }
        var attempt = 0
        while shouldRun && !Task.isCancelled && activeLoopId == loopId {
            guard networkSatisfied, (try? EndpointPolicy.validate(url: baseURL)) != nil else {
                state = .offline
                return
            }
            state = attempt == 0 ? .connecting : .reconnecting(attempt: attempt)
            let outcome = await streamOnce(baseURL: baseURL, loopId: loopId)
            guard shouldRun, !Task.isCancelled, activeLoopId == loopId else { return }
            switch outcome {
            case .unauthorized: state = .unauthorized; return
            case .cancelled: return
            case .stale: state = .stale; attempt += 1
            case .disconnected(let reset): attempt = reset ? 1 : (attempt + 1)
            }
            if attempt == 1, let onConnectionLost {
                Task { await onConnectionLost() }
            }
            let delay = baseRetryDelaySeconds * pow(2.0, Double(max(0, min(attempt, 5) - 1)))
            try? await Task.sleep(for: .seconds(delay))
        }
    }

    private enum StreamOutcome {
        case unauthorized, cancelled, stale, disconnected(resetBackoff: Bool)
    }

    private func streamOnce(baseURL: URL, loopId: UUID) async -> StreamOutcome {
        var request = URLRequest(url: baseURL.appending(path: "api/events"))
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        request.setValue(TraceContext.generate().traceparent, forHTTPHeaderField: "traceparent")
        if let lastEventId { request.setValue(lastEventId, forHTTPHeaderField: "Last-Event-ID") }
        if let token = try? await tokenStore.loadToken(account: KeychainTokenStore.defaultAccount), !token.isEmpty {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }

        let (stream, continuation) = AsyncStream<SseWirePacket>.makeStream()
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = .infinity
        config.timeoutIntervalForResource = .infinity
        config.waitsForConnectivity = false
        EndpointPolicy.configureProtocolClasses(on: config, override: protocolClasses)
        let session = URLSession(configuration: config, delegate: SseTaskDelegate(continuation: continuation), delegateQueue: nil)
        let task = session.dataTask(with: request)

        @MainActor
        final class WatchdogState {
            var deadline: ContinuousClock.Instant
            var didTimeout = false
            init(_ deadline: ContinuousClock.Instant) { self.deadline = deadline }
        }
        let timeout = heartbeatTimeout
        let watchdog = WatchdogState(ContinuousClock.now + timeout)
        let watchdogTask = Task { @MainActor in
            while !Task.isCancelled {
                let remaining = ContinuousClock.now.duration(to: watchdog.deadline)
                if remaining <= .zero {
                    watchdog.didTimeout = true
                    task.cancel()
                    continuation.finish()
                    return
                }
                try? await Task.sleep(for: remaining)
            }
        }

        guard !Task.isCancelled, shouldRun, activeLoopId == loopId else {
            watchdogTask.cancel()
            continuation.finish()
            session.invalidateAndCancel()
            return .cancelled
        }
        activeSession = session
        activeContinuation = continuation
        task.resume()
        defer {
            watchdogTask.cancel()
            task.cancel()
            continuation.finish()
            session.invalidateAndCancel()
            if activeLoopId == loopId {
                activeContinuation = nil
                activeSession = nil
            }
        }

        var parser = SseFrameParser()
        var sawTraffic = false
        // URLSession.AsyncBytes.lines strips blank lines (\n\n), so parse raw byte chunks with a single deadline watchdog.
        for await packet in stream {
            guard !Task.isCancelled, shouldRun, activeLoopId == loopId else { return .cancelled }
            switch packet {
            case .response(let code):
                if code == 401 { return .unauthorized }
                guard (200...299).contains(code) else { return .disconnected(resetBackoff: false) }
                if state != .live { state = .live }
                lastHeartbeatAt = Date()
                watchdog.deadline = ContinuousClock.now + timeout
            case .chunk(let data):
                sawTraffic = true
                lastHeartbeatAt = Date()
                if state != .live { state = .live }
                watchdog.deadline = ContinuousClock.now + timeout
                for frame in parser.feed(data) { await handleFrame(frame) }
            case .completed:
                for frame in parser.finish() { await handleFrame(frame) }
                return watchdog.didTimeout ? .stale : .disconnected(resetBackoff: sawTraffic)
            }
        }
        guard !Task.isCancelled, shouldRun, activeLoopId == loopId else { return .cancelled }
        return watchdog.didTimeout ? .stale : .disconnected(resetBackoff: sawTraffic)
    }

    private func handleFrame(_ frame: SseFrame) async {
        if let id = frame.id { lastEventId = id }
        if frame.isLaggedComment {
            let detail = String((frame.comment ?? "lagged").prefix(64))
            await logAndTriggerRefresh(
                message: "SSE lagged (\(detail)); refreshing state",
                reason: "lagged",
                detail: detail
            )
        }
        guard !frame.isCommentPing, let jsonData = frame.data?.data(using: .utf8) else { return }
        do {
            await onEvent(try decoder.decode(SseEvent.self, from: jsonData))
        } catch {
            let eventName = frame.event ?? "unknown"
            await logAndTriggerRefresh(
                message: "SSE decode failed for \(eventName): \(error.localizedDescription)",
                reason: "decode_failed",
                detail: eventName
            )
        }
    }

    private func logAndTriggerRefresh(message: String, reason: String, detail: String) async {
        Self.logger.warning("\(message, privacy: .public)")
        if let telemetry {
            await telemetry.recordLog(
                severity: .warn,
                body: message,
                attributes: [
                    "sse.reason": reason,
                    "sse.detail": detail,
                ]
            )
        }
        if let onForegroundRefresh { Task { await onForegroundRefresh() } }
    }
}
