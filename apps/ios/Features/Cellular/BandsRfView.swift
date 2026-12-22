import SwiftUI

struct BandsRfView: View {
    @Bindable var session: AppSession

    private var bandsState: ModemBandsState? {
        get { session.featureCache.modemBands }
        nonmutating set { session.featureCache.modemBands = newValue }
    }
    private var rfDiagnostics: RfDiagnosticsResponse? {
        get { session.featureCache.rfDiagnostics }
        nonmutating set { session.featureCache.rfDiagnostics = newValue }
    }
    private var rfAuto: RfAutoResponse? {
        get { session.featureCache.rfAuto }
        nonmutating set { session.featureCache.rfAuto = newValue }
    }

    @State private var selectedLte: Set<Int> = []
    @State private var selectedNr: Set<Int> = []
    @State private var lockRat: CellLockRat = .nr
    @State private var lockArfcn = ""
    @State private var lockPci = ""
    @State private var lockMode = 0
    @State private var lockGsm1900 = false
    @State private var confirmAirplane = false
    @State private var showSignalFinder = false
    @State private var confirmLockCell = false
    @State private var confirmClearLock = false
    @State private var confirmResetBands = false
    @State private var confirmResetDefaults = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadAll(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadAll(forceRefresh: true) },
            dismissKeyboard: true
        ) {
            if let rfDiagnostics {
                RfLiveDiagnosticsCard(
                    status: session.status,
                    diagnostics: rfDiagnostics,
                    rfAuto: rfAuto,
                    onOpenSignalFinder: { showSignalFinder = true }
                )
            } else {
                CalmLoadingCard(title: "Cellular Signal")
            }

            radioControlsCard

            CalmCard {
                Text("Advanced Radio Tools").font(DesignTokens.Typography.sectionHeading)
                if let rfAuto {
                    CalmDisclosureSection("Signal Optimization", summary: rfAutoSummary(rfAuto), defaultExpanded: false) {
                        RfAutoPilotCard(
                            rfAuto: rfAuto,
                            isWorking: isWorking,
                            onUpdateConfig: { next in Task { await updateRfAuto(next) } },
                            onSelectPreset: { preset in Task { await applyRfPreset(preset) } },
                            onTriggerSweep: { Task { await triggerRfSweep() } },
                            onClearRfMap: { Task { await clearRfMap() } }
                        )
                    }
                }
                if let rfDiagnostics {
                    CalmDisclosureSection("Live Signal Details", summary: diagnosticsSummary(rfDiagnostics), defaultExpanded: false) {
                        RfLiveDiagnosticsDetailsView(
                            status: session.status,
                            diagnostics: rfDiagnostics,
                            liveLteRsrp: session.telemetryStore.latestLteRsrp,
                            liveNrRsrp: session.telemetryStore.latestNrRsrp
                        )
                    }
                    CalmDisclosureSection("Nearby Cell Towers", summary: neighborSummary(rfDiagnostics), defaultExpanded: false) {
                        NeighborCellsCard(
                            cells: rfDiagnostics.cells,
                            cellLock: bandsState?.cellLock ?? CellLockState(locked: false, rat: nil, arfcn: nil, pci: nil, lockMode: nil),
                            isWorking: isWorking,
                            onLockCell: { cell in Task { await lockNeighborCell(cell) } }
                        )
                    }
                }
                if bandsState != nil {
                    CalmDisclosureSection("Cellular Bands", summary: bandSummary, defaultExpanded: false) {
                        bandLockContent
                    }
                    CalmDisclosureSection("Physical Cell Lock", defaultExpanded: false) { cellLockContent }
                }
                PlmnApnSection(session: session, errorMessage: $errorMessage, statusBanner: $statusBanner)
            }
        }
        .onAppear {
            if let state = bandsState { syncBandDrafts(from: state) }
        }
        .task(id: session.reloadGeneration) { await loadAll() }
        .sheet(isPresented: $showSignalFinder) {
            if let rfDiagnostics {
                SignalFinderSheet(session: session, initialDiagnostics: rfDiagnostics)
            }
        }
        .alert("Enable Airplane Mode?", isPresented: $confirmAirplane) {
            Button("Suspend Radio", role: .destructive) { Task { await toggleAirplane(true) } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Enabling Airplane Mode suspends the cellular radio and pauses mobile data until switched off.")
        }
        .alert("Lock Physical Cell?", isPresented: $confirmLockCell) {
            Button("Lock Cell", role: .destructive) { Task { await applyCellLock() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(cellLockConfirmMessage)
        }
        .alert("Clear Cell Lock?", isPresented: $confirmClearLock) {
            Button("Clear Lock", role: .destructive) { Task { await clearCellLock() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Releases the current cell lock so the modem can roam freely across nearby towers.")
        }
        .alert("Reset All Bands?", isPresented: $confirmResetBands) {
            Button("Reset Bands", role: .destructive) { Task { await resetAllBands() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Re-enables all supported LTE and 5G NR bands on the modem.")
        }
        .alert("Reset Radio Defaults?", isPresented: $confirmResetDefaults) {
            Button("Reset Defaults", role: .destructive) { Task { await resetRadioDefaults() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Disables Airplane Mode, enables mobile data, restores 5G Auto mode, clears cell lock, and re-enables all supported bands.")
        }
        .sensoryFeedback(.warning, trigger: confirmAirplane)
    }

    private var cellLockConfirmMessage: String {
        let modeText = lockMode == 3 ? "Cell (3)" : "Frequency (0)"
        let trimmedPci = lockPci.trimmingCharacters(in: .whitespacesAndNewlines)
        let pciText = trimmedPci.isEmpty ? "any PCI" : "PCI \(trimmedPci)"
        return "Lock modem to \(lockRat.rawValue) \(modeText), ARFCN \(lockArfcn), \(pciText)? Signal may drop if the tower is unreachable."
    }

    private var radioControlsCard: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Radio & Data").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint("About Network Modes", text: "5G Auto lets the modem use any 5G, 4G, or 3G tower. Narrower modes restrict allowed radio generations.")
                }
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
            }
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())], spacing: 8) {
                ForEach(NrMode.allKnown, id: \.self) { mode in
                    let isSelected = session.status.nrMode == mode
                    let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
                    Button {
                        Task { await setNrMode(mode) }
                    } label: {
                        Text(mode.shortLabel)
                            .font(DesignTokens.Typography.label.weight(isSelected ? .semibold : .medium))
                            .foregroundStyle(isSelected ? Color.white : DesignTokens.Colors.inkPrimary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                            .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .background(isSelected ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.porcelainGround)
                            .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: isSelected ? 0 : 1))
                            .clipShape(shape)
                            .contentShape(shape)
                    }
                    .buttonStyle(.plain)
                    .disabled(isWorking)
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                    .accessibilityLabel(mode.displayLabel)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("bands.nrmode.picker")

            Toggle("Mobile Data", isOn: Binding(
                get: { session.status.mobileDataEnabled },
                set: { val in Task { await setData(mobile: val, roaming: session.status.dataRoamingEnabled) } }
            )).calmToggle().disabled(isWorking)

            Toggle("Data Roaming", isOn: Binding(
                get: { session.status.dataRoamingEnabled },
                set: { val in Task { await setData(mobile: session.status.mobileDataEnabled, roaming: val) } }
            )).calmToggle().disabled(isWorking)

            Toggle("Airplane Mode", isOn: Binding(
                get: { session.status.airplaneMode },
                set: { val in if val { confirmAirplane = true } else { Task { await toggleAirplane(false) } } }
            )).calmToggle().disabled(isWorking)

            Divider()
            CalmActionButton("Reset Radio Defaults", role: .secondary) {
                confirmResetDefaults = true
            }
            .disabled(isWorking)
        }
    }

    private func rfAutoSummary(_ rfAuto: RfAutoResponse) -> String {
        if !rfAuto.config.enabled { return "Off" }
        if rfAuto.status.state.isActionable { return rfAuto.status.state.displayLabel }
        return "\(rfAuto.status.state.displayLabel) · \(rfAuto.status.activePreset.displayLabel)"
    }

    private func diagnosticsSummary(_ diagnostics: RfDiagnosticsResponse) -> String {
        let score = session.status.rfScore ?? diagnostics.rfScore
        let bw = session.status.caBandwidthMhz ?? diagnostics.caBandwidthMhz
        return bw > 0 ? "Score \(score) · \(Int(bw.rounded())) MHz" : "Score \(score)"
    }

    private func neighborSummary(_ diagnostics: RfDiagnosticsResponse) -> String {
        bandsState?.cellLock.locked == true ? "Locked" : "\(diagnostics.cells.count) visible"
    }

    private var hasCustomBandMask: Bool {
        guard let bandsState else { return false }
        let lteRestricted = bandsState.lteBands.contains { $0.supported && !$0.enabled }
        let nrRestricted = bandsState.nrBands.contains { $0.supported && !$0.enabled }
        return lteRestricted || nrRestricted
    }

    private var bandSummary: String {
        guard let bandsState else { return "None" }
        let supportedCount = bandsState.nrBands.filter(\.supported).count + bandsState.lteBands.filter(\.supported).count
        let enabledCount = selectedNr.count + selectedLte.count
        guard supportedCount > 0 else { return "None" }
        if !hasCustomBandMask && enabledCount == supportedCount { return "All bands" }
        return "\(enabledCount)/\(supportedCount) enabled"
    }

    private var bandLockContent: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack(spacing: DesignTokens.Spacing.xs) {
                HStack(spacing: 4) {
                    Text("Band Mask").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    CalmInfoHint("About Band Selection", text: "Restrict which 5G and 4G frequencies the modem uses. Leave all supported bands enabled for best coverage.")
                }
                Spacer()
                CalmActionButton("Reset All", role: .secondary, fullWidth: false) { confirmResetBands = true }.disabled(isWorking)
                CalmActionButton("Apply", role: .primary, fullWidth: false) { Task { await applyBands() } }.disabled(isWorking)
            }
            bandSection("5G NR Bands", entries: bandsState?.nrBands ?? [], selected: $selectedNr, empty: "No 5G NR bands reported.")
            Divider()
            bandSection("LTE Bands", entries: bandsState?.lteBands ?? [], selected: $selectedLte, empty: "No LTE bands reported.")
        }
    }

    @ViewBuilder
    private func bandSection(_ title: String, entries: [BandEntry], selected: Binding<Set<Int>>, empty: String) -> some View {
        Text("\(title) (\(entries.count))").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
        if entries.isEmpty {
            CalmEmptyStateRow(icon: "antenna.radiowaves.left.and.right", message: empty)
        } else {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 64), spacing: 8)], spacing: 8) {
                ForEach(entries) { entry in
                    let isSelected = selected.wrappedValue.contains(entry.band)
                    let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.lg, style: .continuous)
                    Button {
                        if isSelected { selected.wrappedValue.remove(entry.band) } else { selected.wrappedValue.insert(entry.band) }
                    } label: {
                        Text(entry.label)
                            .font(DesignTokens.Typography.numericLabel)
                            .foregroundStyle(isSelected ? Color.white : DesignTokens.Colors.inkPrimary)
                            .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .background(isSelected ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.porcelainGround)
                            .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: isSelected ? 0 : 1))
                            .clipShape(shape)
                            .contentShape(shape)
                    }
                    .buttonStyle(.plain)
                    .disabled(!entry.supported || isWorking)
                    .opacity(entry.supported ? 1.0 : 0.45)
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                    .accessibilityLabel("\(entry.label)\(entry.supported ? "" : ", unsupported")")
                }
            }
        }
    }

    private var cellLockContent: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack {
                Text("Status").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                StatusPill(bandsState?.cellLock.locked == true ? "Locked" : "Unlocked", tone: bandsState?.cellLock.locked == true ? .warn : .neutral)
            }
            Picker("RAT", selection: $lockRat) {
                ForEach(CellLockRat.allKnown, id: \.self) { rat in
                    Text(rat.rawValue).tag(rat)
                }
            }
            .pickerStyle(.segmented)
            Picker("Lock Mode", selection: $lockMode) {
                Text("Frequency (0)").tag(0)
                Text("Cell (3)").tag(3)
            }
            .pickerStyle(.segmented)
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmLabeledField("ARFCN", placeholder: "ARFCN", text: $lockArfcn, font: DesignTokens.Typography.numericValue, keyboard: .numberPad)
                CalmLabeledField(
                    lockMode == 3 ? "PCI (0-1007)" : "PCI (optional)",
                    placeholder: lockMode == 3 ? "0-1007" : "Optional",
                    text: $lockPci,
                    font: DesignTokens.Typography.numericValue,
                    keyboard: .numberPad
                )
            }
            if lockRat == .gsm {
                Toggle("GSM 1900 (PCS Band)", isOn: $lockGsm1900)
                    .calmToggle()
                    .disabled(isWorking)
            }
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton("Lock Cell", role: .primary) { requestCellLock() }.disabled(isWorking)
                CalmActionButton("Clear Lock", role: .secondary) { confirmClearLock = true }.disabled(isWorking)
            }
        }
    }

    private func syncBandDrafts(from state: ModemBandsState) {
        selectedLte = Set(state.lteBands.filter(\.enabled).map(\.band))
        selectedNr = Set(state.nrBands.filter(\.enabled).map(\.band))
        if state.cellLock.locked {
            if let rat = state.cellLock.rat { lockRat = rat }
            if let arfcn = state.cellLock.arfcn { lockArfcn = String(arfcn) }
            lockPci = state.cellLock.pci.map(String.init) ?? ""
            if let mode = state.cellLock.lockMode { lockMode = mode }
            lockGsm1900 = state.cellLock.gsm1900 ?? false
        }
    }

    private func loadAll(forceRefresh: Bool = false) async {
        await performAction(onError: { errorMessage = $0 }) {
            async let bandsReq = session.client.fetchModemBands()
            async let diagReq = session.client.fetchRfDiagnostics(forceRefresh: forceRefresh)
            async let autoReq = session.client.fetchRfAuto(forceRefresh: forceRefresh)

            let state = try await bandsReq
            bandsState = state
            syncBandDrafts(from: state)

            if let diag = try? await diagReq { rfDiagnostics = diag }
            if let auto = try? await autoReq { rfAuto = auto }
        }
    }

    private func updateRfAuto(_ next: RfAutoConfig) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateRfAuto(next)
            rfAuto = updated
            statusBanner = updated.config.enabled ? "Signal optimization updated" : "Signal optimization turned off"
        }
    }

    private func applyRfPreset(_ preset: RfPreset) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            rfAuto = try await session.client.applyRfPreset(preset)
            if let diag = try? await session.client.fetchRfDiagnostics(forceRefresh: true) { rfDiagnostics = diag }
            await session.refreshStatus()
            statusBanner = "Signal priority set to \(preset.displayLabel)"
        }
    }

    private func triggerRfSweep() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.triggerRfSweep()
            if var current = rfAuto {
                current.status = res.status
                rfAuto = current
            }
            if let diag = try? await session.client.fetchRfDiagnostics(forceRefresh: true) { rfDiagnostics = diag }
            statusBanner = res.message.isEmpty ? "Signal optimization complete" : res.message
        }
    }

    private func clearRfMap() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            rfAuto = try await session.client.clearRfMap()
            statusBanner = "Learned tower list cleared"
        }
    }

    private func lockNeighborCell(_ cell: NeighborCell) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let rat = CellLockRat(rawValue: cell.rat.uppercased())
            let req = CellLockRequest(rat: rat, arfcn: cell.arfcn, pci: cell.pci, lockMode: 0, gsm1900: nil)
            let updatedLock = try await session.client.setCellLock(req)
            if var current = bandsState {
                current.cellLock = updatedLock
                bandsState = current
            }
            lockRat = rat
            lockArfcn = String(cell.arfcn)
            lockPci = String(cell.pci)
            lockMode = 0
            statusBanner = "Locked to \(cell.bandLabel) (PCI \(cell.pci))"
        }
    }

    private func applyBands() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            bandsState = try await session.client.setModemBands(SetModemBandsRequest(lteBands: selectedLte.sorted(), nrBands: selectedNr.sorted()))
            statusBanner = "Band mask updated"
        }
    }

    private func resetAllBands() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let state = try await session.client.resetModemBands()
            bandsState = state
            selectedLte = Set(state.lteBands.filter(\.enabled).map(\.band))
            selectedNr = Set(state.nrBands.filter(\.enabled).map(\.band))
            statusBanner = "All supported bands re-enabled"
        }
    }

    private func resetRadioDefaults() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.resetModemDefaults()
            bandsState = res.bands
            selectedLte = Set(res.bands.lteBands.filter(\.enabled).map(\.band))
            selectedNr = Set(res.bands.nrBands.filter(\.enabled).map(\.band))
            lockGsm1900 = false
            await session.refreshStatus(forceRefresh: true)
            statusBanner = "Radio defaults restored"
        }
    }

    private func setNrMode(_ mode: NrMode) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.setNrMode(mode)
            await session.refreshStatus()
            statusBanner = "Network mode set to \(mode.displayLabel)"
        }
    }

    private func setData(mobile: Bool, roaming: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.setMobileData(MobileDataRequest(mobileDataEnabled: mobile, dataRoamingEnabled: roaming))
            await session.refreshStatus()
        }
    }

    private func toggleAirplane(_ enabled: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.setAirplaneMode(enabled)
            await session.refreshStatus()
            statusBanner = res.enabled ? "Airplane mode enabled" : "Airplane mode disabled"
        }
    }

    private func parseCellLockInputs() -> (arfcn: Int, pci: Int?)? {
        guard let arfcn = Int(lockArfcn.trimmingCharacters(in: .whitespacesAndNewlines)), arfcn >= 0 else {
            errorMessage = "Enter a valid non-negative numeric ARFCN."
            return nil
        }
        let trimmedPci = lockPci.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmedPci.isEmpty {
            if lockMode == 3 {
                errorMessage = "PCI (0-1007) is required for Cell (3) lock mode."
                return nil
            }
            return (arfcn, nil)
        }
        guard let pci = Int(trimmedPci), (0...1007).contains(pci) else {
            errorMessage = "PCI must be between 0 and 1007."
            return nil
        }
        return (arfcn, pci)
    }

    private func requestCellLock() {
        guard parseCellLockInputs() != nil else { return }
        confirmLockCell = true
    }

    private func applyCellLock() async {
        guard let parsed = parseCellLockInputs() else { return }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updatedLock = try await session.client.setCellLock(
                CellLockRequest(
                    rat: lockRat,
                    arfcn: parsed.arfcn,
                    pci: parsed.pci,
                    lockMode: lockMode,
                    gsm1900: lockRat == .gsm ? lockGsm1900 : nil
                )
            )
            if var current = bandsState {
                current.cellLock = updatedLock
                bandsState = current
            }
            let pciDesc = parsed.pci.map { " PCI \($0)" } ?? ""
            statusBanner = "Cell lock applied (\(lockRat.rawValue)\(pciDesc))"
        }
    }

    private func clearCellLock() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updatedLock = try await session.client.clearCellLock()
            if var current = bandsState {
                current.cellLock = updatedLock
                bandsState = current
            }
            statusBanner = "Cell lock cleared"
        }
    }
}
