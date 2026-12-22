#if canImport(Darwin)
import Darwin
#endif
import Foundation
import Network
import OSLog
import SwiftUI
#if canImport(MetricKit)
import MetricKit
#endif
#if canImport(UIKit)
import UIKit
#endif

private struct StoredCrashReport: Codable, Sendable {
    let name: String; let reason: String?; let callStack: [String]; let timestamp: Double
    func formattedSummary() -> String {
        let parts = ["Uncaught exception \(name)"] + (reason.flatMap { $0.isEmpty ? nil : "reason=\($0)" }.map { [$0] } ?? []) + (callStack.isEmpty ? [] : ["stack:\n" + callStack.prefix(12).joined(separator: "\n")])
        return String(TelemetryClient.redact(parts.joined(separator: " | ")).prefix(1900))
    }
}

private struct PathSnapshot: Equatable, Sendable {
    let status: String; let interface: String; let isExpensive: Bool; let isConstrained: Bool
    init(path: NWPath) {
        status = switch path.status {
        case .satisfied: "satisfied"
        case .unsatisfied: "unsatisfied"
        case .requiresConnection: "requiresConnection"
        @unknown default: "unknown"
        }
        interface = path.usesInterfaceType(.wifi) ? "wifi" : path.usesInterfaceType(.cellular) ? "cellular" : path.usesInterfaceType(.wiredEthernet) ? "wired" : path.usesInterfaceType(.loopback) ? "loopback" : path.usesInterfaceType(.other) ? "other" : "none"
        isExpensive = path.isExpensive; isConstrained = path.isConstrained
    }
}

private struct HarvestedOSLog: Sendable {
    let severity: ObservabilityLogLevel; let message: String; let subsystem: String; let category: String
}

private final class CrashHandlerBox: @unchecked Sendable {
    private let lock = NSLock()
    private var installed = false
    private var previousHandler: NSUncaughtExceptionHandler?
    private var suiteName: String?
    func installIfNeeded(suiteName: String?) {
        lock.lock(); defer { lock.unlock() }
        guard !installed else { return }
        installed = true; self.suiteName = suiteName
        previousHandler = NSGetUncaughtExceptionHandler()
        NSSetUncaughtExceptionHandler { exception in
            let state = DiagnosticsCollector.crashHandlerBox.snapshot()
            DiagnosticsCollector.persistCrash(name: exception.name.rawValue, reason: exception.reason, callStack: Array(exception.callStackSymbols.prefix(12)), suiteName: state.suiteName)
            state.previous?(exception)
        }
    }
    func snapshot() -> (previous: NSUncaughtExceptionHandler?, suiteName: String?) {
        lock.lock(); defer { lock.unlock() }
        return (previousHandler, suiteName)
    }
}

#if canImport(MetricKit)
private func compactCallStack(from tree: MXCallStackTree, maxFrames: Int = 8) -> String {
    let data = tree.jsonRepresentation()
    guard let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let stacks = root["callStacks"] as? [[String: Any]] else {
        return TelemetryClient.redact(String(decoding: data.prefix(400), as: UTF8.self))
    }
    let chosen = stacks.first(where: { ($0["threadAttributed"] as? Bool) == true }) ?? stacks.first
    var frames: [String] = []
    var current = (chosen?["callStackRootFrames"] as? [[String: Any]])?.first
    while let frame = current, frames.count < maxFrames {
        let bin = (frame["binaryName"] as? String) ?? "unknown"
        let off = (frame["offsetIntoBinaryTextSegment"] as? NSNumber)?.int64Value
        frames.append(off.map { "\(bin)+\($0)" } ?? bin)
        current = (frame["subFrames"] as? [[String: Any]])?.first
    }
    return TelemetryClient.redact(frames.joined(separator: " <- "))
}

private final class MetricKitDiagnosticsSubscriber: NSObject, MXMetricManagerSubscriber, @unchecked Sendable {
    private let onDiagnostic: @Sendable (ObservabilityLogLevel, String, [String: String]) -> Void

    init(onDiagnostic: @escaping @Sendable (ObservabilityLogLevel, String, [String: String]) -> Void) {
        self.onDiagnostic = onDiagnostic
        super.init()
    }

    func didReceive(_ payloads: [MXDiagnosticPayload]) {
        for p in payloads {
            if let c = p.crashDiagnostics, let f = c.first {
                let exc = "\(f.exceptionType?.stringValue ?? "none")/\(f.exceptionCode?.stringValue ?? "none")"
                onDiagnostic(.error, "MetricKit crash (\(c.count)): termination=\(f.terminationReason.map(TelemetryClient.redact) ?? "unknown") signal=\(f.signal?.stringValue ?? "none") exc=\(exc) stack=\(compactCallStack(from: f.callStackTree))", ["log.source": "metrickit", "metrickit.type": "crash", "metrickit.count": String(c.count)])
            }
            if let h = p.hangDiagnostics, let f = h.first {
                onDiagnostic(.warn, "MetricKit hang (\(h.count)): duration=\(Int(f.hangDuration.converted(to: .milliseconds).value.rounded()))ms stack=\(compactCallStack(from: f.callStackTree))", ["log.source": "metrickit", "metrickit.type": "hang", "metrickit.count": String(h.count)])
            }
            if let cpu = p.cpuExceptionDiagnostics, let f = cpu.first {
                let body = "MetricKit CPU exception (\(cpu.count)): cpu=\(String(format: "%.1f", f.totalCPUTime.converted(to: .seconds).value))s sampled=\(String(format: "%.1f", f.totalSampledTime.converted(to: .seconds).value))s stack=\(compactCallStack(from: f.callStackTree))"
                onDiagnostic(.warn, body, ["log.source": "metrickit", "metrickit.type": "cpu_exception", "metrickit.count": String(cpu.count)])
            }
            if let d = p.diskWriteExceptionDiagnostics, let f = d.first {
                let body = "MetricKit disk write exception (\(d.count)): writes=\(String(format: "%.1f", f.totalWritesCaused.converted(to: .megabytes).value))MB stack=\(compactCallStack(from: f.callStackTree))"
                onDiagnostic(.warn, body, ["log.source": "metrickit", "metrickit.type": "disk_write_exception", "metrickit.count": String(d.count)])
            }
        }
    }
}
#endif

actor DiagnosticsCollector {
    static let lastCrashKey = "openlinklan.diagnostics.lastCrash"
    static let sessionActiveKey = "openlinklan.diagnostics.sessionActive"
    static let lastAppVersionKey = "openlinklan.diagnostics.lastAppVersion"
    static let lastOsVersionKey = "openlinklan.diagnostics.lastOsVersion"
    static let maxOSLogEntriesPerHarvest = 40
    static let harvestIntervalSeconds: Int = 60

    fileprivate static let crashHandlerBox = CrashHandlerBox()
    private let telemetry: TelemetryClient
    private let defaultsSuiteName: String?
    private let demoMode: Bool
    private let installSystemHooks: Bool
    private var started = false
    private var lastHarvestDate = Date()
    private var lastPathSnapshot: PathSnapshot?
    private var harvestTask: Task<Void, Never>?
    private var pathMonitor: NWPathMonitor?
    private var observerTokens: [any NSObjectProtocol] = []
    #if canImport(MetricKit)
    private var metricKitSubscriber: MetricKitDiagnosticsSubscriber?
    #endif

    private var defaults: UserDefaults { defaultsSuiteName.flatMap(UserDefaults.init(suiteName:)) ?? .standard }

    init(telemetry: TelemetryClient, defaultsSuiteName: String? = nil, demoMode: Bool = false, installSystemHooks: Bool = true) {
        self.telemetry = telemetry
        self.defaultsSuiteName = defaultsSuiteName
        self.demoMode = demoMode
        self.installSystemHooks = installSystemHooks
    }

    static func installUncaughtExceptionHandler(suiteName: String? = nil) {
        crashHandlerBox.installIfNeeded(suiteName: suiteName)
    }

    static func persistCrash(name: String, reason: String?, callStack: [String], suiteName: String? = nil) {
        let report = StoredCrashReport(
            name: String(TelemetryClient.redact(name).prefix(160)),
            reason: reason.map { String(TelemetryClient.redact($0).prefix(512)) },
            callStack: callStack.prefix(12).map { String(TelemetryClient.redact($0).prefix(200)) },
            timestamp: Date().timeIntervalSince1970
        )
        let store = suiteName.flatMap(UserDefaults.init(suiteName:)) ?? .standard
        if let data = try? JSONEncoder().encode(report) {
            store.set(data, forKey: lastCrashKey)
        } else {
            store.set(report.formattedSummary(), forKey: lastCrashKey)
        }
        store.set(false, forKey: sessionActiveKey)
        store.synchronize()
    }

    func start() async {
        guard !demoMode, await telemetry.currentMode() != .disabled, !started else { return }
        started = true
        await reportPreviousTerminationIfNeeded()
        setSessionActive(true)
        guard installSystemHooks else { return }
        Self.installUncaughtExceptionHandler(suiteName: defaultsSuiteName)
        await emitBootEnvironment()
        startPathMonitor()
        startSystemObservers()
        startMetricKitSubscriber()
        await harvestOSLog()
        startPeriodicHarvest()
    }

    func stop() {
        harvestTask?.cancel(); harvestTask = nil
        pathMonitor?.cancel(); pathMonitor = nil
        for token in observerTokens { NotificationCenter.default.removeObserver(token) }
        observerTokens.removeAll()
        #if canImport(MetricKit)
        if let subscriber = metricKitSubscriber {
            MXMetricManager.shared.remove(subscriber)
            metricKitSubscriber = nil
        }
        #endif
        started = false
    }

    func handleScenePhase(_ phase: ScenePhase) async {
        guard !demoMode else { return }
        switch phase {
        case .active:
            guard await telemetry.currentMode() != .disabled else { return }
            setSessionActive(true)
            if started && installSystemHooks { startPeriodicHarvest() }
        case .background:
            harvestTask?.cancel(); harvestTask = nil
            if installSystemHooks { await harvestNow() }
            setSessionActive(false)
        case .inactive: break
        @unknown default: break
        }
    }

    func harvestNow() async { await harvestOSLog() }

    func harvestOSLog() async {
        guard !demoMode, await telemetry.currentMode() != .disabled else { return }
        let result = Self.collectOSLogEntries(after: lastHarvestDate, maxCount: Self.maxOSLogEntriesPerHarvest)
        if let newest = result.newestDate { lastHarvestDate = newest }
        for item in result.entries {
            await telemetry.recordLog(severity: item.severity, body: item.message, attributes: ["log.source": "oslog", "oslog.subsystem": item.subsystem, "oslog.category": item.category])
        }
    }

    private func reportPreviousTerminationIfNeeded() async {
        let store = defaults
        if let data = store.data(forKey: Self.lastCrashKey),
           let report = try? JSONDecoder().decode(StoredCrashReport.self, from: data) {
            store.removeObject(forKey: Self.lastCrashKey)
            await telemetry.recordLog(severity: .error, body: report.formattedSummary(), attributes: ["log.source": "crash", "crash.name": report.name])
            return
        }
        if let rawCrash = store.string(forKey: Self.lastCrashKey), !rawCrash.isEmpty {
            store.removeObject(forKey: Self.lastCrashKey)
            await telemetry.recordLog(severity: .error, body: rawCrash, attributes: ["log.source": "crash"])
            return
        }
        if store.bool(forKey: Self.sessionActiveKey) {
            let prevApp = store.string(forKey: Self.lastAppVersionKey) ?? "unknown"
            let prevOs = store.string(forKey: Self.lastOsVersionKey) ?? "unknown"
            await telemetry.recordLog(severity: .warn, body: "Previous session terminated unexpectedly (possible crash/OOM/watchdog)", attributes: ["log.source": "lifecycle", "previous.app_version": prevApp, "previous.os_version": prevOs])
        }
    }

    private func setSessionActive(_ active: Bool) {
        let store = defaults
        store.set(active, forKey: Self.sessionActiveKey)
        if active {
            store.set(TelemetryClient.appVersionString(), forKey: Self.lastAppVersionKey)
            store.set(TelemetryClient.osVersionString(), forKey: Self.lastOsVersionKey)
        }
    }

    private func startPeriodicHarvest() {
        harvestTask?.cancel()
        harvestTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Self.harvestIntervalSeconds))
                guard !Task.isCancelled, let self else { return }
                await self.harvestOSLog()
            }
        }
    }

    private func startPathMonitor() {
        guard pathMonitor == nil else { return }
        let monitor = NWPathMonitor()
        monitor.pathUpdateHandler = { [weak self] path in
            let snapshot = PathSnapshot(path: path)
            Task { [weak self] in await self?.recordPathSnapshot(snapshot) }
        }
        monitor.start(queue: DispatchQueue(label: "com.openlinklan.ios.diagnostics.path"))
        pathMonitor = monitor
    }

    private func recordPathSnapshot(_ snapshot: PathSnapshot) async {
        guard !demoMode, await telemetry.currentMode() != .disabled, lastPathSnapshot != snapshot else { return }
        lastPathSnapshot = snapshot
        await emitIfActive(
            snapshot.status == "satisfied" ? .info : .warn,
            "Network path \(snapshot.status) via \(snapshot.interface) (expensive=\(snapshot.isExpensive), constrained=\(snapshot.isConstrained))",
            ["log.source": "nwpath", "network.status": snapshot.status, "network.interface": snapshot.interface, "network.expensive": String(snapshot.isExpensive), "network.constrained": String(snapshot.isConstrained)]
        )
    }

    private func startSystemObservers() {
        let center = NotificationCenter.default
        observerTokens.append(center.addObserver(forName: ProcessInfo.thermalStateDidChangeNotification, object: nil, queue: nil) { [weak self] _ in
            let state = ProcessInfo.processInfo.thermalState
            let label = DiagnosticsCollector.thermalLabel(state)
            let level: ObservabilityLogLevel = (state == .serious || state == .critical) ? .warn : .info
            Task { [weak self] in await self?.emitIfActive(level, "Thermal state changed to \(label)", ["log.source": "system", "system.event": "thermal_state", "device.thermal_state": label]) }
        })
        observerTokens.append(center.addObserver(forName: Notification.Name.NSProcessInfoPowerStateDidChange, object: nil, queue: nil) { [weak self] _ in
            let enabled = ProcessInfo.processInfo.isLowPowerModeEnabled
            Task { [weak self] in await self?.emitIfActive(.info, "Low Power Mode \(enabled ? "enabled" : "disabled")", ["log.source": "system", "system.event": "power_state", "device.low_power_mode": String(enabled)]) }
        })
        #if canImport(UIKit)
        observerTokens.append(center.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: nil) { [weak self] _ in
            let fp = DiagnosticsCollector.memoryFootprintMB()
            var attrs = ["log.source": "system", "system.event": "memory_warning"]
            if let fp { attrs["device.memory_footprint_mb"] = String(fp) }
            let frozenAttrs = attrs
            Task { [weak self] in await self?.emitIfActive(.warn, "Memory warning received\(fp.map { " (footprint=\($0)MB)" } ?? "")", frozenAttrs) }
        })
        let suite = defaultsSuiteName
        observerTokens.append(center.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: nil) { _ in
            let store = suite.flatMap(UserDefaults.init(suiteName:)) ?? .standard
            store.set(false, forKey: DiagnosticsCollector.sessionActiveKey)
            store.synchronize()
        })
        #endif
    }

    private func startMetricKitSubscriber() {
        #if canImport(MetricKit)
        guard metricKitSubscriber == nil else { return }
        let subscriber = MetricKitDiagnosticsSubscriber { [weak self] level, body, attrs in
            Task { [weak self] in await self?.emitIfActive(level, body, attrs) }
        }
        MXMetricManager.shared.add(subscriber)
        metricKitSubscriber = subscriber
        #endif
    }

    private func emitIfActive(_ level: ObservabilityLogLevel, _ body: String, _ attrs: [String: String]) async {
        guard !demoMode, await telemetry.currentMode() != .disabled else { return }
        await telemetry.recordLog(severity: level, body: body, attributes: attrs)
    }

    private func emitBootEnvironment() async {
        let osVersion = TelemetryClient.osVersionString()
        let appVersion = TelemetryClient.appVersionString()
        let appBuild = TelemetryClient.appBuildString()
        let model = Self.deviceModelIdentifier()
        let thermal = Self.thermalLabel(ProcessInfo.processInfo.thermalState)
        let lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        let fp = Self.memoryFootprintMB()
        var attrs = ["log.source": "system", "system.event": "boot_env", "os.version": osVersion, "app.version": appVersion, "app.build": appBuild, "device.model": model, "device.thermal_state": thermal, "device.low_power_mode": String(lowPower)]
        if let fp { attrs["device.memory_footprint_mb"] = String(fp) }
        await telemetry.recordLog(severity: .info, body: "Boot env iOS=\(osVersion) app=\(appVersion)(\(appBuild)) model=\(model) thermal=\(thermal) lowPower=\(lowPower)\(fp.map { " mem=\($0)MB" } ?? "")", attributes: attrs)
    }

    private static func collectOSLogEntries(after: Date, maxCount: Int) -> (entries: [HarvestedOSLog], newestDate: Date?) {
        guard let store = try? OSLogStore(scope: .currentProcessIdentifier),
              let entries = try? store.getEntries(at: store.position(date: after)) else { return ([], nil) }
        var collected: [HarvestedOSLog] = []
        var maxExamined: Date?
        for entry in entries {
            guard let log = entry as? OSLogEntryLog, log.date > after else { continue }
            maxExamined = maxExamined.map { max($0, log.date) } ?? log.date
            guard log.category != "telemetry" else { continue }
            let severity: ObservabilityLogLevel? = switch log.level {
            case .fault, .error: .error
            case .notice: .warn
            case .info: log.subsystem == "com.openlinklan.ios" ? .info : nil
            default: nil
            }
            guard let severity, !log.composedMessage.isEmpty else { continue }
            collected.append(HarvestedOSLog(severity: severity, message: log.composedMessage, subsystem: log.subsystem, category: log.category))
            if collected.count >= maxCount { return (collected, log.date) }
        }
        return (collected, maxExamined)
    }

    private static func thermalLabel(_ state: ProcessInfo.ThermalState) -> String {
        switch state {
        case .nominal: "nominal"
        case .fair: "fair"
        case .serious: "serious"
        case .critical: "critical"
        @unknown default: "unknown"
        }
    }

    private static func deviceModelIdentifier() -> String {
        #if canImport(Darwin)
        var uts = utsname()
        guard uname(&uts) == 0 else { return "unknown" }
        let capacity = MemoryLayout.size(ofValue: uts.machine)
        return withUnsafePointer(to: &uts.machine) { ptr in
            ptr.withMemoryRebound(to: CChar.self, capacity: capacity) { String(cString: $0) }
        }
        #else
        return "unknown"
        #endif
    }

    private static func memoryFootprintMB() -> Double? {
        #if canImport(Darwin)
        guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "mach_task_self_") else { return nil }
        let taskPort = UnsafeRawPointer(sym).loadUnaligned(as: mach_port_t.self)
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let kerr = withUnsafeMutablePointer(to: &info) { ptr in
            ptr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(taskPort, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        guard kerr == KERN_SUCCESS else { return nil }
        return (Double(info.phys_footprint) / 1_048_576.0 * 10).rounded() / 10
        #else
        return nil
        #endif
    }
}
