import SwiftUI

struct EuiccInfo2Sheet: View {
    let eid: String
    let info: EuiccHardwareInfo
    @Environment(\.dismiss) private var dismiss
    @State private var copiedLabel: String?

    var body: some View {
        NavigationStack {
            CalmScreenScroll(statusMessage: copiedLabel, onDismissStatus: { copiedLabel = nil }) {
                CalmCard {
                    Text("eUICC Hardware Metadata").font(DesignTokens.Typography.sectionHeading)
                    KeyValueRow("EID", value: eid, style: .monospaced)
                    if let svn = info.svn { KeyValueRow("SVN (RSP Spec)", value: svn, style: .monospaced) }
                    if let pv = info.profileVersion { KeyValueRow("Profile Version", value: pv, style: .monospaced) }
                    if let fw = info.firmwareVersion { KeyValueRow("Firmware Version", value: fw, style: .monospaced) }
                    if let pp = info.ppVersion { KeyValueRow("PP Version", value: pp, style: .monospaced) }
                    if let sas = info.sasAccreditation { KeyValueRow("SAS Accreditation", value: sas, style: .monospaced) }
                    if let nvm = info.freeNvmBytes { KeyValueRow("Free NVM", value: Formatters.bytes(Int64(clamping: nvm)), style: .numeric) }
                    if let ram = info.freeRamBytes { KeyValueRow("Free RAM", value: Formatters.bytes(Int64(clamping: ram)), style: .numeric) }
                    if let ci = info.ciKeyCount { KeyValueRow("CI Key Count", value: String(ci), style: .numeric) }
                }

                if info.rawInfo1Hex != nil || info.rawInfo2Hex != nil {
                    CalmCard {
                        Text("Raw TLV Hex").font(DesignTokens.Typography.sectionHeading)
                        if let raw1 = info.rawInfo1Hex, !raw1.isEmpty {
                            hexBlock(title: "EUICCInfo1", hex: raw1)
                        }
                        if let raw2 = info.rawInfo2Hex, !raw2.isEmpty {
                            hexBlock(title: "EUICCInfo2", hex: raw2)
                        }
                    }
                }
            }
            .navigationTitle("EUICCInfo2")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }

    private func hexBlock(title: String, hex: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(title).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                CalmActionButton("Copy", role: .secondary, fullWidth: false) {
                    QrImageDecoder.copyToPasteboard(hex)
                    copiedLabel = "Copied \(title) hex"
                }
            }
            Text(hex)
                .font(DesignTokens.Typography.monoData)
                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                .textSelection(.enabled)
        }
    }
}

struct CarrierSyncReceiptsView: View {
    @Bindable var session: AppSession
    @Binding var isWorking: Bool
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    @State private var hasLoaded = false

    var body: some View {
        let notifications = session.esimNotifications
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
                Text("Carrier install, enable, and delete receipts sync automatically in the background.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer(minLength: 8)
                CalmActionButton("Sync Now", role: .secondary, fullWidth: false) { Task { await flushNotifications() } }
                    .disabled(isWorking || (notifications?.isEmpty ?? true))
            }
            if let notifications {
                if notifications.isEmpty {
                    CalmEmptyStateRow(icon: "bell.slash", message: "All carrier receipts are synced.")
                } else {
                    ForEach(notifications) { item in
                        Divider()
                        VStack(alignment: .leading, spacing: 4) {
                            KeyValueRow("\(item.eventTag) · #\(item.seqNumber)", value: "\(item.profileManagementOperation.rawValue) · \(item.iccidMasked)", monospaced: true)
                            if let addr = item.notificationAddress, !addr.isEmpty {
                                KeyValueRow("Server", value: addr, monospaced: true)
                            }
                            if let attempts = item.attempts {
                                KeyValueRow("Attempts", value: String(attempts), style: .numeric)
                            }
                            if let lastErr = item.lastError, !lastErr.isEmpty {
                                Text("Last Error: \(lastErr)")
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                            }
                        }
                    }
                }
            } else {
                HStack(spacing: 8) {
                    if !hasLoaded { ProgressView().controlSize(.small) }
                    Text(hasLoaded ? "Unavailable. Collapse and reopen to retry." : "Loading carrier receipts…")
                        .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                .padding(.vertical, 4)
            }
        }
        .task { await loadNotifications() }
    }

    private func loadNotifications() async {
        defer { hasLoaded = true }
        do {
            session.esimNotifications = try await session.client.fetchEsimNotifications(forceRefresh: true).notifications
        } catch {
            if !(error is CancellationError) && (error as? URLError)?.code != .cancelled {
                errorMessage = Formatters.errorText(error)
            }
        }
    }

    private func flushNotifications() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.bumpCellularStateVersion()
            let res = try await session.client.flushEsimNotifications()
            statusBanner = "Flushed \(res.flushed), remaining \(res.remaining)"
            session.esimNotifications = try await session.client.fetchEsimNotifications(forceRefresh: true).notifications
        }
    }
}

struct EsimProfileRow: View {
    let profile: EsimProfile
    let isWorking: Bool
    let onCopyIccid: () -> Void
    let onEnable: () -> Void
    let onDisable: () -> Void
    let onRename: () -> Void
    let onDelete: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(profile.nickname ?? profile.serviceProviderName).font(DesignTokens.Typography.body.weight(.semibold))
                    HStack(spacing: 4) {
                        Text(profile.serviceProviderName).font(DesignTokens.Typography.label)
                        Text("· \(profile.iccidMasked)").font(DesignTokens.Typography.monoData)
                        Button(action: onCopyIccid) {
                            Image(systemName: "doc.on.doc")
                                .font(DesignTokens.Typography.label.weight(.semibold))
                                .foregroundStyle(DesignTokens.Colors.cobaltText)
                                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Copy ICCID for \(profile.serviceProviderName)")
                    }
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer()
                StatusPill(profile.state == .enabled ? "Enabled" : "Disabled", tone: profile.state == .enabled ? .good : .neutral)
            }
            HStack(spacing: DesignTokens.Spacing.sm) {
                if profile.state == .enabled {
                    CalmActionButton("Disable", role: .secondary, action: onDisable).disabled(isWorking)
                } else {
                    CalmActionButton("Enable", role: .primary, action: onEnable).disabled(isWorking)
                }
                CalmActionButton("Rename", role: .secondary, action: onRename).disabled(isWorking)
                Button(role: .destructive, action: onDelete) { Image(systemName: "trash") }
                    .buttonStyle(CalmActionButtonStyle(role: .destructive, fullWidth: false))
                    .disabled(isWorking || profile.state == .enabled)
                    .accessibilityLabel("Delete \(profile.serviceProviderName)")
            }
        }
    }
}
