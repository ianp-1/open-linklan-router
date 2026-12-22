import Foundation

// MARK: - Lossy RF Engine Enums (contract-aligned, forward-compatible)

enum RfPresetTag: Sendable {}
typealias RfPreset = LossyString<RfPresetTag>
extension LossyString where Tag == RfPresetTag {
    static let auto = Self(rawValue: "auto")
    static let fiveGMidband = Self(rawValue: "5g_midband")
    static let longRange = Self(rawValue: "long_range")
    static let coolLte = Self(rawValue: "cool_lte")

    static let allKnown: [Self] = [.auto, .fiveGMidband, .longRange, .coolLte]

    var displayLabel: String {
        switch self {
        case .auto: "Automatic"
        case .fiveGMidband: "Fastest 5G"
        case .longRange: "Best Range"
        case .coolLte: "Cooler Operation"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var shortDescription: String {
        switch self {
        case .auto: "Best balance of speed and coverage."
        case .fiveGMidband: "Prefers high-speed 5G bands."
        case .longRange: "Better indoor and rural reach."
        case .coolLte: "Uses 4G LTE to reduce heat."
        default: "Custom signal priority."
        }
    }
}

enum RfMobilityStateTag: Sendable {}
typealias RfMobilityState = LossyString<RfMobilityStateTag>
extension LossyString where Tag == RfMobilityStateTag {
    static let stationary = Self(rawValue: "stationary")
    static let mobile = Self(rawValue: "mobile")

    var displayLabel: String {
        switch self {
        case .stationary: "Stationary"
        case .mobile: "Mobile"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

enum RfAutoStateTag: Sendable {}
typealias RfAutoState = LossyString<RfAutoStateTag>
extension LossyString where Tag == RfAutoStateTag {
    static let disabled = Self(rawValue: "disabled")
    static let monitoring = Self(rawValue: "monitoring")
    static let healing = Self(rawValue: "healing")
    static let sweeping = Self(rawValue: "sweeping")
    static let rollbackPending = Self(rawValue: "rollback_pending")
    static let pausedMobile = Self(rawValue: "paused_mobile")
    static let pausedEsim = Self(rawValue: "paused_esim")

    var displayLabel: String {
        switch self {
        case .disabled: "Off"
        case .monitoring: "Active"
        case .healing: "Recovering"
        case .sweeping: "Optimizing"
        case .rollbackPending: "Testing Change"
        case .pausedMobile: "Paused (Moving)"
        case .pausedEsim: "Paused (eSIM)"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var isActionable: Bool {
        switch self {
        case .sweeping, .healing, .rollbackPending: true
        default: false
        }
    }
}

extension LossyString where Tag == SignalQualityTag {
    static func from(rsrp: Double) -> Self {
        guard rsrp.isFinite && rsrp < 0.0 else { return .weak }
        if rsrp >= -85.0 { return .strong }
        if rsrp >= -95.0 { return .good }
        if rsrp >= -105.0 { return .fair }
        return .weak
    }
}

// MARK: - RF Diagnostics & Dual-Leg Telemetry Models

struct NeighborCell: Codable, Sendable, Equatable, Identifiable {
    var rat: String
    var band: String?
    var pci: Int
    var arfcn: Int
    var rsrp: Double
    var rsrq: Double
    var sinr: Double
    var serving: Bool

    var id: String { "\(rat)-\(pci)-\(arfcn)-\(serving ? "s" : "n")" }

    var signalQuality: SignalQuality {
        SignalQuality.from(rsrp: rsrp)
    }

    var bandLabel: String {
        if let band, !band.isEmpty {
            return "\(rat) · \(band)"
        }
        return rat
    }
}

struct LteAnchorMetrics: Codable, Sendable, Equatable {
    var rsrp: Double
    var rsrq: Double
    var sinr: Double
    var rssi: Double
    var band: String
}

typealias NrLegMetrics = LteAnchorMetrics

struct ModemThermalThrottle: Codable, Sendable, Equatable {
    var txBackoffLteDb: Int
    var txBackoffNrDb: Int
    var caThrottled: Bool
    var scgOff: Bool
    var coolerLevelLte: Int
    var coolerLevelNr: Int
    var paThrottled: Bool

    var isThrottled: Bool {
        txBackoffLteDb > 0
            || txBackoffNrDb > 0
            || caThrottled
            || scgOff
            || coolerLevelLte > 0
            || coolerLevelNr > 0
            || paThrottled
    }

    var activeReasons: [String] {
        var reasons: [String] = []
        if paThrottled { reasons.append("PA Throttled") }
        if scgOff { reasons.append("5G SCG Off") }
        if caThrottled { reasons.append("CA Throttled") }
        if txBackoffLteDb > 0 { reasons.append("LTE TX -\(txBackoffLteDb) dB") }
        if txBackoffNrDb > 0 { reasons.append("NR TX -\(txBackoffNrDb) dB") }
        if coolerLevelLte > 0 || coolerLevelNr > 0 {
            reasons.append("Cooler L\(coolerLevelLte)/N\(coolerLevelNr)")
        }
        return reasons
    }
}

struct RfDiagnosticsResponse: Codable, Sendable, Equatable {
    var timestamp: Date
    var networkMode: String
    var primaryBand: String
    var caSummary: String
    var servingPci: Int?
    var servingArfcn: Int?
    var lteAnchor: LteAnchorMetrics?
    var nrLeg: NrLegMetrics?
    var caBandwidthMhz: Double
    var caActive: Bool
    var caCarriersMhz: [Double]
    var caSwitchEnabled: Bool?
    var lceKbps: Int?
    var nrRestricted: Bool
    var endcDeactivated: Bool
    var rfScore: Int
    var rttMs: Int?
    var thermalThrottle: ModemThermalThrottle
    var cells: [NeighborCell]
}

// MARK: - Autonomous RF Engine Models

struct RfAutoEvent: Codable, Sendable, Equatable, Identifiable {
    var timestamp: Date
    var kind: String
    var detail: String

    var id: String { "\(timestamp.timeIntervalSince1970)-\(kind)-\(detail)" }
}

struct RfAutoConfig: Codable, Sendable, Equatable {
    var enabled: Bool
    var mode: RfPreset
    var autoBandSweep: Bool
    var autoSelfHeal: Bool
    var autoCaVerify: Bool
    var rfMapEnabled: Bool
    var deadManRollbackS: Int
    var idleThresholdKbps: Int
}

struct RfAutoStatus: Codable, Sendable, Equatable {
    var state: RfAutoState
    var arbitratorOwner: String?
    var activePreset: RfPreset
    var rollbackArmed: Bool
    var rollbackDeadlineS: Int?
    var lastAction: String?
    var selfHealStage: Int
    var cfunResets1h: Int
    var mobilityState: RfMobilityState
    var rfMapEntries: Int
    var currentTowerHashPrefix: String?
    var signalFinderActive: Bool
    var signalFinderExpiresS: Int?
    var recentEvents: [RfAutoEvent]

    enum CodingKeys: String, CodingKey {
        case state
        case arbitratorOwner
        case activePreset
        case rollbackArmed
        case rollbackDeadlineS
        case lastAction
        case selfHealStage
        case cfunResets1h = "cfunResets1H"
        case mobilityState
        case rfMapEntries
        case currentTowerHashPrefix
        case signalFinderActive
        case signalFinderExpiresS
        case recentEvents
    }
}

struct RfAutoResponse: Codable, Sendable, Equatable {
    var config: RfAutoConfig
    var status: RfAutoStatus
}

struct RfPresetRequest: Codable, Sendable, Equatable {
    var preset: RfPreset
}

struct RfSweepResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var message: String
    var status: RfAutoStatus
}

struct SignalFinderRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var durationS: Int? = nil
}

struct SignalFinderResponse: Codable, Sendable, Equatable {
    var active: Bool
    var expiresS: Int
    var cadenceHz: Int
}

// MARK: - Signal-Finder Peak-Hold Tracker

struct SignalFinderPeakTracker: Sendable, Equatable {
    private(set) var peakRsrp: Double?
    private(set) var peakSinr: Double?
    private(set) var peakScore: Int?

    mutating func record(rsrp: Double, sinr: Double, rfScore: Int?) {
        if rsrp.isFinite && rsrp < 0 {
            if let existing = peakRsrp {
                if rsrp > existing { peakRsrp = rsrp }
            } else {
                peakRsrp = rsrp
            }
        }
        if sinr.isFinite {
            if let existing = peakSinr {
                if sinr > existing { peakSinr = sinr }
            } else {
                peakSinr = sinr
            }
        }
        if let rfScore {
            if let existing = peakScore {
                if rfScore > existing { peakScore = rfScore }
            } else {
                peakScore = rfScore
            }
        }
    }

    func rsrpDelta(current: Double) -> Double? {
        guard let peakRsrp, current.isFinite else { return nil }
        return current - peakRsrp
    }

    mutating func reset() {
        peakRsrp = nil
        peakSinr = nil
        peakScore = nil
    }
}
