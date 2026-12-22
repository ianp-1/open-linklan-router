import Foundation
import XCTest
@testable import OpenLinklan

final class Locked<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value

    init(_ value: Value) { self.value = value }

    func withLock<R>(_ body: (inout Value) -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body(&value)
    }

    var current: Value { withLock { $0 } }
}

struct StubProber: EndpointProbing {
    let reachable: Set<String>
    func isReachable(_ url: URL) async -> Bool { reachable.contains(url.absoluteString) }
}

enum TestFixtures {
    private final class Anchor {}

    static func data(_ name: String, subdirectory: String = "fixtures") throws -> Data {
        let bundle = Bundle(for: Anchor.self)
        guard let url = bundle.url(forResource: name, withExtension: nil, subdirectory: subdirectory) else {
            throw NSError(domain: "TestFixtures", code: 1, userInfo: [NSLocalizedDescriptionKey: "Missing fixture \(subdirectory)/\(name)"])
        }
        return try Data(contentsOf: url)
    }
}

func httpResponse(_ url: URL, status: Int = 200, headers: [String: String]? = nil) -> HTTPURLResponse {
    HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)!
}

final class MockURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest) throws -> (HTTPURLResponse, Data)
    private static let handlers = Locked<[String: Handler]>([:])

    static func setHandler(forHost host: String, handler: @escaping Handler) {
        handlers.withLock { $0[host] = handler }
    }

    static func removeHandler(forHost host: String) {
        _ = handlers.withLock { $0.removeValue(forKey: host) }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let host = request.url?.host ?? ""
        let hostPort = request.url?.port.map { "\(host):\($0)" }
        let handler = Self.handlers.withLock { map in
            hostPort.flatMap { map[$0] } ?? map[host]
        }
        guard let handler else {
            client?.urlProtocol(self, didFailWithError: URLError(.cannotFindHost))
            return
        }
        do {
            let (response, data) = try handler(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            if !data.isEmpty { client?.urlProtocol(self, didLoad: data) }
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}
