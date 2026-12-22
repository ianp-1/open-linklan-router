import Foundation

struct AirplaneModeResponse: Codable, Sendable, Equatable {
    var enabled: Bool
}

struct MobileDataRequest: Codable, Sendable, Equatable {
    var mobileDataEnabled: Bool
    var dataRoamingEnabled: Bool
}

struct NrModeResponse: Codable, Sendable, Equatable {
    var nrMode: NrMode
}

struct BandEntry: Codable, Sendable, Equatable, Identifiable {
    var id: Int { band }
    var band: Int
    var label: String
    var supported: Bool
    var enabled: Bool
}

struct CellLockState: Codable, Sendable, Equatable {
    var locked: Bool
    var rat: CellLockRat?
    var arfcn: Int?
    var pci: Int?
    var lockMode: Int?
    var gsm1900: Bool? = nil
}

struct CellLockRequest: Codable, Sendable, Equatable {
    var rat: CellLockRat
    var arfcn: Int
    var pci: Int? = nil
    var lockMode: Int
    var gsm1900: Bool? = nil
}

struct ModemBandsState: Codable, Sendable, Equatable {
    var gsmMask: String
    var umtsMask: String
    var lteMask: String
    var nrMask: String
    var nrCapMask: String
    var lteBands: [BandEntry]
    var nrBands: [BandEntry]
    var cellLock: CellLockState
}

struct SetModemBandsRequest: Codable, Sendable, Equatable {
    var lteBands: [Int]
    var nrBands: [Int]
}

struct ModemResetDefaultsResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var airplaneMode: Bool
    var mobileDataEnabled: Bool
    var nrMode: NrMode
    var cellLock: CellLockState
    var bands: ModemBandsState
}

struct PlmnSelectRequest: Codable, Sendable, Equatable {
    var mode: PlmnSelectMode
    var mccMnc: String? = nil
    var rat: String? = nil
}

struct PlmnSelectResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var mode: PlmnSelectMode
    var operatorName: String
    var mccMnc: String? = nil

    enum CodingKeys: String, CodingKey {
        case ok, mode, mccMnc
        case operatorName = "operator"
    }
}

struct PlmnNetwork: Codable, Sendable, Equatable, Identifiable {
    var id: String { "\(mccMnc)-\(rat)" }
    var status: String
    var operatorLong: String
    var mccMnc: String
    var rat: String
}

struct PlmnScanResponse: Codable, Sendable, Equatable {
    var networks: [PlmnNetwork]
}

struct UssdResponse: Codable, Sendable, Equatable {
    var status: Int
    var response: String
    var dcs: Int
}

struct ApnProfile: Codable, Sendable, Equatable, Identifiable {
    var id: Int
    var name: String
    var apn: String
    var protocolName: String
    var roamingProtocol: String
    var type: String
    var mtu: Int?
    var active: Bool
    var mcc: String? = nil
    var mnc: String? = nil
    var user: String? = nil
    var hasPassword: Bool? = nil
    var authType: Int? = nil
    var proxy: String? = nil
    var port: Int? = nil

    enum CodingKeys: String, CodingKey {
        case id, name, apn, roamingProtocol, type, mtu, active
        case mcc, mnc, user, hasPassword, authType, proxy, port
        case protocolName = "protocol"
    }
}

struct ApnListResponse: Codable, Sendable, Equatable {
    var apns: [ApnProfile]
}

struct UpdateApnRequest: Codable, Sendable, Equatable {
    var id: Int?
    var name: String
    var apn: String
    var protocolName: String = "IPV4V6"
    var roamingProtocol: String = "IPV4V6"
    var type: String = "default,supl"
    var mtu: Int? = 1420
    var user: String? = nil
    var password: String? = nil
    var authType: Int? = nil
    var proxy: String? = nil
    var port: Int? = nil
    var mcc: String? = nil
    var mnc: String? = nil

    enum CodingKeys: String, CodingKey {
        case id, name, apn, roamingProtocol, type, mtu
        case user, password, authType, proxy, port, mcc, mnc
        case protocolName = "protocol"
    }
}

struct AtCommandResponse: Codable, Sendable, Equatable {
    var command: String
    var response: String
    var ok: Bool
    var cmeError: Int?
    var blockedByDenylist: Bool
    var durationMs: Int
}

struct SmsMessage: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var threadId: String
    var address: String
    var body: String
    var direction: String
    var slot: Int
    var timestamp: Date
    var unread: Bool
    var otpCode: String?
    var deliveryStatus: SmsDeliveryStatus
    var segments: Int
    var encoding: SmsEncoding
}

struct SmsThread: Codable, Sendable, Equatable, Identifiable {
    var id: String { threadId }
    var threadId: String
    var address: String
    var lastMessageAt: Date
    var unreadCount: Int
    var latestOtpCode: String?
    var messages: [SmsMessage]
}

struct SmsThreadsResponse: Codable, Sendable, Equatable {
    var totalUnread: Int
    var threads: [SmsThread]
}

struct SendSmsRequest: Codable, Sendable, Equatable {
    var recipient: String
    var body: String
    var slot: Int? = 1
}

struct DeleteSmsResponse: Codable, Sendable, Equatable {
    var deletedCount: Int
}

struct MarkSmsReadRequest: Codable, Sendable, Equatable {
    var threadId: String? = nil
    var messageId: String? = nil
}

struct SmsForwardTestResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var sink: String
    var statusCode: Int?
    var message: String
}

struct SmsForwardQueueEntry: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var sink: String
    var messageId: String
    var attempts: Int
    var nextRetryAt: Date
    var lastError: String? = nil
}

enum DefaultQueueMaxEntries: DefaultValueProvider { static var defaultValue: Int { 50 } }
enum DefaultSmtpSink: DefaultValueProvider { static var defaultValue: SmsForwardingSinks.SmtpSink { .init() } }
enum DefaultSmsToSmsSink: DefaultValueProvider { static var defaultValue: SmsForwardingSinks.SmsToSmsSink { .init() } }
enum DefaultApnsSink: DefaultValueProvider { static var defaultValue: SmsForwardingSinks.ApnsSink { .init() } }
enum DefaultWebPushSink: DefaultValueProvider { static var defaultValue: WebPushSinkStatus { .default } }

struct SmsForwardQueueStatus: Codable, Sendable, Equatable {
    @CodableDefault<DefaultQueueMaxEntries> var maxEntries: Int = 50
    var pendingCount: Int
    @DefaultEmpty var entries: [SmsForwardQueueEntry] = []
}

struct WebPushSinkStatus: Codable, Sendable, Equatable {
    static let `default` = WebPushSinkStatus()

    @CodableDefault<DefaultFalse> var enabled: Bool = false
    @CodableDefault<DefaultZeroInt> var subscriptionCount: Int = 0
}

struct WebPushSubscriptionSummary: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var label: String
    var endpointHost: String
    var createdAt: Date
    var lastSuccessAt: Date? = nil
    var lastError: String? = nil
}

struct WebPushSubscriptionsResponse: Codable, Sendable, Equatable {
    var vapidPublicKey: String
    var subscriptions: [WebPushSubscriptionSummary]
}

struct WebPushVapidKeyResponse: Codable, Sendable, Equatable {
    var publicKey: String
    var subject: String
    var subscriptionCount: Int
}

struct SmsForwardingSinks: Codable, Sendable, Equatable {
    struct BarkSink: Codable, Sendable, Equatable {
        var enabled: Bool = false
        var serverUrl: String? = nil
        @CodableDefault<DefaultFalse> var e2eConfigured: Bool = false
        @CodableDefault<DefaultTrue> var timeSensitive: Bool = true
    }

    struct NtfySink: Codable, Sendable, Equatable {
        var enabled: Bool = false
        var topicUrl: String? = nil
        @CodableDefault<DefaultFalse> var authConfigured: Bool = false
    }

    struct WebhookSink: Codable, Sendable, Equatable {
        var enabled: Bool = false
        var url: String? = nil
        @CodableDefault<DefaultFalse> var hmacConfigured: Bool = false
    }

    struct SmtpSink: Codable, Sendable, Equatable {
        @CodableDefault<DefaultFalse> var enabled: Bool = false
        var host: String? = nil
        var port: Int? = nil
        var recipient: String? = nil
        @CodableDefault<DefaultFalse> var authConfigured: Bool = false
    }

    struct SmsToSmsSink: Codable, Sendable, Equatable {
        @CodableDefault<DefaultFalse> var enabled: Bool = false
        @DefaultEmpty var allowlist: [String] = []
    }

    struct ApnsSink: Codable, Sendable, Equatable {
        @CodableDefault<DefaultFalse> var enabled: Bool = false
        @CodableDefault<DefaultFalse> var paidTeamOptedIn: Bool = false
        @CodableDefault<DefaultZeroInt> var deviceCount: Int = 0
    }

    var bark: BarkSink
    var ntfy: NtfySink
    var webhook: WebhookSink
    @CodableDefault<DefaultSmtpSink> var smtp: SmtpSink = SmtpSink()
    @CodableDefault<DefaultSmsToSmsSink> var smsToSms: SmsToSmsSink = SmsToSmsSink()
    @CodableDefault<DefaultApnsSink> var apns: ApnsSink = ApnsSink()
    @CodableDefault<DefaultWebPushSink> var webPush: WebPushSinkStatus = .default
}

struct SmsForwardingConfig: Codable, Sendable, Equatable {
    var enabled: Bool
    var extractOtp: Bool
    var sinks: SmsForwardingSinks
    var retryQueue: SmsForwardQueueStatus
}

struct SmsForwardingUpdateRequest: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var enabled: Bool
    var extractOtp: Bool
    var barkEnabled: Bool? = nil
    var barkUrl: String? = nil
    var barkKey: String? = nil
    var barkTimeSensitive: Bool? = nil
    var ntfyEnabled: Bool? = nil
    var ntfyTopicUrl: String? = nil
    var ntfyToken: String? = nil
    var webhookEnabled: Bool? = nil
    var webhookUrl: String? = nil
    var webhookHmacSecret: String? = nil
    var smtpEnabled: Bool? = nil
    var smtpHost: String? = nil
    var smtpPort: Int? = nil
    var smtpRecipient: String? = nil
    var smtpPassword: String? = nil
    var smsToSmsEnabled: Bool? = nil
    var smsToSmsAllowlist: [String]? = nil
    var apnsEnabled: Bool? = nil
    var apnsPaidTeamOptedIn: Bool? = nil
    var webPushEnabled: Bool? = nil

    var description: String {
        "SmsForwardingUpdateRequest(enabled: \(enabled), extractOtp: \(extractOtp), barkKey: \(barkKey == nil ? "nil" : "<redacted>"), ntfyToken: \(ntfyToken == nil ? "nil" : "<redacted>"), webhookHmacSecret: \(webhookHmacSecret == nil ? "nil" : "<redacted>"), smtpPassword: \(smtpPassword == nil ? "nil" : "<redacted>"))"
    }

    var debugDescription: String { description }
}
