import Foundation

struct SchedulerConfig: Codable, Sendable, Equatable {
    var nightlyRebootEnabled: Bool
    var nightlyRebootTime: String
    var timezone: String
    var lastRunAt: Date? = nil
    var nextRunAt: Date? = nil
    @DefaultEmpty var rules: [ScheduleRule] = []
}

struct SchedulerUpdateRequest: Codable, Sendable, Equatable {
    var nightlyRebootEnabled: Bool
    var nightlyRebootTime: String
    var timezone: String? = nil
    var rules: [ScheduleRule]? = nil
}

struct PowerChargingStatus: Codable, Sendable, Equatable {
    var enableSc: Bool
    var scTuisoc: Int
    var scIbatLimit: Int
    var batteryPct: Int
    var chargingState: ChargingState
    var voltageMv: Int
    var currentMa: Int
    var chargingWatts: Double
    var pdcMaxWatts: Double
    var tempC: Double
    var cycleCount: Int
    var health: String
    var chargeFullUah: Int? = nil
    var chargeFullDesign: Int? = nil
    var chargeFullDesignAnomaly: Bool? = nil
    var designRatioPct: Double? = nil
    var deskPreset: DeskChargePreset? = nil
    var topUpActive: Bool? = nil
    var topUpRemainingS: Int? = nil
    var vbusMv: Int? = nil
    var vsysMv: Int? = nil
    var ibusMa: Int? = nil
    var routerWatts: Double? = nil
    var underpoweredHub: Bool? = nil
    var underpoweredHubReason: String? = nil
    var pdReady: Bool? = nil
    var thermalCapActive: Bool? = nil
}

struct PowerChargingUpdateRequest: Codable, Sendable, Equatable {
    var enableSc: Bool? = nil
    var scTuisoc: Int? = nil
    var scIbatLimit: Int? = nil
    var deskPreset: DeskChargePreset? = nil
}

struct ThermalThresholds: Codable, Sendable, Equatable {
    var elevatedC: Double
    var hotC: Double
}

struct ThermalZone: Codable, Sendable, Equatable, Identifiable {
    var id: Int { zoneId }
    var zoneId: Int
    var key: String
    var label: String
    var tempC: Double
    var elevatedC: Double
    var hotC: Double
    var severity: ThermalSeverity
    var highlight: Bool
}

struct PowerThermalsStatus: Codable, Sendable, Equatable {
    var thresholds: ThermalThresholds
    var highestTempC: Double
    var overallSeverity: ThermalSeverity
    var zones: [ThermalZone]
}

struct DebloatTarget: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var kind: String
    var tier: Int
    var title: String
    var pssMb: Double
    var disabled: Bool
    var reversible: Bool
    var warning: String?
}

struct DebloatPreset: Codable, Sendable, Equatable, Identifiable {
    var id: Int { tier }
    var tier: Int
    var name: String
    var description: String
    var estimatedPssMb: Double
    var enabled: Bool
}

struct DebloatStatus: Codable, Sendable, Equatable {
    var tier1Enabled: Bool
    var tier2Enabled: Bool
    var reclaimedPssMb: Double
    var presets: [DebloatPreset]
    var targets: [DebloatTarget]
}

struct DebloatUpdateRequest: Codable, Sendable, Equatable {
    var tier1Enabled: Bool? = nil
    var tier2Enabled: Bool? = nil
    var targetId: String? = nil
    var disabled: Bool? = nil
}

struct OtaManifest: Codable, Sendable, Equatable {
    var channel: OtaChannel
    var version: String
    var buildSeq: Int
    var binarySize: Int
}

struct OtaCheckResponse: Codable, Sendable, Equatable {
    var updateAvailable: Bool
    var currentVersion: String
    var latestManifest: OtaManifest?
    var bootStubCompatible: Bool
    var message: String
}

struct OtaProgress: Codable, Sendable, Equatable {
    var phase: OtaProgressPhase
    var percent: Int
    var bytesDownloaded: Int
    var totalBytes: Int
    var targetVersion: String? = nil
    var detail: String? = nil
}

struct OtaStatus: Codable, Sendable, Equatable {
    var activeSlot: String
    var channel: OtaChannel
    var currentVersion: String
    var currentBuildSeq: Int
    var pendingVersion: String?
    var trialActive: Bool
    var trialSecondsRemaining: Int
    var trialStatus: OtaTrialStatus
    var bootStubVersion: Int
    var minBootStubVersion: Int
    var bootStubUpdateRequired: Bool
    var lastRollbackReason: String?
    var progress: OtaProgress? = nil
}

struct OtaApplyRequest: Codable, Sendable, Equatable {
    var channel: OtaChannel? = nil
    var version: String? = nil
    var buildSeq: Int? = nil
}

struct LcdSettings: Codable, Sendable, Equatable {
    var otpOverlayEnabled: Bool
    var stealth: Bool
    var brightness: Int
    var screenTimeoutS: Int
}

struct LcdSettingsUpdateRequest: Codable, Sendable, Equatable {
    var otpOverlayEnabled: Bool? = nil
    var stealth: Bool? = nil
    var brightness: Int? = nil
    var screenTimeoutS: Int? = nil
}
