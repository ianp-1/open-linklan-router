import Foundation

// MARK: - Desk Battery Care & Top-Up Models

enum DeskChargePresetTag: Sendable {}
typealias DeskChargePreset = LossyString<DeskChargePresetTag>
extension LossyString where Tag == DeskChargePresetTag {
    static let off = Self(rawValue: "off")
    static let desk50 = Self(rawValue: "desk_50")
    static let desk60 = Self(rawValue: "desk_60")
    static let daily80 = Self(rawValue: "daily_80")
    static let custom = Self(rawValue: "custom")

    static let allKnown: [Self] = [.off, .desk50, .desk60, .daily80, .custom]

    var shortLabel: String {
        switch self {
        case .off: "Off"
        case .desk50: "50%"
        case .desk60: "60%"
        case .daily80: "80%"
        case .custom: "Custom"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var displayLabel: String {
        switch self {
        case .off: "Off (100%)"
        case .desk50: "Desk 50%"
        case .desk60: "Desk 60%"
        case .daily80: "Daily 80%"
        case .custom: "Custom"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var targetSoc: Int? {
        switch self {
        case .desk50: 50
        case .desk60: 60
        case .daily80: 80
        default: nil
        }
    }
}

struct PowerTopUpRequest: Codable, Sendable, Equatable {
    var enabled: Bool
    var timeoutS: Int? = nil
}

// MARK: - MT6360 ADC, USB-C PD & USB Hub Hardware Telemetry Models

struct Mt6360AdcTelemetry: Codable, Sendable, Equatable {
    var available: Bool
    var vbusMv: Int
    var vsysMv: Int
    var vbatMv: Int
    var ibusMa: Int
    var ibatMa: Int
    var vbusWatts: Double
    var batteryWatts: Double
    var routerWatts: Double
    var tempJcC: Double? = nil
}

enum UsbPdPdoTypeTag: Sendable {}
typealias UsbPdPdoType = LossyString<UsbPdPdoTypeTag>
extension LossyString where Tag == UsbPdPdoTypeTag {
    static let fixed = Self(rawValue: "fixed")
    static let pps = Self(rawValue: "pps")
    static let variable = Self(rawValue: "variable")
    static let battery = Self(rawValue: "battery")

    var displayLabel: String {
        switch self {
        case .fixed: "Fixed"
        case .pps: "PPS"
        case .variable: "Variable"
        case .battery: "Battery"
        default: rawValue.uppercased()
        }
    }
}

struct UsbPdPdo: Codable, Sendable, Equatable, Identifiable {
    var index: Int
    var pdoType: UsbPdPdoType
    var minMv: Int
    var maxMv: Int
    var maxMa: Int
    var maxWatts: Double

    var id: Int { index }

    var voltageLabel: String {
        if minMv == maxMv {
            return String(format: "%.1f V", Double(maxMv) / 1000.0)
        }
        return String(format: "%.1f-%.1f V", Double(minMv) / 1000.0, Double(maxMv) / 1000.0)
    }
}

struct UsbPdStatus: Codable, Sendable, Equatable {
    var available: Bool
    var peReady: Bool
    var powerRole: String
    var dataRole: String
    var mode: String
    var aicrMa: Int? = nil
    var remoteSrcPdos: [UsbPdPdo]
    var localPdos: [UsbPdPdo]
    var maxRemoteSrcMa: Int
    var maxRemoteSrcWatts: Double
    var underpoweredHub: Bool
    var underpoweredHubReason: String? = nil
}

struct UsbDeviceEntry: Codable, Sendable, Equatable, Identifiable {
    var busPath: String
    var vendorId: String
    var productId: String
    var product: String? = nil
    var manufacturer: String? = nil
    var speedMbps: String? = nil
    var deviceClass: String? = nil
    var maxPowerMa: Int? = nil
    var driver: String? = nil
    var drivers: [String]
    var isHub: Bool
    var isRootHub: Bool

    var id: String { busPath }

    var displayName: String {
        if let product, !product.isEmpty { return product }
        if let driver, !driver.isEmpty { return driver }
        return "\(vendorId):\(productId)"
    }
}

struct UsbInventoryStatus: Codable, Sendable, Equatable {
    var devices: [UsbDeviceEntry]
    var externalDeviceCount: Int
    var hubCount: Int
}

struct PowerHardwareResponse: Codable, Sendable, Equatable {
    var adc: Mt6360AdcTelemetry
    var usbPd: UsbPdStatus
    var usbInventory: UsbInventoryStatus
}

// MARK: - Unified Thermal Governor Models

enum PowerProfileTag: Sendable {}
typealias PowerProfile = LossyString<PowerProfileTag>
extension LossyString where Tag == PowerProfileTag {
    static let auto = Self(rawValue: "auto")
    static let performance = Self(rawValue: "performance")
    static let balanced = Self(rawValue: "balanced")
    static let eco = Self(rawValue: "eco")

    static let allKnown: [Self] = [.auto, .performance, .balanced, .eco]

    var displayLabel: String {
        switch self {
        case .auto: "Auto"
        case .performance: "Performance"
        case .balanced: "Balanced"
        case .eco: "Eco"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var shortDescription: String {
        switch self {
        case .auto: "Automatically shifts between Performance on USB power and Balanced on battery."
        case .performance: "Full CPU clocks and 5G NR until thermal cooldown thresholds trigger."
        case .balanced: "Moderate CPU ceiling to keep chassis cool during continuous tethering."
        case .eco: "Lowest CPU ceiling and power draw for maximum battery runtime."
        default: "Custom thermal governor profile."
        }
    }
}

enum CooldownStageTag: Sendable {}
typealias CooldownStage = LossyString<CooldownStageTag>
extension LossyString where Tag == CooldownStageTag {
    static let normal = Self(rawValue: "normal")
    static let stage1 = Self(rawValue: "stage1")
    static let stage2 = Self(rawValue: "stage2")
    static let stage3 = Self(rawValue: "stage3")

    var displayLabel: String {
        switch self {
        case .normal: "Normal"
        case .stage1: "Stage 1 · Pause Charge"
        case .stage2: "Stage 2 · Shed 5G NR"
        case .stage3: "Stage 3 · Deep Cooldown"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var shortLabel: String {
        switch self {
        case .normal: "Normal"
        case .stage1: "Stage 1"
        case .stage2: "Stage 2"
        case .stage3: "Stage 3"
        default: rawValue.capitalized
        }
    }
}

struct CpuFreqCaps: Codable, Sendable, Equatable {
    var littleMaxKhz: Int? = nil
    var bigMaxKhz: Int? = nil
}

struct CpuClusterTelemetry: Codable, Sendable, Equatable {
    var curKhz: Int? = nil
    var scalingMaxKhz: Int? = nil
    var cpuinfoMaxKhz: Int? = nil

    var summaryMhz: String {
        let cur = curKhz.map { "\($0 / 1000)" } ?? "--"
        let max = scalingMaxKhz.map { "\($0 / 1000)" } ?? "--"
        return "\(cur) / \(max) MHz"
    }
}

struct ThermalGovernorUpdateRequest: Codable, Sendable, Equatable {
    var profile: PowerProfile
}

struct ThermalGovernorResponse: Codable, Sendable, Equatable {
    var configuredProfile: PowerProfile
    var effectiveProfile: PowerProfile
    var stage: CooldownStage
    var chargingPaused: Bool
    var nrScgShed: Bool
    var lcdDimmed: Bool
    var cpuCaps: CpuFreqCaps
    var cooldownDwellElapsedS: Int
    var cooldownDwellRequiredS: Int
    var triggerReason: String? = nil
    var clmutt: ModemThermalThrottle
    var ppmThermalCurPowerMw: Int? = nil
    var littleCluster: CpuClusterTelemetry
    var bigCluster: CpuClusterTelemetry
}
