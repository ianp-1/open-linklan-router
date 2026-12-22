import Foundation

struct LossyString<Tag: Sendable>: RawRepresentable, Codable, Hashable, Sendable {
    let rawValue: String

    init(rawValue: String) {
        self.rawValue = rawValue
    }

    static func unknown(_ value: String) -> Self {
        Self(rawValue: value)
    }

    init(from decoder: any Decoder) throws {
        rawValue = try decoder.singleValueContainer().decode(String.self)
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }
}

enum SignalQualityTag: Sendable {}
typealias SignalQuality = LossyString<SignalQualityTag>

extension LossyString where Tag == SignalQualityTag {
    static let strong = Self(rawValue: "strong")
    static let good = Self(rawValue: "good")
    static let fair = Self(rawValue: "fair")
    static let weak = Self(rawValue: "weak")

    static let scaleMinDbm: Double = -120
    static let scaleMaxDbm: Double = -70

    static func normalizedProgress(rsrp: Double) -> Double {
        let clamped = min(Swift.max(rsrp, scaleMinDbm), scaleMaxDbm)
        return (clamped - scaleMinDbm) / (scaleMaxDbm - scaleMinDbm)
    }

    var displayLabel: String {
        switch self {
        case .strong: "Strong"
        case .good: "Good"
        case .fair: "Fair"
        case .weak: "Weak"
        default: rawValue.capitalized
        }
    }
}

enum StockLcdModeTag: Sendable {}
typealias StockLcdMode = LossyString<StockLcdModeTag>
extension LossyString where Tag == StockLcdModeTag {
    static let appsLcd = Self(rawValue: "apps_lcd")
    static let cnKteMifi = Self(rawValue: "cn_kte_mifi")
    static let off = Self(rawValue: "off")
}

enum HealthRuntimeStateTag: Sendable {}
typealias HealthRuntimeState = LossyString<HealthRuntimeStateTag>
extension LossyString where Tag == HealthRuntimeStateTag {
    static let ok = Self(rawValue: "ok")
    static let degraded = Self(rawValue: "degraded")
    static let restarting = Self(rawValue: "restarting")
}

enum ChargingStateTag: Sendable {}
typealias ChargingState = LossyString<ChargingStateTag>
extension LossyString where Tag == ChargingStateTag {
    static let charging = Self(rawValue: "Charging")
    static let capped = Self(rawValue: "Capped")
    static let discharging = Self(rawValue: "Discharging")
    static let full = Self(rawValue: "Full")
}

enum NrModeTag: Sendable {}
typealias NrMode = LossyString<NrModeTag>
extension LossyString where Tag == NrModeTag {
    static let saNsa = Self(rawValue: "sa_nsa")
    static let saOnly = Self(rawValue: "sa_only")
    static let nsaOnly = Self(rawValue: "nsa_only")
    static let lteOnly = Self(rawValue: "lte_only")
    static let lteUmts = Self(rawValue: "lte_umts")
    static let umtsOnly = Self(rawValue: "umts_only")

    static let allKnown: [Self] = [.saNsa, .saOnly, .nsaOnly, .lteOnly, .lteUmts, .umtsOnly]

    var shortLabel: String {
        switch self {
        case .saNsa: "5G Auto"
        case .saOnly: "5G SA"
        case .nsaOnly: "5G NSA"
        case .lteOnly: "4G LTE"
        case .lteUmts: "4G/3G"
        case .umtsOnly: "3G Only"
        default: rawValue
        }
    }

    var displayLabel: String {
        switch self {
        case .saNsa: "5G Auto"
        case .saOnly: "5G Standalone"
        case .nsaOnly: "5G Non-Standalone"
        case .lteOnly: "4G LTE Only"
        case .lteUmts: "4G/3G Auto"
        case .umtsOnly: "3G Only"
        default: rawValue
        }
    }
}

enum PlmnSelectModeTag: Sendable {}
typealias PlmnSelectMode = LossyString<PlmnSelectModeTag>
extension LossyString where Tag == PlmnSelectModeTag {
    static let auto = Self(rawValue: "auto")
    static let manual = Self(rawValue: "manual")
}

enum CellLockRatTag: Sendable {}
typealias CellLockRat = LossyString<CellLockRatTag>
extension LossyString where Tag == CellLockRatTag {
    static let lte = Self(rawValue: "LTE")
    static let nr = Self(rawValue: "NR")
    static let gsm = Self(rawValue: "GSM")
    static let umts = Self(rawValue: "UMTS")

    static let allKnown: [Self] = [.nr, .lte, .umts, .gsm]
}

enum EsimProfileStateTag: Sendable {}
typealias EsimProfileState = LossyString<EsimProfileStateTag>
extension LossyString where Tag == EsimProfileStateTag {
    static let enabled = Self(rawValue: "enabled")
    static let disabled = Self(rawValue: "disabled")
}

enum EsimProfileClassTag: Sendable {}
typealias EsimProfileClass = LossyString<EsimProfileClassTag>
extension LossyString where Tag == EsimProfileClassTag {
    static let operational = Self(rawValue: "operational")
    static let provisioning = Self(rawValue: "provisioning")
    static let testing = Self(rawValue: "testing")
}

enum EsimDownloadPhaseTag: Sendable {}
typealias EsimDownloadPhase = LossyString<EsimDownloadPhaseTag>
extension LossyString where Tag == EsimDownloadPhaseTag {
    static let idle = Self(rawValue: "idle")
    static let authenticating = Self(rawValue: "authenticating")
    static let fetching = Self(rawValue: "fetching")
    static let ccRequired = Self(rawValue: "cc_required")
    static let pprRequired = Self(rawValue: "ppr_required")
    static let installing = Self(rawValue: "installing")
    static let complete = Self(rawValue: "complete")
    static let cancelled = Self(rawValue: "cancelled")
    static let error = Self(rawValue: "error")
}

enum EsimNotificationOpTag: Sendable {}
typealias EsimNotificationOp = LossyString<EsimNotificationOpTag>
extension LossyString where Tag == EsimNotificationOpTag {
    static let install = Self(rawValue: "install")
    static let enable = Self(rawValue: "enable")
    static let disable = Self(rawValue: "disable")
    static let delete = Self(rawValue: "delete")
}

enum ClientConnectionTag: Sendable {}
typealias ClientConnection = LossyString<ClientConnectionTag>
extension LossyString where Tag == ClientConnectionTag {
    static let usbRndis = Self(rawValue: "usb-rndis")
    static let wifi5g = Self(rawValue: "wifi-5g")
    static let wifi2g4 = Self(rawValue: "wifi-2g4")
}

enum ClientCategoryTag: Sendable {}
typealias ClientCategory = LossyString<ClientCategoryTag>
extension LossyString where Tag == ClientCategoryTag {
    static let laptop = Self(rawValue: "laptop")
    static let phone = Self(rawValue: "phone")
    static let tablet = Self(rawValue: "tablet")
    static let unknown = Self(rawValue: "unknown")
}

enum OtaChannelTag: Sendable {}
typealias OtaChannel = LossyString<OtaChannelTag>
extension LossyString where Tag == OtaChannelTag {
    static let stable = Self(rawValue: "stable")
    static let beta = Self(rawValue: "beta")
    static let nightly = Self(rawValue: "nightly")

    static let allKnown: [Self] = [.stable, .beta, .nightly]

    var displayLabel: String {
        switch self {
        case .stable: "Stable"
        case .beta: "Beta"
        case .nightly: "Nightly"
        default: rawValue.capitalized
        }
    }
}

enum OtaTrialStatusTag: Sendable {}
typealias OtaTrialStatus = LossyString<OtaTrialStatusTag>
extension LossyString where Tag == OtaTrialStatusTag {
    static let idle = Self(rawValue: "idle")
    static let running = Self(rawValue: "running")
    static let verified = Self(rawValue: "verified")
    static let rolledBack = Self(rawValue: "rolled_back")
}

enum OtaProgressPhaseTag: Sendable {}
typealias OtaProgressPhase = LossyString<OtaProgressPhaseTag>
extension LossyString where Tag == OtaProgressPhaseTag {
    static let checking = Self(rawValue: "checking")
    static let downloading = Self(rawValue: "downloading")
    static let verifying = Self(rawValue: "verifying")
    static let restarting = Self(rawValue: "restarting")
    static let verifyingBoot = Self(rawValue: "verifying_boot")
    static let complete = Self(rawValue: "complete")
    static let failed = Self(rawValue: "failed")
}

enum ThermalSeverityTag: Sendable {}
typealias ThermalSeverity = LossyString<ThermalSeverityTag>
extension LossyString where Tag == ThermalSeverityTag {
    static let normal = Self(rawValue: "normal")
    static let elevated = Self(rawValue: "elevated")
    static let hot = Self(rawValue: "hot")
}

enum SmsDeliveryStatusTag: Sendable {}
typealias SmsDeliveryStatus = LossyString<SmsDeliveryStatusTag>
extension LossyString where Tag == SmsDeliveryStatusTag {
    static let received = Self(rawValue: "received")
    static let queued = Self(rawValue: "queued")
    static let sent = Self(rawValue: "sent")
    static let delivered = Self(rawValue: "delivered")
    static let failed = Self(rawValue: "failed")
}

enum SmsEncodingTag: Sendable {}
typealias SmsEncoding = LossyString<SmsEncodingTag>
extension LossyString where Tag == SmsEncodingTag {
    static let gsm7 = Self(rawValue: "gsm7")
    static let ucs2 = Self(rawValue: "ucs2")
}

enum DohProviderTag: Sendable {}
typealias DohProvider = LossyString<DohProviderTag>
extension LossyString where Tag == DohProviderTag {
    static let cloudflare = Self(rawValue: "cloudflare")
    static let quad9 = Self(rawValue: "quad9")
    static let nextdns = Self(rawValue: "nextdns")
    static let custom = Self(rawValue: "custom")
}

enum TailscaleStateTag: Sendable {}
typealias TailscaleState = LossyString<TailscaleStateTag>
extension LossyString where Tag == TailscaleStateTag {
    static let stopped = Self(rawValue: "stopped")
    static let needsLogin = Self(rawValue: "needs_login")
    static let starting = Self(rawValue: "starting")
    static let running = Self(rawValue: "running")
}

enum SoftApBandTag: Sendable {}
typealias SoftApBand = LossyString<SoftApBandTag>
extension LossyString where Tag == SoftApBandTag {
    static let band5Ghz = Self(rawValue: "5ghz")
    static let band24Ghz = Self(rawValue: "2.4ghz")
    static let dual = Self(rawValue: "dual")
}

enum SoftApSecurityTypeTag: Sendable {}
typealias SoftApSecurityType = LossyString<SoftApSecurityTypeTag>
extension LossyString where Tag == SoftApSecurityTypeTag {
    static let open = Self(rawValue: "open")
    static let wpa2 = Self(rawValue: "wpa2")
    static let wpa3 = Self(rawValue: "wpa3")
    static let wpa2Wpa3 = Self(rawValue: "wpa2_wpa3")

    static let allKnown: [Self] = [.open, .wpa2, .wpa2Wpa3, .wpa3]

    var displayLabel: String {
        switch self {
        case .open: "Open"
        case .wpa2: "WPA2"
        case .wpa3: "WPA3"
        case .wpa2Wpa3: "WPA2/WPA3"
        default: rawValue.uppercased()
        }
    }
}

enum SoftApTxPowerTag: Sendable {}
typealias SoftApTxPower = LossyString<SoftApTxPowerTag>
extension LossyString where Tag == SoftApTxPowerTag {
    static let low = Self(rawValue: "low")
    static let normal = Self(rawValue: "normal")
    static let max = Self(rawValue: "max")

    static let allKnown: [Self] = [.low, .normal, .max]

    var displayLabel: String {
        switch self {
        case .low: "Low"
        case .normal: "Normal"
        case .max: "Max"
        default: rawValue.capitalized
        }
    }
}

enum SoftApChannelWidthTag: Sendable {}
typealias SoftApChannelWidth = LossyString<SoftApChannelWidthTag>
extension LossyString where Tag == SoftApChannelWidthTag {
    static let auto = Self(rawValue: "auto")
    static let mhz20 = Self(rawValue: "20mhz")
    static let mhz40 = Self(rawValue: "40mhz")
    static let mhz80 = Self(rawValue: "80mhz")

    static let allKnown: [Self] = [.auto, .mhz20, .mhz40, .mhz80]

    var displayLabel: String {
        switch self {
        case .auto: "Auto"
        case .mhz20: "20 MHz"
        case .mhz40: "40 MHz"
        case .mhz80: "80 MHz"
        default: rawValue.uppercased()
        }
    }
}

enum SoftApHwModeTag: Sendable {}
typealias SoftApHwMode = LossyString<SoftApHwModeTag>
extension LossyString where Tag == SoftApHwModeTag {
    static let auto = Self(rawValue: "auto")
    static let mode11n = Self(rawValue: "11n")
    static let mode11ac = Self(rawValue: "11ac")
    static let mode11ax = Self(rawValue: "11ax")

    static let allKnown: [Self] = [.auto, .mode11n, .mode11ac, .mode11ax]

    var displayLabel: String {
        switch self {
        case .auto: "Auto"
        case .mode11n: "802.11n"
        case .mode11ac: "802.11ac"
        case .mode11ax: "802.11ax"
        default: rawValue.uppercased()
        }
    }
}
