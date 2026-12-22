import Foundation

struct SseTelemetryData: Decodable, Sendable, Equatable {
    var timestamp: Date
    var dlMbps: Double
    var ulMbps: Double
    var rsrp: Double
    var sinr: Double
    var rsrq: Double
    var rssi: Double
    var signalQuality: SignalQuality
    var caSummary: String
    var primaryBand: String
    var carrierName: String
    var networkMode: String
    var eventMarker: String?
    var rfScore: Int? = nil
    var caBandwidthMhz: Double? = nil
    var servingPci: Int? = nil
    var servingArfcn: Int? = nil
    var servingRat: Int? = nil
    var lteRsrp: Double? = nil
    var lteSinr: Int? = nil
    var nrRsrp: Double? = nil
    var nrSinr: Int? = nil
}

struct SsePowerData: Decodable, Sendable, Equatable {
    var timestamp: Date
    var batteryPct: Int
    var chargingState: ChargingState? = nil
    var chargingWatts: Double? = nil
    var routerWatts: Double? = nil
    var scTuisoc: Int
}

struct SseClientsData: Decodable, Sendable, Equatable {
    var clients: [ConnectedClient]
}

struct SseEsimProgressData: Decodable, Sendable, Equatable {
    var timestamp: Date? = nil
    var sessionId: String? = nil
    var active: Bool? = nil
    var phase: EsimDownloadPhase
    var step: Int? = nil
    var totalSteps: Int? = nil
    var phaseLabel: String? = nil
    var iccidMasked: String? = nil
    var errorMessage: String? = nil
}

struct SseSmsReceivedData: Decodable, Sendable, Equatable {
    var otpCode: String?
    var message: SmsMessage
}

struct SseOtaStateData: Decodable, Sendable, Equatable {
    var timestamp: Date
    var trialActive: Bool
    var trialStatus: OtaTrialStatus
    var trialSecondsRemaining: Int? = nil
    var pendingVersion: String? = nil
    var progress: OtaProgress? = nil
}

struct SseLcdSettingsData: Decodable, Sendable, Equatable {
    var stealth: Bool
}

struct SseRouterAlertData: Decodable, Sendable, Equatable {
    let timestamp: Date
    let alert: RouterAlertEvent
}

enum SseEvent: Decodable, Sendable, Equatable {
    case telemetry(SseTelemetryData)
    case power(SsePowerData)
    case clients(SseClientsData)
    case esimProgress(SseEsimProgressData)
    case smsReceived(SseSmsReceivedData)
    case otaState(SseOtaStateData)
    case lcdSettings(SseLcdSettingsData)
    case wanState(SseWanStateData)
    case controlsEvent(SseControlsEventData)
    case routerAlert(SseRouterAlertData)
    case unknown(type: String)

    enum CodingKeys: String, CodingKey {
        case type, data
    }

    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let typeName = try container.decode(String.self, forKey: .type)
        switch typeName {
        case "Telemetry": self = .telemetry(try container.decode(SseTelemetryData.self, forKey: .data))
        case "Power": self = .power(try container.decode(SsePowerData.self, forKey: .data))
        case "Clients": self = .clients(try container.decode(SseClientsData.self, forKey: .data))
        case "EsimProgress": self = .esimProgress(try container.decode(SseEsimProgressData.self, forKey: .data))
        case "SmsReceived": self = .smsReceived(try container.decode(SseSmsReceivedData.self, forKey: .data))
        case "OtaState": self = .otaState(try container.decode(SseOtaStateData.self, forKey: .data))
        case "LcdSettings": self = .lcdSettings(try container.decode(SseLcdSettingsData.self, forKey: .data))
        case "WanState": self = .wanState(try container.decode(SseWanStateData.self, forKey: .data))
        case "ControlsEvent": self = .controlsEvent(try container.decode(SseControlsEventData.self, forKey: .data))
        case "RouterAlert": self = .routerAlert(try container.decode(SseRouterAlertData.self, forKey: .data))
        default: self = .unknown(type: typeName)
        }
    }
}
