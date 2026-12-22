import Foundation
import Network

/// Shared HTTP wire-format helpers (request serialization, header parsing, and
/// chunked body decoding). Cleartext HSTS bypass for hardcoded personal hosts
/// has been removed; remote endpoints should use HTTPS.
final class TailscaleCleartextURLProtocol: URLProtocol, @unchecked Sendable {
    private static let queue = DispatchQueue(label: "com.openlinklan.ios.tailscale-http")

    // All mutable state below is accessed exclusively on `Self.queue`.
    private var connection: NWConnection?
    private var timeoutWorkItem: DispatchWorkItem?
    private var isDone = false
    private var headBuffer = Data()
    private var responseHead: ParsedResponseHead?
    private var chunkedDecoder = ChunkedBodyDecoder()
    private var bytesReceived = 0

    override class func canInit(with request: URLRequest) -> Bool {
        false
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let req = request
        Self.queue.async { [weak self] in
            guard let self, !self.isDone else { return }
            guard let url = req.url, let host = url.host, let port = NWEndpoint.Port(rawValue: UInt16(url.port ?? 80)) else {
                self.finish(error: URLError(.badURL))
                return
            }
            let payload = Self.serializeRequest(req)
            let conn = NWConnection(host: .name(host, nil), port: port, using: .tcp)
            self.connection = conn
            if req.timeoutInterval > 0 && req.timeoutInterval.isFinite {
                let item = DispatchWorkItem { [weak self] in self?.finish(error: URLError(.timedOut)) }
                self.timeoutWorkItem = item
                Self.queue.asyncAfter(deadline: .now() + req.timeoutInterval, execute: item)
            }
            conn.stateUpdateHandler = { [weak self] state in
                guard let self, !self.isDone else { return }
                switch state {
                case .ready:
                    conn.send(content: payload, completion: .contentProcessed { [weak self] error in
                        guard let self, !self.isDone else { return }
                        if let error { self.finish(error: error); return }
                        self.receiveLoop(conn: conn, url: url)
                    })
                case .failed(let error):
                    self.finish(error: error)
                case .waiting(let error):
                    if case .posix(let code) = error, code == .ECONNREFUSED || code == .ENETUNREACH || code == .EHOSTUNREACH {
                        self.finish(error: error)
                    }
                default:
                    break
                }
            }
            conn.start(queue: Self.queue)
        }
    }

    override func stopLoading() {
        Self.queue.async { [weak self] in
            self?.finish(error: nil, notifyClient: false)
        }
    }

    private func receiveLoop(conn: NWConnection, url: URL) {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] data, _, isComplete, error in
            guard let self, !self.isDone else { return }
            if let data, !data.isEmpty {
                self.handleIncoming(data, url: url)
                if self.isDone { return }
            }
            if let error {
                self.finish(error: (self.responseHead != nil && self.isBodyCompleteOnEOF()) ? nil : error)
                return
            }
            if isComplete {
                self.finish(error: self.responseHead != nil ? nil : URLError(.networkConnectionLost))
                return
            }
            self.receiveLoop(conn: conn, url: url)
        }
    }

    private func handleIncoming(_ data: Data, url: URL) {
        if let head = responseHead {
            deliverBody(data, head: head)
            return
        }
        headBuffer.append(data)
        guard let split = Self.findHeaderDelimiter(in: headBuffer) else { return }
        let headerData = Data(headBuffer[..<split.headerEnd])
        let bodyStart = Data(headBuffer[split.bodyStart...])
        headBuffer.removeAll(keepingCapacity: false)

        guard let parsed = ParsedResponseHead.parse(data: headerData, url: url) else {
            finish(error: URLError(.badServerResponse))
            return
        }
        responseHead = parsed
        timeoutWorkItem?.cancel()
        timeoutWorkItem = nil
        client?.urlProtocol(self, didReceive: parsed.response, cacheStoragePolicy: .notAllowed)

        let status = parsed.response.statusCode
        let noBody = (request.httpMethod?.uppercased() == "HEAD") || status == 204 || status == 304 || ((100...199).contains(status) && status != 100 && status != 101)
        if noBody || parsed.contentLength == 0 {
            finish(error: nil)
            return
        }
        if !bodyStart.isEmpty { deliverBody(bodyStart, head: parsed) }
    }

    private func deliverBody(_ data: Data, head: ParsedResponseHead) {
        if head.isChunked {
            do {
                let decoded = try chunkedDecoder.feed(data)
                if !decoded.isEmpty { client?.urlProtocol(self, didLoad: decoded) }
                if chunkedDecoder.isComplete { finish(error: nil) }
            } catch {
                finish(error: URLError(.cannotDecodeRawData))
            }
            return
        }
        let slice: Data = head.contentLength.map { data.prefix(max(0, $0 - bytesReceived)) } ?? data
        bytesReceived += slice.count
        if !slice.isEmpty { client?.urlProtocol(self, didLoad: slice) }
        if let expected = head.contentLength, bytesReceived >= expected { finish(error: nil) }
    }

    private func isBodyCompleteOnEOF() -> Bool {
        guard let head = responseHead else { return false }
        if head.isChunked { return chunkedDecoder.isComplete }
        return head.contentLength.map { bytesReceived >= $0 } ?? true
    }

    private func finish(error: Error?, notifyClient: Bool = true) {
        guard !isDone else { return }
        isDone = true
        timeoutWorkItem?.cancel()
        timeoutWorkItem = nil
        connection?.cancel()
        connection = nil
        guard notifyClient else { return }
        guard let error else {
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        let wrapped = (error as NSError).domain == NSURLErrorDomain
            ? error
            : URLError(.cannotConnectToHost, userInfo: [NSLocalizedDescriptionKey: error.localizedDescription, NSUnderlyingErrorKey: error])
        client?.urlProtocol(self, didFailWithError: wrapped)
    }

    static func serializeRequest(_ request: URLRequest) -> Data {
        let method = request.httpMethod?.uppercased() ?? "GET"
        let url = request.url
        let rawPath: String = {
            guard let url, let comps = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return "/" }
            let path = comps.percentEncodedPath.isEmpty ? "/" : comps.percentEncodedPath
            return comps.percentEncodedQuery.flatMap { $0.isEmpty ? nil : "\(path)?\($0)" } ?? path
        }()
        let hostHeader = url?.host.map { h in url?.port.flatMap { $0 == 80 ? nil : "\(h):\($0)" } ?? h } ?? ""
        let bodyData = readRequestBody(from: request)
        var lines = ["\(method) \(rawPath) HTTP/1.1", "Host: \(hostHeader)"]
        let skip: Set<String> = ["host", "connection", "content-length", "transfer-encoding", "accept-encoding"]
        for key in (request.allHTTPHeaderFields?.keys.sorted() ?? []) where !skip.contains(key.lowercased()) {
            if let value = request.allHTTPHeaderFields?[key] { lines.append("\(key): \(value)") }
        }
        lines.append("Accept-Encoding: identity")
        if !bodyData.isEmpty || ["POST", "PUT", "PATCH", "DELETE"].contains(method) {
            lines.append("Content-Length: \(bodyData.count)")
        }
        lines.append("Connection: close")
        var out = Data((lines.joined(separator: "\r\n") + "\r\n\r\n").utf8)
        out.append(bodyData)
        return out
    }

    private static func readRequestBody(from request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: 16_384)
        defer { buffer.deallocate() }
        while stream.hasBytesAvailable {
            let n = stream.read(buffer, maxLength: 16_384)
            guard n > 0 else { break }
            data.append(buffer, count: n)
        }
        return data
    }

    struct HeaderSplit { let headerEnd: Data.Index; let bodyStart: Data.Index }

    static func findHeaderDelimiter(in data: Data) -> HeaderSplit? {
        data.range(of: Data([0x0D, 0x0A, 0x0D, 0x0A])).map { HeaderSplit(headerEnd: $0.lowerBound, bodyStart: $0.upperBound) }
    }

    struct ParsedResponseHead {
        let response: HTTPURLResponse
        let isChunked: Bool
        let contentLength: Int?

        static func parse(data: Data, url: URL) -> ParsedResponseHead? {
            guard let text = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1) else { return nil }
            let lines = text.components(separatedBy: "\r\n")
            guard let statusLine = lines.first else { return nil }
            let parts = statusLine.split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true)
            guard parts.count >= 2, parts[0].uppercased().hasPrefix("HTTP/"), let statusCode = Int(parts[1]) else { return nil }
            var headers: [String: String] = [:]
            var isChunked = false
            var contentLength: Int?
            for line in lines.dropFirst() {
                guard let colon = line.firstIndex(of: ":") else { continue }
                let key = line[..<colon].trimmingCharacters(in: .whitespaces)
                let val = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
                let lower = key.lowercased()
                if lower == "transfer-encoding" && val.lowercased().contains("chunked") { isChunked = true }
                else if lower == "content-length", let len = Int(val), len >= 0 { contentLength = len }
                headers[key] = headers[key].map { "\($0), \(val)" } ?? val
            }
            guard let response = HTTPURLResponse(url: url, statusCode: statusCode, httpVersion: String(parts[0]), headerFields: headers) else { return nil }
            return ParsedResponseHead(response: response, isChunked: isChunked, contentLength: contentLength)
        }
    }

    struct ChunkedBodyDecoder {
        enum DecodeError: Error { case invalidChunkSize, invalidChunkTerminator }
        private enum State { case readingSize, readingBytes(Int), readingCRLF, readingTrailers, complete }
        private var buffer = Data()
        private var state: State = .readingSize
        var isComplete: Bool { if case .complete = state { true } else { false } }

        mutating func feed(_ data: Data) throws -> Data {
            buffer.append(data)
            var output = Data()
            let crlf = Data([0x0D, 0x0A])
            while !buffer.isEmpty {
                switch state {
                case .readingSize:
                    guard let end = buffer.range(of: crlf) else { return output }
                    let hex = String(decoding: buffer[..<end.lowerBound], as: UTF8.self).split(separator: ";", maxSplits: 1).first?.trimmingCharacters(in: .whitespaces) ?? ""
                    buffer.removeSubrange(..<end.upperBound)
                    guard let size = Int(hex, radix: 16), size >= 0 else { throw DecodeError.invalidChunkSize }
                    state = size == 0 ? .readingTrailers : .readingBytes(size)
                case .readingBytes(let remaining):
                    let take = min(remaining, buffer.count)
                    output.append(buffer.prefix(take))
                    buffer.removeFirst(take)
                    state = take == remaining ? .readingCRLF : .readingBytes(remaining - take)
                case .readingCRLF:
                    guard buffer.count >= 2 else { return output }
                    guard buffer.prefix(2) == crlf else { throw DecodeError.invalidChunkTerminator }
                    buffer.removeFirst(2)
                    state = .readingSize
                case .readingTrailers:
                    guard let end = buffer.range(of: crlf) else { return output }
                    let empty = end.lowerBound == buffer.startIndex
                    buffer.removeSubrange(..<end.upperBound)
                    if empty { state = .complete; return output }
                case .complete:
                    return output
                }
            }
            return output
        }
    }
}
