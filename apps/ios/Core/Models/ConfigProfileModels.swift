import Foundation

struct ConfigProfileSnapshot: Codable, Sendable, Equatable {
    var deviceName: String? = nil
    var wanMode: WanMode? = nil
    var wanPriority: [WanSource]? = nil
    var ethernetRole: EthernetRole? = nil
    var quietApOnRndis: Bool? = nil
    var autoJoinSavedWifi: Bool? = nil
    var dohEnabled: Bool? = nil
    var dohProvider: DohProvider? = nil
    var dohCustomUrl: String? = nil
    var dohNextdnsId: String? = nil
    var adblockEnabled: Bool? = nil
    var tailscaleEnabled: Bool? = nil
    var tailscaleExitNode: Bool? = nil
    var tailscaleIpv6LeakProtection: Bool? = nil
    var vpnKillSwitch: Bool? = nil
    var powerProfile: PowerProfile? = nil
    var enableSc: Bool? = nil
    var scTuisoc: Int? = nil
    var scIbatLimit: Int? = nil
    var deskPreset: DeskChargePreset? = nil
    var lcdOtpOverlay: Bool? = nil
    var lcdStealth: Bool? = nil
    var lcdBrightness: Int? = nil
    var lcdScreenTimeoutS: Int? = nil
    var nightlyRebootEnabled: Bool? = nil
    var nightlyRebootTime: String? = nil
    var timezone: String? = nil
    var dailyQuotaLimitBytes: Int64? = nil
    var monthlyQuotaLimitBytes: Int64? = nil
    var billingDay: Int? = nil
    var debloatTier1Enabled: Bool? = nil
    var debloatTier2Enabled: Bool? = nil
    var alerts: RouterAlertConfig? = nil

    var summaryLine: String {
        var parts: [String] = []
        if let wanMode { parts.append("WAN \(wanMode.displayLabel)") }
        if let adblockEnabled { parts.append(adblockEnabled ? "Adblock On" : "Adblock Off") }
        if let powerProfile { parts.append("Power \(powerProfile.displayLabel)") }
        if enableSc == true, let cap = scTuisoc {
            parts.append("Cap \(cap)%")
        } else if enableSc == false {
            parts.append("Cap Off")
        }
        if lcdStealth == true { parts.append("LCD Stealth") }
        return parts.isEmpty ? "Router settings snapshot" : parts.joined(separator: " · ")
    }
}

struct ConfigProfile: Codable, Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var createdAt: Date
    var updatedAt: Date
    var snapshot: ConfigProfileSnapshot
}

struct ConfigProfilesResponse: Codable, Sendable, Equatable {
    var activeProfileId: String? = nil
    var lastRestoredAt: Date? = nil
    var profiles: [ConfigProfile]
}

struct CreateConfigProfileRequest: Codable, Sendable, Equatable {
    var name: String
    var snapshot: ConfigProfileSnapshot? = nil
}

struct RestoreConfigProfileResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var profileId: String? = nil
    var appliedSections: [String]
    var importedProfiles: Int
    var state: ConfigProfilesResponse
}

enum ConfigBackupParseError: Error, LocalizedError, Equatable, Sendable {
    case emptyInput
    case invalidJson
    case unsupportedSchemaVersion(Int)
    case missingSnapshot

    var errorDescription: String? {
        switch self {
        case .emptyInput: "Paste a configuration backup JSON document."
        case .invalidJson: "Backup text is not a valid configuration backup JSON document."
        case .unsupportedSchemaVersion(let v): "Unsupported backup schema version \(v) (expected 1)."
        case .missingSnapshot: "Backup JSON is missing a settings snapshot."
        }
    }
}

struct ConfigBackupDocument: Codable, Sendable, Equatable {
    var schemaVersion: Int
    var exportedAt: Date
    var deviceName: String
    var snapshot: ConfigProfileSnapshot
    @DefaultEmpty var profiles: [ConfigProfile] = []

    func prettyPrintedJSON() throws -> String {
        let encoder = ContractDateCodec.makeEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(self)
        return String(decoding: data, as: UTF8.self)
    }

    static func parse(jsonString: String) -> Result<ConfigBackupDocument, ConfigBackupParseError> {
        let trimmed = jsonString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .failure(.emptyInput) }
        guard let data = trimmed.data(using: .utf8),
              let raw = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return .failure(.invalidJson)
        }
        guard let version = raw["schema_version"] as? Int else {
            return .failure(.invalidJson)
        }
        guard version == 1 else {
            return .failure(.unsupportedSchemaVersion(version))
        }
        guard raw["snapshot"] is [String: Any] else {
            return .failure(.missingSnapshot)
        }
        do {
            let doc = try ContractDateCodec.makeDecoder().decode(ConfigBackupDocument.self, from: data)
            return .success(doc)
        } catch {
            return .failure(.invalidJson)
        }
    }
}

struct RestoreConfigBackupRequest: Codable, Sendable, Equatable {
    var backup: ConfigBackupDocument
    var restoreSettings: Bool = true
    var importProfiles: Bool = true
}
