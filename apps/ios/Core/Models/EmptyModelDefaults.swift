import Foundation

extension RouterStatus {
    static let empty = RouterStatus(
        deviceName: "",
        version: "",
        activeSlot: "",
        stockLcdMode: .off,
        simSlot: 0,
        carrierName: "",
        networkMode: "",
        caSummary: "",
        primaryBand: "",
        rsrp: 0,
        sinr: 0,
        rsrq: 0,
        rssi: 0,
        signalQuality: .unknown(""),
        dlMbps: 0,
        ulMbps: 0,
        nrMode: .saNsa,
        airplaneMode: false,
        mobileDataEnabled: false,
        dataRoamingEnabled: false,
        lanIp: "",
        usbIp: "",
        wanIp: nil,
        tailscaleIp: nil,
        tailscaleConnected: false,
        dohEnabled: false,
        clientsCount: 0,
        batteryPct: 0,
        chargingState: .discharging,
        enableSc: false,
        scTuisoc: 0,
        uptimeS: 0,
        timestamp: .distantPast
    )
}

extension HealthStatus {
    static let empty = HealthStatus(
        status: .unknown(""),
        rssBytes: 0,
        fdCount: 0,
        uptimeS: 0,
        activeSlot: "",
        version: "",
        buildSeq: 0,
        trialActive: false,
        trialSecondsRemaining: 0,
        rildConnected: false,
        lastPanicSummary: nil,
        lastRollbackReason: nil,
        timestamp: .distantPast
    )
}

extension TelemetryHistory {
    static let empty = TelemetryHistory(capacity: 0, samples: [])
}

extension ClientsResponse {
    static let empty = ClientsResponse(totalCount: 0, blockedCount: 0, clients: [])
}

extension PowerChargingStatus {
    static let empty = PowerChargingStatus(
        enableSc: false,
        scTuisoc: 0,
        scIbatLimit: 0,
        batteryPct: 0,
        chargingState: .discharging,
        voltageMv: 0,
        currentMa: 0,
        chargingWatts: 0,
        pdcMaxWatts: 0,
        tempC: 0,
        cycleCount: 0,
        health: ""
    )
}

extension PowerThermalsStatus {
    static let empty = PowerThermalsStatus(
        thresholds: ThermalThresholds(elevatedC: 0, hotC: 0),
        highestTempC: 0,
        overallSeverity: .unknown(""),
        zones: []
    )
}

extension OtaStatus {
    static let empty = OtaStatus(
        activeSlot: "",
        channel: .stable,
        currentVersion: "",
        currentBuildSeq: 0,
        pendingVersion: nil,
        trialActive: false,
        trialSecondsRemaining: 0,
        trialStatus: .idle,
        bootStubVersion: 0,
        minBootStubVersion: 0,
        bootStubUpdateRequired: false,
        lastRollbackReason: nil
    )
}

extension LcdSettings {
    static let empty = LcdSettings(
        otpOverlayEnabled: false,
        stealth: false,
        brightness: 0,
        screenTimeoutS: 0
    )
}
