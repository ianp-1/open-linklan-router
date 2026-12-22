import Foundation
import Network
import Security

/// Split-route HTTPS transport for SM-DP+ requests when the device is joined
/// to an offline router Wi-Fi SoftAP. Forces the connection onto the cellular
/// interface while preserving TLS 1.2+ and GSMA CI anchor verification.
enum SmdpCellularTransport {
    static func send(request: URLRequest, timeoutSeconds: TimeInterval) async throws -> (Data, HTTPURLResponse) {
        guard let url = request.url,
              url.scheme?.lowercased() == "https",
              let host = url.host, !host.isEmpty,
              let port = NWEndpoint.Port(rawValue: UInt16(url.port ?? 443)) else {
            throw AgentClientError.insecureEndpoint("SM-DP+ requires HTTPS")
        }

        let payload = serializeHttpsRequest(request, url: url, host: host)
        let session = CellularConnectionSession(
            host: host,
            port: port,
            url: url,
            payload: payload,
            timeoutSeconds: timeoutSeconds
        )
        return try await withTaskCancellationHandler {
            try await session.execute()
        } onCancel: {
            session.cancel()
        }
    }

    static func serializeHttpsRequest(_ request: URLRequest, url: URL, host: String) -> Data {
        let method = request.httpMethod?.uppercased() ?? "POST"
        let rawPath: String = {
            guard let comps = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return "/" }
            let path = comps.percentEncodedPath.isEmpty ? "/" : comps.percentEncodedPath
            return comps.percentEncodedQuery.flatMap { $0.isEmpty ? nil : "\(path)?\($0)" } ?? path
        }()
        let hostHeader = url.port.flatMap { $0 == 443 ? nil : "\(host):\($0)" } ?? host
        let bodyData = request.httpBody ?? Data()
        var lines = ["\(method) \(rawPath) HTTP/1.1", "Host: \(hostHeader)"]
        let skip: Set<String> = ["host", "connection", "content-length", "transfer-encoding", "accept-encoding"]
        for key in (request.allHTTPHeaderFields?.keys.sorted() ?? []) where !skip.contains(key.lowercased()) {
            if let value = request.allHTTPHeaderFields?[key] {
                lines.append("\(key): \(value)")
            }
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
}

private final class CellularConnectionSession: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.openlinklan.ios.smdp-cellular")
    private let host: String
    private let port: NWEndpoint.Port
    private let url: URL
    private let payload: Data
    private let timeoutSeconds: TimeInterval

    private var connection: NWConnection?
    private var timeoutWorkItem: DispatchWorkItem?
    private var continuation: CheckedContinuation<(Data, HTTPURLResponse), Error>?
    private var isDone = false
    private var headBuffer = Data()
    private var responseHead: TailscaleCleartextURLProtocol.ParsedResponseHead?
    private var bodyBuffer = Data()
    private var chunkedDecoder = TailscaleCleartextURLProtocol.ChunkedBodyDecoder()

    init(host: String, port: NWEndpoint.Port, url: URL, payload: Data, timeoutSeconds: TimeInterval) {
        self.host = host
        self.port = port
        self.url = url
        self.payload = payload
        self.timeoutSeconds = timeoutSeconds
    }

    func execute() async throws -> (Data, HTTPURLResponse) {
        try await withCheckedThrowingContinuation { cont in
            queue.async { [weak self] in
                guard let self else {
                    cont.resume(throwing: CancellationError())
                    return
                }
                guard !self.isDone else {
                    cont.resume(throwing: CancellationError())
                    return
                }
                self.continuation = cont
                self.startConnection()
            }
        }
    }

    func cancel() {
        queue.async { [weak self] in
            self?.finish(error: CancellationError())
        }
    }

    private func startConnection() {
        let tlsOptions = NWProtocolTLS.Options()
        sec_protocol_options_set_min_tls_protocol_version(tlsOptions.securityProtocolOptions, .TLSv12)
        sec_protocol_options_set_tls_server_name(tlsOptions.securityProtocolOptions, host)
        sec_protocol_options_set_verify_block(
            tlsOptions.securityProtocolOptions,
            { _, secTrust, completion in
                let trust = sec_trust_copy_ref(secTrust).takeRetainedValue()
                completion(GsmaTrustSessionDelegate.evaluate(trust))
            },
            queue
        )

        let parameters = NWParameters(tls: tlsOptions, tcp: NWProtocolTCP.Options())
        parameters.requiredInterfaceType = .cellular

        let conn = NWConnection(host: .name(host, nil), port: port, using: parameters)
        connection = conn

        if timeoutSeconds > 0 && timeoutSeconds.isFinite {
            let item = DispatchWorkItem { [weak self] in
                self?.finish(error: URLError(.timedOut))
            }
            timeoutWorkItem = item
            queue.asyncAfter(deadline: .now() + timeoutSeconds, execute: item)
        }

        conn.stateUpdateHandler = { [weak self] state in
            guard let self, !self.isDone else { return }
            switch state {
            case .ready:
                conn.send(content: self.payload, completion: .contentProcessed { [weak self] error in
                    guard let self, !self.isDone else { return }
                    if let error {
                        self.finish(error: error)
                        return
                    }
                    self.receiveLoop(conn: conn)
                })
            case .failed(let error):
                self.finish(error: error)
            case .waiting(let error):
                if case .posix(let code) = error,
                   code == .ECONNREFUSED || code == .ENETUNREACH || code == .EHOSTUNREACH {
                    self.finish(error: error)
                }
            default:
                break
            }
        }
        conn.start(queue: queue)
    }

    private func receiveLoop(conn: NWConnection) {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] data, _, isComplete, error in
            guard let self, !self.isDone else { return }
            if let data, !data.isEmpty {
                self.handleIncoming(data)
                if self.isDone { return }
            }
            if let error {
                if let head = self.responseHead, self.isBodyCompleteOnEOF(head: head) {
                    self.finishSuccess(head: head)
                } else {
                    self.finish(error: error)
                }
                return
            }
            if isComplete {
                if let head = self.responseHead {
                    self.finishSuccess(head: head)
                } else {
                    self.finish(error: URLError(.networkConnectionLost))
                }
                return
            }
            self.receiveLoop(conn: conn)
        }
    }

    private func handleIncoming(_ data: Data) {
        if let head = responseHead {
            appendBody(data, head: head)
            return
        }
        headBuffer.append(data)
        guard let split = TailscaleCleartextURLProtocol.findHeaderDelimiter(in: headBuffer) else { return }
        let headerData = Data(headBuffer[..<split.headerEnd])
        let bodyStart = Data(headBuffer[split.bodyStart...])
        headBuffer.removeAll(keepingCapacity: false)

        guard let parsed = TailscaleCleartextURLProtocol.ParsedResponseHead.parse(data: headerData, url: url) else {
            finish(error: URLError(.badServerResponse))
            return
        }
        responseHead = parsed
        let status = parsed.response.statusCode
        let noBody = status == 204 || status == 304 || ((100...199).contains(status) && status != 100 && status != 101)
        if noBody || parsed.contentLength == 0 {
            finishSuccess(head: parsed)
            return
        }
        if !bodyStart.isEmpty {
            appendBody(bodyStart, head: parsed)
        }
    }

    private func appendBody(_ data: Data, head: TailscaleCleartextURLProtocol.ParsedResponseHead) {
        if head.isChunked {
            do {
                let decoded = try chunkedDecoder.feed(data)
                if !decoded.isEmpty { bodyBuffer.append(decoded) }
                if chunkedDecoder.isComplete { finishSuccess(head: head) }
            } catch {
                finish(error: URLError(.cannotDecodeRawData))
            }
            return
        }
        let slice: Data = head.contentLength.map { data.prefix(max(0, $0 - bodyBuffer.count)) } ?? data
        bodyBuffer.append(slice)
        if let expected = head.contentLength, bodyBuffer.count >= expected {
            finishSuccess(head: head)
        }
    }

    private func isBodyCompleteOnEOF(head: TailscaleCleartextURLProtocol.ParsedResponseHead) -> Bool {
        if head.isChunked { return chunkedDecoder.isComplete }
        return head.contentLength.map { bodyBuffer.count >= $0 } ?? true
    }

    private func finishSuccess(head: TailscaleCleartextURLProtocol.ParsedResponseHead) {
        guard !isDone else { return }
        isDone = true
        timeoutWorkItem?.cancel()
        timeoutWorkItem = nil
        connection?.cancel()
        connection = nil
        let cont = continuation
        continuation = nil
        cont?.resume(returning: (bodyBuffer, head.response))
    }

    private func finish(error: Error) {
        guard !isDone else { return }
        isDone = true
        timeoutWorkItem?.cancel()
        timeoutWorkItem = nil
        connection?.cancel()
        connection = nil
        let cont = continuation
        continuation = nil
        cont?.resume(throwing: error)
    }
}
