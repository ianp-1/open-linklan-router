import Foundation

enum TelemetryClientSource: String, Codable, Sendable, Equatable {
    case web
    case ios
    case lcd
}

enum ObservabilityLogLevel: String, Codable, CaseIterable, Sendable, Equatable {
    case error, warn, info, debug

    var severityNumber: Int {
        switch self {
        case .error: 17
        case .warn: 13
        case .info: 9
        case .debug: 5
        }
    }

    var severityText: String {
        rawValue.uppercased()
    }
}

struct ObservabilityStatus: Codable, Sendable, Equatable {
    var enabled: Bool
    var endpoint: String
    var serviceName: String
    var tracesEnabled: Bool
    var logsEnabled: Bool
    var metricsEnabled: Bool
    var logLevel: ObservabilityLogLevel
    var metricsIntervalS: Int
    var headersConfigured: Bool? = nil
    var headerKeys: [String]
    var lastExportOkAt: String? = nil
    var lastError: String?
    var exportedSpans: UInt64
    var exportedLogs: UInt64? = nil
    var exportedMetrics: UInt64? = nil
    var droppedItems: UInt64? = nil
    var envOverride: Bool
}

struct ObservabilityTestResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var durationMs: UInt64
    var traceId: String
    var error: String?
}

struct ObservabilityUpdateRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var endpoint: String
    var serviceName: String?
    var tracesEnabled: Bool
    var logsEnabled: Bool
    var metricsEnabled: Bool
    var logLevel: ObservabilityLogLevel
    var metricsIntervalS: Int
    var headers: [String: String]? = nil
}

struct ClientSpanEvent: Codable, Sendable, Equatable {
    var traceId: String
    var spanId: String
    var parentSpanId: String?
    var name: String
    var kind: String?
    var startUnixNs: UInt64
    var endUnixNs: UInt64
    var statusCode: String?
    var statusMessage: String?
    var attributes: [String: String]
}

struct ClientLogEvent: Codable, Sendable, Equatable {
    var timestampUnixNs: UInt64
    var severity: ObservabilityLogLevel
    var body: String
    var traceId: String?
    var spanId: String?
    var attributes: [String: String]
}

struct ClientTelemetryBatch: Codable, Sendable, Equatable {
    var source: TelemetryClientSource
    var appVersion: String?
    var spans: [ClientSpanEvent]
    var logs: [ClientLogEvent]
}

struct ClientTelemetryIngestResponse: Codable, Sendable, Equatable {
    var enabled: Bool
    var acceptedSpans: UInt32
    var acceptedLogs: UInt32
    var dropped: UInt32
}
