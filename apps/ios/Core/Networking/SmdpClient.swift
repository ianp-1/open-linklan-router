import CryptoKit
import Foundation
import Security

struct SmdpStatusCodeData: Codable, Sendable, Equatable {
    var subjectCode: String?
    var reasonCode: String?
    var subjectIdentifier: String?
    var message: String?

    var summary: String {
        var parts: [String] = []
        if let subjectCode, !subjectCode.isEmpty { parts.append("subjectCode=\(subjectCode)") }
        if let reasonCode, !reasonCode.isEmpty { parts.append("reasonCode=\(reasonCode)") }
        if let subjectIdentifier, !subjectIdentifier.isEmpty { parts.append("subjectIdentifier=\(subjectIdentifier)") }
        if let message, !message.isEmpty { parts.append(message) }
        return parts.joined(separator: " ")
    }
}

struct SmdpFunctionExecutionStatus: Codable, Sendable, Equatable {
    var status: String?
    var statusCodeData: SmdpStatusCodeData?
}

struct SmdpResponseHeader: Codable, Sendable, Equatable {
    var functionExecutionStatus: SmdpFunctionExecutionStatus?
}

private struct SmdpHeaderEnvelope: Decodable, Sendable {
    var header: SmdpResponseHeader?
}

enum SmdpError: LocalizedError, Sendable, Equatable {
    case functionFailed(status: String, statusCodeData: SmdpStatusCodeData?)

    var errorDescription: String? {
        switch self {
        case .functionFailed(let status, let data):
            let detail = data?.summary ?? ""
            return detail.isEmpty ? "SM-DP+ \(status)" : "SM-DP+ \(status): \(detail)"
        }
    }
}

struct SmdpInitiateAuthRequest: Codable, Sendable, Equatable {
    var euiccChallenge: String
    var euiccInfo1: String
    var smdpAddress: String
}

struct SmdpInitiateAuthResponse: Codable, Sendable, Equatable {
    var transactionId: String
    var serverSigned1: String
    var serverSignature1: String
    var euiccCiPkIdToBeUsed: String
    var serverCertificate: String

    private enum CodingKeys: String, CodingKey {
        case transactionId, serverSigned1, serverSignature1
        case euiccCiPKIdToBeUsed
        case euiccCiPkIdToBeUsed
        case serverCertificate
    }

    init(
        transactionId: String,
        serverSigned1: String,
        serverSignature1: String,
        euiccCiPkIdToBeUsed: String,
        serverCertificate: String
    ) {
        self.transactionId = transactionId
        self.serverSigned1 = serverSigned1
        self.serverSignature1 = serverSignature1
        self.euiccCiPkIdToBeUsed = euiccCiPkIdToBeUsed
        self.serverCertificate = serverCertificate
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        transactionId = try c.decode(String.self, forKey: .transactionId)
        serverSigned1 = try c.decode(String.self, forKey: .serverSigned1)
        serverSignature1 = try c.decode(String.self, forKey: .serverSignature1)
        if let canonical = try c.decodeIfPresent(String.self, forKey: .euiccCiPKIdToBeUsed) {
            euiccCiPkIdToBeUsed = canonical
        } else {
            euiccCiPkIdToBeUsed = try c.decode(String.self, forKey: .euiccCiPkIdToBeUsed)
        }
        serverCertificate = try c.decode(String.self, forKey: .serverCertificate)
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(transactionId, forKey: .transactionId)
        try c.encode(serverSigned1, forKey: .serverSigned1)
        try c.encode(serverSignature1, forKey: .serverSignature1)
        try c.encode(euiccCiPkIdToBeUsed, forKey: .euiccCiPKIdToBeUsed)
        try c.encode(serverCertificate, forKey: .serverCertificate)
    }
}

struct SmdpAuthenticateClientRequest: Codable, Sendable, Equatable {
    var transactionId: String
    var authenticateServerResponse: String
}

struct SmdpAuthenticateClientResponse: Codable, Sendable, Equatable {
    var transactionId: String
    var profileMetadata: String?
    var smdpSigned2: String?
    var smdpSignature2: String?
    var smdpCertificate: String?

    private enum CodingKeys: String, CodingKey {
        case transactionId, profileMetadata, smdpSigned2, smdpSignature2, smdpCertificate
    }

    init(
        transactionId: String,
        profileMetadata: String? = nil,
        smdpSigned2: String? = nil,
        smdpSignature2: String? = nil,
        smdpCertificate: String? = nil
    ) {
        self.transactionId = transactionId
        self.profileMetadata = profileMetadata
        self.smdpSigned2 = smdpSigned2
        self.smdpSignature2 = smdpSignature2
        self.smdpCertificate = smdpCertificate
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        transactionId = try c.decode(String.self, forKey: .transactionId)
        smdpSigned2 = try c.decodeIfPresent(String.self, forKey: .smdpSigned2)
        smdpSignature2 = try c.decodeIfPresent(String.self, forKey: .smdpSignature2)
        smdpCertificate = try c.decodeIfPresent(String.self, forKey: .smdpCertificate)
        // Tolerate missing, null, or legacy JSON object profileMetadata.
        profileMetadata = (try? c.decodeIfPresent(String.self, forKey: .profileMetadata)) ?? nil
    }
}

struct SmdpGetBppRequest: Codable, Sendable, Equatable {
    var transactionId: String
    var prepareDownloadResponse: String
}

struct SmdpGetBppResponse: Codable, Sendable, Equatable {
    var transactionId: String
    var boundProfilePackage: String?
}

struct SmdpCancelSessionRequest: Codable, Sendable, Equatable {
    var transactionId: String
    var cancelSessionResponse: String?
}

struct SmdpHandleNotificationRequest: Codable, Sendable, Equatable {
    var pendingNotification: String
}

private struct BerTlv: Sendable {
    let tag: UInt32
    let value: ArraySlice<UInt8>
    let nextIndex: Int
}

final class GsmaTrustSessionDelegate: NSObject, URLSessionDelegate, Sendable {
    static let shared = GsmaTrustSessionDelegate()
    private static let anchorBase64: [String] = [
        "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",
    ]
    static let anchors: [SecCertificate] = anchorBase64.compactMap { b64 in
        guard let data = Data(base64Encoded: b64) else { return nil }
        return SecCertificateCreateWithData(nil, data as CFData)
    }

    static func evaluate(_ trust: SecTrust) -> Bool {
        SecTrustSetAnchorCertificates(trust, anchors as CFArray)
        SecTrustSetAnchorCertificatesOnly(trust, false)
        var cfError: CFError?
        return SecTrustEvaluateWithError(trust, &cfError)
    }

    func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        if Self.evaluate(trust) {
            completionHandler(.useCredential, URLCredential(trust: trust))
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }
}

actor SmdpClient {
    typealias CellularFallbackHandler = @Sendable (URLRequest, TimeInterval) async throws -> (Data, HTTPURLResponse)

    static let adminProtocol = "gsma/rsp/v2.2.2"
    static let userAgent = "gsma-rsp-lpad"
    static let bundledGsmaAnchorCount = GsmaTrustSessionDelegate.anchors.count

    private let session: URLSession
    private let timeoutSeconds: TimeInterval
    private let cellularFallback: CellularFallbackHandler?
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    init(
        timeoutSeconds: TimeInterval = 30,
        protocolClasses: [AnyClass]? = nil,
        cellularFallback: CellularFallbackHandler? = nil
    ) {
        self.timeoutSeconds = timeoutSeconds
        if let cellularFallback {
            self.cellularFallback = cellularFallback
        } else if protocolClasses == nil {
            self.cellularFallback = { req, timeout in
                try await SmdpCellularTransport.send(request: req, timeoutSeconds: timeout)
            }
        } else {
            self.cellularFallback = nil
        }
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = timeoutSeconds
        config.timeoutIntervalForResource = timeoutSeconds
        config.httpShouldSetCookies = false
        if let protocolClasses { config.protocolClasses = protocolClasses }
        session = URLSession(configuration: config, delegate: GsmaTrustSessionDelegate.shared, delegateQueue: nil)
    }

    deinit {
        session.finishTasksAndInvalidate()
    }

    func initiateAuthentication(smdpHost: String, req: SmdpInitiateAuthRequest) async throws -> SmdpInitiateAuthResponse {
        try await postJSON(smdpHost: smdpHost, path: "gsma/rsp2/es9plus/initiateAuthentication", body: req)
    }

    func authenticateClient(smdpHost: String, req: SmdpAuthenticateClientRequest) async throws -> SmdpAuthenticateClientResponse {
        try await postJSON(smdpHost: smdpHost, path: "gsma/rsp2/es9plus/authenticateClient", body: req)
    }

    func getBoundProfilePackage(smdpHost: String, req: SmdpGetBppRequest) async throws -> SmdpGetBppResponse {
        try await postJSON(smdpHost: smdpHost, path: "gsma/rsp2/es9plus/getBoundProfilePackage", body: req)
    }

    func cancelSession(smdpHost: String, req: SmdpCancelSessionRequest) async throws {
        _ = try await send(smdpHost: smdpHost, path: "gsma/rsp2/es9plus/cancelSession", body: req)
    }

    func handleNotification(smdpHost: String, pendingNotification: String) async throws {
        let req = SmdpHandleNotificationRequest(pendingNotification: Self.stripAsciiWhitespace(pendingNotification))
        _ = try await send(smdpHost: smdpHost, path: "gsma/rsp2/es9plus/handleNotification", body: req)
    }

    static func stripAsciiWhitespace(_ value: String) -> String {
        var out = String()
        out.reserveCapacity(value.utf8.count)
        for scalar in value.unicodeScalars {
            switch scalar.value {
            case 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20: continue
            default: out.unicodeScalars.append(scalar)
            }
        }
        return out
    }

    static func decodeBase64(_ value: String) -> Data? {
        Data(base64Encoded: stripAsciiWhitespace(value))
    }

    static func smdpSigned2RequiresConfirmationCode(_ b64: String) -> Bool {
        guard let data = decodeBase64(b64), !data.isEmpty else { return false }
        let bytes = [UInt8](data)
        guard let root = parseNextTlv(in: bytes, from: 0, end: bytes.count), root.tag == 0x30 else {
            return false
        }
        var cursor = root.value.startIndex
        let end = root.value.endIndex
        while cursor < end {
            guard let child = parseNextTlv(in: bytes, from: cursor, end: end) else { return false }
            if child.tag == 0x01 {
                return child.value.first.map { $0 != 0 } ?? false
            }
            cursor = child.nextIndex
        }
        return false
    }

    private static func parseNextTlv(in bytes: [UInt8], from start: Int, end: Int) -> BerTlv? {
        var idx = start
        guard idx < end else { return nil }
        var tag = UInt32(bytes[idx])
        idx += 1
        if (tag & 0x1F) == 0x1F {
            var extra = 0
            while true {
                guard idx < end, extra < 3 else { return nil }
                let nextByte = bytes[idx]
                idx += 1
                extra += 1
                tag = (tag << 8) | UInt32(nextByte)
                if (nextByte & 0x80) == 0 { break }
            }
        }
        guard idx < end else { return nil }
        let lenByte = bytes[idx]
        idx += 1
        let length: Int
        if (lenByte & 0x80) == 0 {
            length = Int(lenByte)
        } else {
            let numLenBytes = Int(lenByte & 0x7F)
            guard numLenBytes > 0, numLenBytes <= 4, idx + numLenBytes <= end else { return nil }
            var acc: UInt64 = 0
            for _ in 0..<numLenBytes {
                acc = (acc << 8) | UInt64(bytes[idx])
                idx += 1
            }
            guard acc <= UInt64(end - idx) else { return nil }
            length = Int(acc)
        }
        guard length <= end - idx else { return nil }
        let valueEnd = idx + length
        return BerTlv(tag: tag, value: bytes[idx..<valueEnd], nextIndex: valueEnd)
    }

    static func computeHashCc(confirmationCode: String, transactionIdHex: String) -> String? {
        guard let txBytes = Data(hexString: transactionIdHex) else { return nil }
        let inner = Data(SHA256.hash(data: Data(confirmationCode.utf8)))
        return SHA256.hash(data: inner + txBytes).map { String(format: "%02x", $0) }.joined()
    }

    private func validateExecutionStatus(in data: Data) throws {
        guard !data.isEmpty,
              let envelope = try? decoder.decode(SmdpHeaderEnvelope.self, from: data),
              let exec = envelope.header?.functionExecutionStatus,
              let status = exec.status else {
            return
        }
        switch status {
        case "Executed-Success", "Executed-WithWarning":
            return
        default:
            throw SmdpError.functionFailed(status: status, statusCodeData: exec.statusCodeData)
        }
    }

    static func shouldFallbackToCellular(for error: Error) -> Bool {
        if error is CancellationError || Task.isCancelled { return false }
        guard let urlError = error as? URLError else { return false }
        switch urlError.code {
        case .notConnectedToInternet,
             .timedOut,
             .cannotFindHost,
             .dnsLookupFailed,
             .cannotConnectToHost,
             .networkConnectionLost,
             .internationalRoamingOff,
             .dataNotAllowed,
             .resourceUnavailable:
            return true
        default:
            return false
        }
    }

    private func send<Req: Encodable>(smdpHost: String, path: String, body: Req) async throws -> Data {
        let trimmed = smdpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.hasPrefix("http://"),
              let base = URL(string: trimmed.hasPrefix("https://") ? trimmed : "https://\(trimmed)"),
              base.scheme?.lowercased() == "https",
              let host = base.host, !host.isEmpty else {
            throw AgentClientError.insecureEndpoint("SM-DP+ requires HTTPS")
        }
        var request = URLRequest(url: base.appending(path: path))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue(Self.adminProtocol, forHTTPHeaderField: "X-Admin-Protocol")
        request.setValue(Self.userAgent, forHTTPHeaderField: "User-Agent")
        request.httpBody = try encoder.encode(body)

        let data: Data
        let http: HTTPURLResponse
        do {
            let (respData, response) = try await session.data(for: request)
            guard let httpResp = response as? HTTPURLResponse else { throw AgentClientError.invalidResponse }
            data = respData
            http = httpResp
        } catch {
            guard let cellularFallback, Self.shouldFallbackToCellular(for: error) else { throw error }
            (data, http) = try await cellularFallback(request, timeoutSeconds)
        }
        try validateExecutionStatus(in: data)
        guard (200...299).contains(http.statusCode) else { throw AgentClientError.httpStatus(http.statusCode) }
        return data
    }

    private func postJSON<Req: Encodable, Resp: Decodable>(smdpHost: String, path: String, body: Req) async throws -> Resp {
        try decoder.decode(Resp.self, from: try await send(smdpHost: smdpHost, path: path, body: body))
    }
}

private extension Data {
    init?(hexString: String) {
        let stripped = SmdpClient.stripAsciiWhitespace(hexString)
        guard !stripped.isEmpty else { return nil }
        let clean = stripped.count.isMultiple(of: 2) ? stripped : "0" + stripped
        var bytes = Data(capacity: clean.count / 2)
        var idx = clean.startIndex
        while idx < clean.endIndex {
            let next = clean.index(idx, offsetBy: 2)
            guard let byte = UInt8(clean[idx..<next], radix: 16) else { return nil }
            bytes.append(byte)
            idx = next
        }
        self = bytes
    }
}
