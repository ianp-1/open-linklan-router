import SwiftUI

struct BatteryThermalsView: View {
    @Bindable var session: AppSession

    private var charging: PowerChargingStatus {
        get { session.charging }
        nonmutating set { session.charging = newValue }
    }
    private var thermals: PowerThermalsStatus {
        get { session.thermals }
        nonmutating set { session.thermals = newValue }
    }
    private var governor: ThermalGovernorResponse? {
        get { session.featureCache.thermalGovernor }
        nonmutating set { session.featureCache.thermalGovernor = newValue }
    }
    @State private var deskPreset: DeskChargePreset = .off
    @State private var enableSc = false
    @State private var scTuisoc = 50.0
    @State private var showHardwareSheet = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isSaving = false
    @State private var didHydrateDraft = false

    private var topUpActive: Bool {
        charging.topUpActive == true
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadAll(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadAll(forceRefresh: true) }
        ) {
            if charging.underpoweredHub == true {
                StatusBanner(
                    charging.underpoweredHubReason ?? "Underpowered USB-C hub detected: power input may not keep up with peak load.",
                    tone: .warn
                )
                .accessibilityIdentifier("battery.underpoweredHub.banner")
            }

            if charging.thermalCapActive == true {
                StatusBanner(
                    "Thermal Protection is temporarily holding charging at 50% while cooling. Your saved policy applies automatically once temperatures return to normal.",
                    tone: .warn
                )
                .accessibilityIdentifier("battery.thermalCap.banner")
            }

            chargingCard

            if let governor {
                ThermalGovernorCard(
                    governor: governor,
                    charging: charging,
                    isWorking: isSaving,
                    onSelectProfile: { next in Task { await saveGovernorProfile(next) } }
                )
            } else {
                CalmLoadingCard(title: "Thermal Governor")
            }

            thermalsCard
        }
        .navigationTitle("Battery & Thermals")
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: $showHardwareSheet) {
            PowerHardwareSheet(session: session)
                .presentationDetents([.large])
        }
        .onAppear {
            if !didHydrateDraft {
                syncChargingForm(from: charging)
            }
        }
        .task(id: session.reloadGeneration) { await loadAll(forceRefresh: false) }
    }

    private var chargingCard: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Desk Battery Care").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Desk Battery Care",
                        text: "Caps battery charge at 50%, 60%, 80%, or a custom 50-100% target to protect battery health when plugged in 24/7."
                    )
                }
                Spacer()
                if isSaving { ProgressView().controlSize(.small) }
                StatusPill("\(charging.batteryPct)% · \(charging.chargingState.rawValue.capitalized)", tone: .accent)
            }

            ProgressView(value: Double(min(max(charging.batteryPct, 0), 100)) / 100.0)
                .tint(enableSc ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.cobaltAction)
                .accessibilityLabel("Battery level \(charging.batteryPct) percent")

            if let routerWatts = charging.routerWatts {
                KeyValueRow(
                    "Device Draw",
                    value: String(format: "%.2f W%@", routerWatts, charging.pdReady == true ? " · USB-C PD" : ""),
                    style: .numeric,
                    valueColor: DesignTokens.Colors.cobaltText
                )
            }
            KeyValueRow(
                "Charging Speed",
                value: charging.chargingState == .charging && charging.chargingWatts > 0
                    ? String(format: "+%.1f W · %.0f W PD", charging.chargingWatts, charging.pdcMaxWatts)
                    : String(format: "%.1f W · %.0f W PD", charging.chargingWatts, charging.pdcMaxWatts),
                style: .numeric
            )

            VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
                Text("Desk Care Preset")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Picker("Desk Care Preset", selection: $deskPreset) {
                    ForEach(DeskChargePreset.allKnown, id: \.self) { preset in
                        Text(preset.shortLabel).tag(preset)
                    }
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("battery.deskPreset.picker")
                .onChange(of: deskPreset) { _, next in
                    switch next {
                    case .off:
                        enableSc = false
                    case .desk50:
                        enableSc = true
                        scTuisoc = 50
                    case .desk60:
                        enableSc = true
                        scTuisoc = 60
                    case .daily80:
                        enableSc = true
                        scTuisoc = 80
                    default:
                        enableSc = true
                    }
                }
            }

            if deskPreset == .custom || enableSc {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        HStack(spacing: 4) {
                            Text("Charge Target Limit").font(DesignTokens.Typography.body)
                            CalmInfoHint(
                                "About Charge Target",
                                text: "50-60% is ideal for 24/7 desk operation; 80% balances longevity and portability."
                            )
                        }
                        Spacer()
                        Text("\(Int(scTuisoc))%")
                            .font(DesignTokens.Typography.numericLabel)
                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                    }
                    Slider(value: $scTuisoc, in: 50...100, step: 5)
                        .tint(DesignTokens.Colors.cobaltAction)
                        .accessibilityIdentifier("battery.cap.slider")
                        .accessibilityValue("\(Int(scTuisoc)) percent")
                        .disabled(!enableSc)
                        .onChange(of: scTuisoc) { _, next in
                            guard enableSc else { return }
                            let target = Int(next)
                            if target == 50 { deskPreset = .desk50 }
                            else if target == 60 { deskPreset = .desk60 }
                            else if target == 80 { deskPreset = .daily80 }
                            else { deskPreset = .custom }
                        }
                }
            }

            CalmActionButton("Apply Charging Policy", role: .primary) {
                Task { await saveCharging() }
            }
            .disabled(isSaving)
            .accessibilityIdentifier("battery.apply")

            if topUpActive {
                let remaining = charging.topUpRemainingS.map { Formatters.duration($0) } ?? "Active"
                StatusBanner(
                    "Top-Up to 100% active (\(remaining) remaining). Desk Battery Care cap will auto-restore when full.",
                    tone: .accent
                )
                CalmActionButton("Cancel Top-Up", systemImage: "xmark.circle", role: .secondary) {
                    Task { await toggleTopUp(enabled: false) }
                }
                .disabled(isSaving)
                .accessibilityIdentifier("battery.topUp.cancel")
            } else if charging.enableSc {
                CalmActionButton("Top-Up 100% Before Travel", systemImage: "bolt.batteryblock.fill", role: .secondary) {
                    Task { await toggleTopUp(enabled: true) }
                }
                .disabled(isSaving)
                .accessibilityIdentifier("battery.topUp.start")
            }

            CalmActionButton("Power & USB-C Hardware", systemImage: "cpu", role: .secondary) {
                showHardwareSheet = true
            }
            .accessibilityIdentifier("battery.hardware.open")

            CalmDisclosureSection("Electrical & Cell Details") {
                KeyValueRow("Voltage / Current", value: "\(charging.voltageMv) mV / \(charging.currentMa) mA", style: .numeric)
                if let vbus = charging.vbusMv, let ibus = charging.ibusMa {
                    KeyValueRow("USB Input (VBUS / IBUS)", value: "\(vbus) mV / \(ibus) mA", style: .numeric)
                }
                if let vsys = charging.vsysMv {
                    KeyValueRow("System Rail (VSYS)", value: "\(vsys) mV", style: .numeric)
                }
                KeyValueRow("Power / USB Input Max", value: String(format: "%.1f W / %.1f W", charging.chargingWatts, charging.pdcMaxWatts), style: .numeric)
                KeyValueRow("Battery Temp / Cycles", value: String(format: "%.1f°C · %d cycles", charging.tempC, charging.cycleCount), style: .numeric)
                if charging.chargeFullDesignAnomaly == true {
                    Text("Battery design capacity sysfs anomaly detected; using measured capacity telemetry.")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
        }
    }

    private var keyZones: [ThermalZone] {
        let notable = thermals.zones.filter { $0.highlight || $0.severity == .elevated || $0.severity == .hot }
        if !notable.isEmpty { return notable }
        return Array(thermals.zones.sorted { $0.tempC > $1.tempC }.prefix(3))
    }

    private var remainingZones: [ThermalZone] {
        let keyIds = Set(keyZones.map(\.id))
        return thermals.zones.filter { !keyIds.contains($0.id) }
    }

    private var thermalsCard: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Temperatures").font(DesignTokens.Typography.sectionHeading).lineLimit(1)
                    CalmInfoHint("About Device Temperatures", text: String(format: "Live hardware heat sensors across cellular, CPU, Wi-Fi, and battery. Normal below %.0f°C, hot at %.0f°C.", thermals.thresholds.elevatedC, thermals.thresholds.hotC))
                }
                Spacer()
                StatusPill(String(format: "Max %.1f°C · %@", thermals.highestTempC, thermals.overallSeverity.rawValue.capitalized), tone: tone(thermals.overallSeverity))
            }
            if thermals.zones.isEmpty {
                Divider()
                CalmEmptyStateRow(icon: "thermometer.medium", message: "No temperature sensors reported.")
            } else {
                ForEach(keyZones) { zone in
                    Divider()
                    thermalZoneRow(zone)
                }
                if !remainingZones.isEmpty {
                    CalmDisclosureSection("All Thermal Sensors", summary: "\(thermals.zones.count) zones") {
                        ForEach(Array(remainingZones.enumerated()), id: \.element.id) { idx, zone in
                            if idx > 0 { Divider() }
                            thermalZoneRow(zone)
                        }
                    }
                }
            }
        }
    }

    private func thermalZoneRow(_ zone: ThermalZone) -> some View {
        HStack {
            Text(zone.label).font(DesignTokens.Typography.body.weight(zone.highlight ? .semibold : .regular))
            Spacer()
            if zone.severity == .elevated || zone.severity == .hot {
                StatusPill(String(format: "%.1f°C · %@", zone.tempC, zone.severity.rawValue.capitalized), tone: tone(zone.severity))
            } else {
                Text(String(format: "%.1f°C", zone.tempC))
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.color(for: zone.severity).foreground)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func tone(_ sev: ThermalSeverity) -> PillTone {
        switch sev {
        case .normal: .good
        case .elevated: .warn
        case .hot: .bad
        default: .neutral
        }
    }

    private func syncChargingForm(from ch: PowerChargingStatus) {
        didHydrateDraft = true
        charging = ch
        enableSc = ch.enableSc
        scTuisoc = Double(min(100, max(50, ch.scTuisoc)))
        if let preset = ch.deskPreset {
            deskPreset = preset
        } else if !ch.enableSc {
            deskPreset = .off
        } else if ch.scTuisoc == 50 {
            deskPreset = .desk50
        } else if ch.scTuisoc == 60 {
            deskPreset = .desk60
        } else if ch.scTuisoc == 80 {
            deskPreset = .daily80
        } else {
            deskPreset = .custom
        }
    }

    private func loadAll(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            async let c = session.client.fetchPowerCharging()
            async let t = session.client.fetchPowerThermals()
            async let g = session.client.fetchThermalGovernor(forceRefresh: forceRefresh)
            let (ch, th, gov) = try await (c, t, g)
            syncChargingForm(from: ch)
            thermals = th
            governor = gov
        }
    }

    private func saveCharging() async {
        errorMessage = nil
        let targetSoc = deskPreset.targetSoc ?? Int(scTuisoc)
        let req = PowerChargingUpdateRequest(
            enableSc: deskPreset != .off && enableSc,
            scTuisoc: deskPreset == .off ? nil : targetSoc,
            scIbatLimit: nil,
            deskPreset: deskPreset
        )
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updatePowerCharging(req)
            syncChargingForm(from: updated)
            if updated.thermalCapActive == true {
                statusBanner = updated.enableSc
                    ? "Desk Battery Care saved (\(updated.scTuisoc)%); Thermal Protection holds 50% until cooled"
                    : "Desk Battery Care saved (Off); Thermal Protection holds 50% until cooled"
            } else {
                statusBanner = updated.enableSc
                    ? "Desk Battery Care updated (\(updated.scTuisoc)%)"
                    : "Desk Battery Care disabled (charging to 100%)"
            }
            await session.refreshStatus()
        }
    }

    private func toggleTopUp(enabled: Bool) async {
        errorMessage = nil
        let req = PowerTopUpRequest(enabled: enabled, timeoutS: nil)
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.setPowerTopUp(req)
            syncChargingForm(from: updated)
            statusBanner = enabled
                ? "Top-Up to 100% started (auto-restores cap when full)."
                : "Top-Up cancelled; Desk Battery Care cap restored."
            await session.refreshStatus()
        }
    }

    private func saveGovernorProfile(_ profile: PowerProfile) async {
        errorMessage = nil
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateThermalGovernor(ThermalGovernorUpdateRequest(profile: profile))
            governor = updated
            statusBanner = "Thermal Governor set to \(updated.configuredProfile.displayLabel) (active: \(updated.effectiveProfile.displayLabel))."
            await session.refreshStatus()
        }
    }
}
