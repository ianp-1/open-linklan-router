import PhotosUI
import SwiftUI

struct EsimView: View {
    @Bindable var session: AppSession

    @State private var lpaInput = ""
    @State private var confirmationCode = ""
    @State private var needsCc = false
    @State private var selectedQrPhoto: PhotosPickerItem?
    @State private var nicknameTarget: EsimProfile?
    @State private var nicknameDraft = ""
    @State private var deleteTarget: EsimProfile?
    @State private var showEs10bSheet = false
    @State private var showEuiccInfo2 = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false
    @State private var isDownloading = false
    @State private var isCancellingDownload = false
    @State private var hasLoadedOnce = false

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
            simSlotCard
            euiccCard
            EsimAutoFailoverCard(session: session, statusBanner: $statusBanner, errorMessage: $errorMessage)
            downloadCard
        }
        .task(id: session.reloadGeneration) { await loadAll(forceRefresh: false) }
        .sheet(item: $nicknameTarget) { profile in nicknameSheet(for: profile) }
        .sheet(isPresented: $showEs10bSheet) {
            Es10bProxySheet(session: session, initialLpa: lpaInput) { Task { await loadAll(forceRefresh: true) } }
        }
        .sheet(isPresented: $showEuiccInfo2) {
            if let euicc = session.euicc, let info2 = euicc.euiccInfo2 {
                EuiccInfo2Sheet(eid: euicc.eid, info: info2)
            }
        }
        .alert("Delete eSIM Profile?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Delete", role: .destructive) { if let target = deleteTarget { Task { await deleteProfile(target) } } }
            Button("Cancel", role: .cancel) { deleteTarget = nil }
        } message: {
            Text("Removing \(deleteTarget?.serviceProviderName ?? "profile") (\(deleteTarget?.iccidMasked ?? "")) sends a carrier removal notice.")
        }
        .sensoryFeedback(.warning, trigger: deleteTarget != nil)
    }

    private var simSlotCard: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Active SIM Slot").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint("About SIM Slots", text: "Choose whether the router uses its built-in digital eSIM (Slot 1) or a physical nano-SIM card (Slot 0).")
                }
                Spacer()
                if isWorking || session.simSlot == nil { ProgressView().controlSize(.small) }
            }
            if let simSlot = session.simSlot {
                Picker("SIM Slot", selection: Binding(get: { simSlot.slot }, set: { next in Task { await switchSlot(next) } })) {
                    Text("Slot 1 (eSIM)").tag(1)
                    Text("Slot 0 (Physical)").tag(0)
                }
                .pickerStyle(.segmented).disabled(isWorking).accessibilityIdentifier("esim.simslot.picker")
                Text("\(simSlot.euiccPresent ? "Built-in eSIM ready" : "eSIM unavailable") · \(simSlot.physicalSimPresent ? "Physical SIM present" : "Physical tray empty")")
                    .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            } else {
                Text(hasLoadedOnce ? "Unavailable, pull to refresh." : "Loading SIM slot status…")
                    .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
    }

    private var euiccCard: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Saved eSIM Profiles").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint("About eSIM Profiles", text: "Enable, rename, or remove carrier plans stored on the router's built-in eSIM chip.")
                }
                Spacer()
                if session.euicc?.singleFlightLocked == true { StatusPill("Busy", tone: .warn) }
            }
            if let euicc = session.euicc {
                HStack(alignment: .center, spacing: DesignTokens.Spacing.xs) {
                    KeyValueRow("eSIM Chip ID (EID)", value: euicc.eidMasked, style: .monospaced)
                    Button {
                        QrImageDecoder.copyToPasteboard(euicc.eid)
                        statusBanner = "Copied full EID"
                    } label: {
                        Image(systemName: "doc.on.doc")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                            .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Copy full EID")
                }
                if euicc.euiccInfo2 != nil {
                    CalmActionButton("Hardware Info (EUICCInfo2)", systemImage: "cpu", role: .secondary) {
                        showEuiccInfo2 = true
                    }
                }
                if euicc.profiles.isEmpty {
                    Divider()
                    CalmEmptyStateRow(icon: "simcard", message: "No eSIM profiles installed on Slot \(euicc.slot).")
                } else {
                    ForEach(euicc.profiles) { profile in
                        Divider()
                        EsimProfileRow(
                            profile: profile,
                            isWorking: isWorking,
                            onCopyIccid: {
                                QrImageDecoder.copyToPasteboard(profile.iccid)
                                statusBanner = "Copied ICCID \(profile.iccidMasked)"
                            },
                            onEnable: { Task { await enableProfile(profile) } },
                            onDisable: { Task { await disableProfile(profile) } },
                            onRename: { nicknameDraft = profile.nickname ?? ""; nicknameTarget = profile },
                            onDelete: { deleteTarget = profile }
                        )
                    }
                }
            } else {
                HStack(spacing: 8) {
                    if !hasLoadedOnce { ProgressView().controlSize(.small) }
                    Text(hasLoadedOnce ? "Unavailable, pull to refresh." : "Loading eSIM profiles…")
                        .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                .padding(.vertical, 4)
            }
            CalmDisclosureSection("Carrier Sync Receipts (Auto)") {
                CarrierSyncReceiptsView(session: session, isWorking: $isWorking, statusBanner: $statusBanner, errorMessage: $errorMessage)
            }
        }
    }

    private var downloadCard: some View {
        let parsed = ParsedLpaCode.parse(lpaInput)
        let progress = session.telemetryStore.lastEsimProgress
        let downloadActive = isDownloading || (progress?.active == true)
        return CalmCard {
            HStack(spacing: 4) {
                Text("Add eSIM Profile").font(DesignTokens.Typography.sectionHeading)
                CalmInfoHint("About Installing an eSIM", text: "Paste a carrier activation string (starting with LPA:1$) or pick a QR code screenshot from Photos.")
            }
            CalmLabeledField("Activation Code", placeholder: "LPA:1$smdp.example$MATCHING-ID", text: $lpaInput, axis: .vertical, accessibilityLabel: "eSIM activation code")
                .lineLimit(2...3)
                .accessibilityIdentifier("esim.lpa.input")

            if let progress, progress.active == true || progress.errorMessage != nil || progress.phase == .complete || progress.phase == .cancelled {
                Divider()
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(progress.phaseLabel ?? progress.phase.rawValue.replacingOccurrences(of: "_", with: " ").capitalized)
                            .font(DesignTokens.Typography.body.weight(.medium))
                            .foregroundStyle(progress.errorMessage != nil ? DesignTokens.Colors.crimsonDanger : DesignTokens.Colors.inkPrimary)
                        Spacer()
                        if let step = progress.step, let total = progress.totalSteps, total > 0 {
                            Text("Step \(step)/\(total)")
                                .font(DesignTokens.Typography.numericLabel)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                    }
                    if let step = progress.step, let total = progress.totalSteps, total > 0, progress.active == true {
                        ProgressView(value: Double(min(step, total)), total: Double(total))
                    }
                    if let iccid = progress.iccidMasked, !iccid.isEmpty {
                        KeyValueRow("ICCID", value: iccid, style: .monospaced)
                    }
                    if let err = progress.errorMessage, !err.isEmpty {
                        Text(err)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                    }
                }
            }

            if parsed.valid {
                CalmDisclosureSection("Parsed Carrier Details") {
                    KeyValueRow("Carrier Server", value: parsed.smdp, style: .monospaced)
                    KeyValueRow("Matching ID", value: parsed.matchingId.isEmpty ? "EID-bound (none)" : parsed.matchingId, style: .monospaced)
                }
            }
            if parsed.ccRequired || needsCc {
                CalmLabeledField("Confirmation Code", placeholder: "Confirmation Code", text: $confirmationCode, accessibilityLabel: "eSIM confirmation code")
            }
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton("Download eSIM", role: .primary) { Task { await startDownload() } }
                    .disabled(isWorking || !parsed.valid)
                PhotosPicker(selection: $selectedQrPhoto, matching: .images) {
                    CalmButtonLabel("QR Photo", systemImage: "photo", role: .secondary)
                }
                .buttonStyle(CalmPressButtonStyle()).disabled(isWorking)
            }
            if downloadActive {
                CalmActionButton(isCancellingDownload ? "Cancelling..." : "Cancel Download", role: .destructive) {
                    Task { await cancelDirectDownload() }
                }
                .disabled(isCancellingDownload)
            }
            CalmDisclosureSection("Advanced Options") {
                CalmActionButton("Relay via iPhone Data", role: .secondary) { showEs10bSheet = true }
                    .disabled(isWorking).accessibilityIdentifier("esim.es10b.button")
            }
        }
        .onChange(of: selectedQrPhoto) { _, item in
            guard let item else { return }
            Task {
                if let data = try? await item.loadTransferable(type: Data.self),
                   let decoded = QrImageDecoder.decodeString(fromImageData: data) {
                    lpaInput = decoded
                } else {
                    errorMessage = "No QR code found in the selected photo."
                }
            }
        }
    }

    private func nicknameSheet(for profile: EsimProfile) -> some View {
        NavigationStack {
            Form {
                Section("Profile \(profile.iccidMasked)") {
                    TextField("Nickname", text: $nicknameDraft).accessibilityLabel("Profile nickname")
                }
            }
            .navigationTitle("Set Nickname")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { nicknameTarget = nil } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        let draft = nicknameDraft
                        nicknameTarget = nil
                        Task { await saveNickname(profile, nickname: draft) }
                    }
                }
            }
        }
    }

    private func isCancellation(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        return false
    }

    private func sameIccid(_ a: String, _ b: String) -> Bool {
        let norm: (String) -> String = { s in
            var t = s.trimmingCharacters(in: .whitespacesAndNewlines)
            while t.hasSuffix("F") || t.hasSuffix("f") { t.removeLast() }
            return t.lowercased()
        }
        let na = norm(a)
        return !na.isEmpty && na == norm(b)
    }

    private func loadAll(forceRefresh: Bool = false) async {
        let client = session.client
        enum LoadOutcome: Sendable {
            case simSlot(Result<SimSlotStatus, any Error>)
            case euicc(Result<EuiccInfo, any Error>)
        }
        var firstError: Error?
        await withTaskGroup(of: LoadOutcome.self) { group in
            group.addTask {
                do { return .simSlot(.success(try await client.fetchSimSlot(forceRefresh: forceRefresh))) }
                catch { return .simSlot(.failure(error)) }
            }
            group.addTask {
                do { return .euicc(.success(try await client.fetchEuicc(forceRefresh: forceRefresh))) }
                catch { return .euicc(.failure(error)) }
            }
            for await outcome in group {
                guard !Task.isCancelled else { continue }
                switch outcome {
                case .simSlot(.success(let value)): session.simSlot = value
                case .euicc(.success(let value)): session.euicc = value
                case .simSlot(.failure(let err)), .euicc(.failure(let err)):
                    if !isCancellation(err), firstError == nil { firstError = err }
                }
            }
        }
        guard !Task.isCancelled else { return }
        hasLoadedOnce = true
        if let firstError {
            errorMessage = Formatters.errorText(firstError)
        }
    }

    private func switchSlot(_ slot: Int) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            session.simSlot = try await session.client.setSimSlot(slot)
            if slot == 1 { session.euicc = try await session.client.fetchEuicc(forceRefresh: true) }
            statusBanner = "Active slot switched to Slot \(slot)"
        }
    }

    private func enableProfile(_ profile: EsimProfile) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            let res = try await session.client.enableEsimProfile(iccid: profile.iccid)
            statusBanner = res.message
            if var current = session.euicc {
                for idx in current.profiles.indices {
                    current.profiles[idx].state = sameIccid(current.profiles[idx].iccid, res.iccid) ? .enabled : .disabled
                }
                session.euicc = current
            }
            if let refreshed = try? await session.client.fetchEuicc(forceRefresh: true) {
                session.euicc = refreshed
            }
        }
    }

    private func disableProfile(_ profile: EsimProfile) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            let res = try await session.client.disableEsimProfile(iccid: profile.iccid)
            statusBanner = res.message
            if var current = session.euicc {
                for idx in current.profiles.indices where sameIccid(current.profiles[idx].iccid, res.iccid) {
                    current.profiles[idx].state = .disabled
                }
                session.euicc = current
            }
            if let refreshed = try? await session.client.fetchEuicc(forceRefresh: true) {
                session.euicc = refreshed
            }
        }
    }

    private func deleteProfile(_ profile: EsimProfile) async {
        deleteTarget = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            statusBanner = try await session.client.deleteEsimProfile(iccid: profile.iccid).message
            await loadAll(forceRefresh: true)
        }
    }

    private func saveNickname(_ profile: EsimProfile, nickname: String) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            let updated = try await session.client.setEsimNickname(iccid: profile.iccid, nickname: nickname)
            if var current = session.euicc,
               let idx = current.profiles.firstIndex(where: { $0.iccid == updated.iccid }) {
                current.profiles[idx] = updated
                session.euicc = current
            } else {
                session.euicc = try await session.client.fetchEuicc(forceRefresh: true)
            }
            statusBanner = "Nickname updated"
        }
    }

    private func startDownload() async {
        isDownloading = true
        defer { isDownloading = false }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            let trimmedCc = confirmationCode.trimmingCharacters(in: .whitespacesAndNewlines)
            let res = try await session.client.downloadEsim(EsimDownloadRequest(
                activationCode: lpaInput.trimmingCharacters(in: .whitespacesAndNewlines),
                confirmationCode: trimmedCc.isEmpty ? nil : trimmedCc,
                pprConfirmed: true
            ))
            needsCc = res.confirmationCodeRequired || res.phase == .ccRequired
            statusBanner = switch res.phase {
            case .ccRequired:
                "Confirmation code required. Enter it above and tap Download eSIM again."
            case .complete:
                "eSIM profile installed."
            case .installing:
                "Installing eSIM profile..."
            case .cancelled:
                "eSIM download cancelled."
            case .pprRequired:
                "Carrier policy confirmation required."
            default:
                "Download phase: \(res.phase.rawValue)"
            }
            await loadAll(forceRefresh: true)
        }
    }

    private func cancelDirectDownload() async {
        await performAction(busy: { isCancellingDownload = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.cancelEsimDownload()
            statusBanner = res.message
            await loadAll(forceRefresh: true)
        }
    }
}
