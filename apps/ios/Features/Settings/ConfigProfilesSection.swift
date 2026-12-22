import SwiftUI
import UIKit

struct ConfigProfilesSection: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    private var response: ConfigProfilesResponse? {
        get { session.featureCache.configProfiles }
        nonmutating set { session.featureCache.configProfiles = newValue }
    }

    @State private var showSaveForm = false
    @State private var profileName = ""
    @State private var formError: String?
    @State private var isWorking = false
    @State private var confirmRestoreProfile: ConfigProfile?
    @State private var confirmDeleteProfile: ConfigProfile?
    @State private var exportedBackupSheet: ExportedBackupPayload?
    @State private var showImportSheet = false

    var body: some View {
        Group {
            if let response {
                profilesCard(response)
            } else {
                CalmLoadingCard(title: "Profiles & Backup")
            }
        }
        .calmRefreshTask(refreshTrigger: refreshTrigger, manualRefreshNonce: manualRefreshNonce) { force in
            await loadProfiles(forceRefresh: force)
        }
        .alert(
            "Restore \"\(confirmRestoreProfile?.name ?? "Profile")\"?",
            isPresented: Binding(
                get: { confirmRestoreProfile != nil },
                set: { if !$0 { confirmRestoreProfile = nil } }
            )
        ) {
            Button("Restore") {
                if let target = confirmRestoreProfile {
                    confirmRestoreProfile = nil
                    Task { await restoreProfile(target) }
                }
            }
            Button("Cancel", role: .cancel) { confirmRestoreProfile = nil }
        } message: {
            Text("Applies this profile's WAN, DNS, Adblock, power, battery, LCD, scheduler, and alert settings to the router. Passwords and VPN keys stay unchanged.")
        }
        .alert(
            "Delete Profile?",
            isPresented: Binding(
                get: { confirmDeleteProfile != nil },
                set: { if !$0 { confirmDeleteProfile = nil } }
            )
        ) {
            Button("Delete", role: .destructive) {
                if let target = confirmDeleteProfile {
                    confirmDeleteProfile = nil
                    Task { await deleteProfile(target) }
                }
            }
            Button("Cancel", role: .cancel) { confirmDeleteProfile = nil }
        } message: {
            Text("Remove saved profile \"\(confirmDeleteProfile?.name ?? "")\"? This cannot be undone.")
        }
        .sensoryFeedback(.warning, trigger: confirmRestoreProfile != nil || confirmDeleteProfile != nil)
        .sheet(item: $exportedBackupSheet) { payload in
            ConfigBackupExportSheet(payload: payload) { copiedMessage in
                statusBanner = copiedMessage
            }
            .presentationDetents([.medium, .large])
        }
        .sheet(isPresented: $showImportSheet) {
            ConfigBackupImportSheet(isWorking: isWorking) { doc, restoreSettings, importProfiles in
                await restoreBackup(doc, restoreSettings: restoreSettings, importProfiles: importProfiles)
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func profilesCard(_ response: ConfigProfilesResponse) -> some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Profiles & Backup").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Profiles & Backup",
                        text: "Save and restore router settings (WAN, DNS/Adblock, Power/Battery, Display, Quotas, Alerts, Scheduler). Passwords, VPN keys, and SIM/SMS data are never exported."
                    )
                }
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
            }

            HStack(spacing: DesignTokens.Spacing.xs) {
                CalmActionButton("Save", systemImage: "plus", role: .secondary) {
                    formError = nil
                    showSaveForm.toggle()
                }
                .disabled(isWorking)
                .accessibilityIdentifier("config.profiles.saveToggle")

                CalmActionButton("Export", systemImage: "square.and.arrow.up", role: .secondary) {
                    Task { await exportAllBackup() }
                }
                .disabled(isWorking)
                .accessibilityIdentifier("config.profiles.export")

                CalmActionButton("Import", systemImage: "square.and.arrow.down", role: .secondary) {
                    showImportSheet = true
                }
                .disabled(isWorking)
                .accessibilityIdentifier("config.profiles.import")
            }

            if showSaveForm {
                Divider()
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
                    CalmLabeledField(
                        "Profile Name",
                        placeholder: "Hotel Travel",
                        text: $profileName,
                        font: DesignTokens.Typography.body,
                        accessibilityLabel: "Configuration profile name"
                    )
                    if let formError {
                        Text(formError)
                            .font(DesignTokens.Typography.label.weight(.medium))
                            .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                    }
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        CalmActionButton("Cancel", role: .secondary) {
                            showSaveForm = false
                            formError = nil
                        }
                        .disabled(isWorking)

                        CalmActionButton("Save Profile", role: .primary) {
                            Task { await createProfile() }
                        }
                        .disabled(isWorking)
                        .accessibilityIdentifier("config.profiles.saveSubmit")
                    }
                }
            }

            if let lastRestoredAt = response.lastRestoredAt {
                Text("Last restored \(lastRestoredAt.formatted(date: .abbreviated, time: .shortened))")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            if response.profiles.isEmpty {
                Divider()
                CalmEmptyStateRow(
                    icon: "archivebox",
                    message: "No saved profiles yet. Save your current setup or import a backup JSON."
                )
            } else {
                ForEach(response.profiles) { profile in
                    Divider()
                    profileRow(profile, isLastRestored: response.activeProfileId == profile.id)
                }
            }
        }
        .accessibilityIdentifier("config.profiles.card")
    }

    private func profileRow(_ profile: ConfigProfile, isLastRestored: Bool) -> some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
            HStack(alignment: .center, spacing: DesignTokens.Spacing.xs) {
                Text(profile.name)
                    .font(DesignTokens.Typography.body.weight(.semibold))
                    .lineLimit(1)
                if isLastRestored {
                    StatusPill("Last Restored", tone: .good, showDot: false)
                }
                Spacer(minLength: 4)
            }

            Text(profile.snapshot.summaryLine)
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: DesignTokens.Spacing.xs) {
                CalmActionButton(
                    "Restore",
                    systemImage: "arrow.counterclockwise",
                    role: isLastRestored ? .secondary : .primary,
                    fullWidth: false
                ) {
                    confirmRestoreProfile = profile
                }
                .disabled(isWorking)
                .accessibilityIdentifier("config.profile.restore.\(profile.id)")

                Button {
                    exportSingleProfile(profile)
                } label: {
                    Image(systemName: "square.and.arrow.up")
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .background(DesignTokens.Colors.secondarySurface, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
                                .strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                        )
                }
                .buttonStyle(CalmPressButtonStyle())
                .disabled(isWorking)
                .accessibilityLabel("Export profile \(profile.name)")

                Button(role: .destructive) {
                    confirmDeleteProfile = profile
                } label: {
                    Image(systemName: "trash")
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .background(DesignTokens.Colors.crimsonSoft, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
                                .strokeBorder(DesignTokens.Colors.crimsonDanger.opacity(0.25), lineWidth: 1)
                        )
                }
                .buttonStyle(CalmPressButtonStyle())
                .disabled(isWorking)
                .accessibilityLabel("Delete profile \(profile.name)")
                .accessibilityIdentifier("config.profile.delete.\(profile.id)")

                Spacer(minLength: 0)
            }
        }
    }

    private func loadProfiles(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            response = try await session.client.fetchConfigProfiles(forceRefresh: forceRefresh)
        }
    }

    private func createProfile() async {
        let trimmed = profileName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            formError = "Enter a name for this profile."
            return
        }
        guard trimmed.count <= 48 else {
            formError = "Profile name must be 48 characters or fewer."
            return
        }
        formError = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let created = try await session.client.createConfigProfile(CreateConfigProfileRequest(name: trimmed))
            response = try await session.client.fetchConfigProfiles(forceRefresh: true)
            profileName = ""
            showSaveForm = false
            statusBanner = "Saved profile \"\(created.name)\"."
        }
    }

    private func restoreProfile(_ profile: ConfigProfile) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.restoreConfigProfile(id: profile.id)
            response = res.state
            let count = res.appliedSections.count
            statusBanner = count > 0
                ? "Restored \"\(profile.name)\" (\(count) section\(count == 1 ? "" : "s") applied)."
                : "Restored \"\(profile.name)\"."
            await session.refreshStatus(forceRefresh: true)
        }
    }

    private func deleteProfile(_ profile: ConfigProfile) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            response = try await session.client.deleteConfigProfile(id: profile.id)
            statusBanner = "Deleted profile \"\(profile.name)\"."
        }
    }

    private func exportAllBackup() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let doc = try await session.client.exportConfigBackup()
            let json = try doc.prettyPrintedJSON()
            exportedBackupSheet = ExportedBackupPayload(
                title: "Router Configuration Backup",
                subtitle: "\(doc.deviceName) · \(doc.profiles.count) saved profile\(doc.profiles.count == 1 ? "" : "s")",
                json: json
            )
        }
    }

    private func exportSingleProfile(_ profile: ConfigProfile) {
        let fallbackName = session.status.deviceName.isEmpty ? "LA7-5G" : session.status.deviceName
        let doc = ConfigBackupDocument(
            schemaVersion: 1,
            exportedAt: Date(),
            deviceName: profile.snapshot.deviceName ?? fallbackName,
            snapshot: profile.snapshot,
            profiles: [profile]
        )
        do {
            let json = try doc.prettyPrintedJSON()
            exportedBackupSheet = ExportedBackupPayload(
                title: "Profile: \(profile.name)",
                subtitle: profile.snapshot.summaryLine,
                json: json
            )
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }

    private func restoreBackup(
        _ doc: ConfigBackupDocument,
        restoreSettings: Bool,
        importProfiles: Bool
    ) async -> String? {
        var failure: String?
        await performAction(busy: { isWorking = $0 }, onError: { failure = $0 }) {
            let res = try await session.client.restoreConfigBackup(
                RestoreConfigBackupRequest(
                    backup: doc,
                    restoreSettings: restoreSettings,
                    importProfiles: importProfiles
                )
            )
            response = res.state
            var parts: [String] = []
            if !res.appliedSections.isEmpty {
                parts.append("\(res.appliedSections.count) settings section\(res.appliedSections.count == 1 ? "" : "s")")
            }
            if res.importedProfiles > 0 {
                parts.append("\(res.importedProfiles) profile\(res.importedProfiles == 1 ? "" : "s")")
            }
            statusBanner = parts.isEmpty ? "Backup processed." : "Restored \(parts.joined(separator: " and "))."
            if restoreSettings {
                await session.refreshStatus(forceRefresh: true)
            }
        }
        return failure
    }
}

private struct ExportedBackupPayload: Identifiable {
    let id = UUID()
    let title: String
    let subtitle: String
    let json: String
}

private struct ConfigBackupExportSheet: View {
    @Environment(\.dismiss) private var dismiss
    let payload: ExportedBackupPayload
    let onCopied: (String) -> Void

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
                Text(payload.subtitle)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Text("Passwords, VPN keys, and SIM/SMS data are excluded from backups.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)

                ScrollView {
                    Text(payload.json)
                        .font(DesignTokens.Typography.monoData)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(DesignTokens.Spacing.sm)
                }
                .background(DesignTokens.Colors.porcelainGround, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
                        .strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                )

                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmActionButton("Copy JSON", systemImage: "doc.on.doc", role: .primary) {
                        UIPasteboard.general.string = payload.json
                        onCopied("Copied configuration backup JSON to clipboard.")
                        dismiss()
                    }
                    ShareLink(item: payload.json) {
                        CalmButtonLabel("Share", systemImage: "square.and.arrow.up", role: .secondary)
                    }
                    .buttonStyle(CalmPressButtonStyle())
                }
            }
            .padding(DesignTokens.Spacing.md)
            .navigationTitle(payload.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
            }
        }
    }
}

private struct ConfigBackupImportSheet: View {
    @Environment(\.dismiss) private var dismiss
    let isWorking: Bool
    let onRestore: (ConfigBackupDocument, Bool, Bool) async -> String?

    @State private var rawJson = ""
    @State private var parsedDoc: ConfigBackupDocument?
    @State private var localError: String?
    @State private var confirmFullRestore = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.md) {
                    if let localError {
                        ErrorBanner(localError) { self.localError = nil }
                    }

                    Text("Paste a secret-free OpenLinklan backup JSON exported from the web console or iOS app.")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)

                    HStack(spacing: DesignTokens.Spacing.sm) {
                        CalmActionButton("Paste from Clipboard", systemImage: "doc.on.clipboard", role: .secondary) {
                            if let clip = UIPasteboard.general.string, !clip.isEmpty {
                                rawJson = clip
                                validateInput()
                            } else {
                                localError = "Clipboard does not contain text."
                            }
                        }
                        CalmActionButton("Validate JSON", systemImage: "checkmark.circle", role: .secondary) {
                            validateInput()
                        }
                        .disabled(rawJson.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }

                    TextEditor(text: $rawJson)
                        .font(DesignTokens.Typography.monoData)
                        .scrollContentBackground(.hidden)
                        .frame(minHeight: 160)
                        .padding(8)
                        .background(DesignTokens.Colors.porcelainGround, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
                                .strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                        )
                        .onChange(of: rawJson) { _, _ in
                            parsedDoc = nil
                        }

                    if let doc = parsedDoc {
                        CalmCard {
                            Text("Backup Ready: \(doc.deviceName)")
                                .font(DesignTokens.Typography.body.weight(.semibold))
                            Text(doc.snapshot.summaryLine)
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            if !doc.profiles.isEmpty {
                                Text("\(doc.profiles.count) saved profile\(doc.profiles.count == 1 ? "" : "s") included")
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.cobaltText)
                            }
                            CalmActionButton("Restore Settings & Profiles", role: .primary) {
                                confirmFullRestore = true
                            }
                            .disabled(isWorking)

                            if !doc.profiles.isEmpty {
                                CalmActionButton("Import Profiles Only", role: .secondary) {
                                    Task {
                                        if let err = await onRestore(doc, false, true) {
                                            localError = err
                                        } else {
                                            dismiss()
                                        }
                                    }
                                }
                                .disabled(isWorking)
                            }
                        }
                    }
                }
                .padding(DesignTokens.Spacing.md)
            }
            .navigationTitle("Import Backup JSON")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            }
            .alert("Restore Backup Settings?", isPresented: $confirmFullRestore) {
                Button("Restore Settings") {
                    guard let doc = parsedDoc else { return }
                    Task {
                        if let err = await onRestore(doc, true, true) {
                            localError = err
                        } else {
                            dismiss()
                        }
                    }
                }
                Button("Cancel", role: .cancel) {}
            } message: {
                let count = parsedDoc?.profiles.count ?? 0
                Text("Apply settings from \"\(parsedDoc?.deviceName ?? "Router")\" and import \(count) saved profile\(count == 1 ? "" : "s")? Passwords and VPN keys stay unchanged.")
            }
        }
    }

    private func validateInput() {
        switch ConfigBackupDocument.parse(jsonString: rawJson) {
        case .success(let doc):
            localError = nil
            parsedDoc = doc
        case .failure(let err):
            parsedDoc = nil
            localError = err.errorDescription
        }
    }
}
