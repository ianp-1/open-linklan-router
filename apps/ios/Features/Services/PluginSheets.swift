import SwiftUI

struct PluginConfigSheet: View {
    @Environment(\.dismiss) private var dismiss
    let plugin: PluginDetail
    let session: AppSession
    let onSaved: (String) -> Void

    @State private var configView: PluginConfigView?
    @State private var stringDrafts: [String: String] = [:]
    @State private var secretDrafts: [String: String] = [:]
    @State private var clearSecrets: Set<String> = []
    @State private var boolDrafts: [String: Bool] = [:]
    @State private var isLoading = true
    @State private var isSaving = false
    @State private var errorMessage: String?

    var body: some View {
        NavigationStack {
            Form {
                if let errorMessage {
                    Section { Text(errorMessage).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.crimsonDanger) }
                }
                if isLoading {
                    HStack { Spacer(); ProgressView("Loading configuration..."); Spacer() }
                } else if let configView, configView.entries.isEmpty {
                    Text("This plugin does not declare any configurable fields.").font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
                } else if let configView {
                    ForEach(configView.entries) { entry in
                        Section {
                            fieldControl(entry)
                            if !entry.description.isEmpty {
                                Text(entry.description).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        } header: { Text(entry.required ? "\(entry.label) *" : entry.label) }
                    }
                }
            }
            .navigationTitle("\(plugin.manifest.name) Config")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { secretDrafts.removeAll(); dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { Task { await saveConfig() } }
                        .disabled(isLoading || isSaving || configView == nil)
                        .accessibilityIdentifier("plugins.config.save")
                }
            }
            .task { await loadConfig() }
            .onDisappear { secretDrafts.removeAll() }
        }
    }

    @ViewBuilder
    private func fieldControl(_ entry: PluginConfigEntry) -> some View {
        switch entry.fieldType {
        case .integer:
            TextField("Integer value", text: stringBinding(for: entry.key))
                .keyboardType(.numbersAndPunctuation).textInputAutocapitalization(.never).autocorrectionDisabled().font(DesignTokens.Typography.monoData)
        case .boolean:
            Toggle(entry.label, isOn: boolBinding(for: entry.key)).tint(DesignTokens.Colors.switchOn)
        case .select:
            Picker(entry.label, selection: stringBinding(for: entry.key)) {
                if !entry.required { Text("Unset").tag("") }
                ForEach(entry.options, id: \.self) { option in Text(option).tag(option) }
            }
        case .secret:
            let willClear = clearSecrets.contains(entry.key)
            SecureField(willClear ? "Will clear on save" : (entry.isSet ? "Saved (leave blank to keep)" : "Enter secret value"), text: secretBinding(for: entry.key))
                .textInputAutocapitalization(.never).autocorrectionDisabled().font(DesignTokens.Typography.monoData)
            if entry.isSet && !entry.required {
                Button(willClear ? "Undo Clear" : "Clear Stored Secret", role: willClear ? nil : .destructive) {
                    if willClear { clearSecrets.remove(entry.key) } else { clearSecrets.insert(entry.key); secretDrafts[entry.key] = "" }
                }
                .font(DesignTokens.Typography.label)
                .accessibilityIdentifier("plugins.config.clear.\(entry.key)")
            }
        default:
            TextField(entry.label, text: stringBinding(for: entry.key))
                .textInputAutocapitalization(.never).autocorrectionDisabled().font(DesignTokens.Typography.monoData)
        }
    }

    private func stringBinding(for key: String) -> Binding<String> {
        Binding(get: { stringDrafts[key] ?? "" }, set: { stringDrafts[key] = $0 })
    }

    private func boolBinding(for key: String) -> Binding<Bool> {
        Binding(get: { boolDrafts[key] ?? false }, set: { boolDrafts[key] = $0 })
    }

    private func secretBinding(for key: String) -> Binding<String> {
        Binding(
            get: { secretDrafts[key] ?? "" },
            set: { next in
                secretDrafts[key] = next
                if !next.isEmpty { clearSecrets.remove(key) }
            }
        )
    }

    private func loadConfig() async {
        isLoading = true
        defer { isLoading = false }
        do {
            let view = try await session.client.fetchPluginConfig(id: plugin.manifest.id)
            configView = view
            stringDrafts = [:]
            secretDrafts = [:]
            clearSecrets = []
            boolDrafts = [:]
            for entry in view.entries {
                switch entry.fieldType {
                case .boolean:
                    if case .bool(let b) = entry.value { boolDrafts[entry.key] = b }
                case .integer:
                    if case .number(let n) = entry.value, n.isFinite {
                        stringDrafts[entry.key] = n.rounded() == n ? String(Int64(n)) : String(n)
                    }
                case .secret:
                    secretDrafts[entry.key] = ""
                case .select:
                    if case .string(let s) = entry.value, !s.isEmpty {
                        stringDrafts[entry.key] = s
                    } else if entry.required, let first = entry.options.first {
                        stringDrafts[entry.key] = first
                    }
                default:
                    if case .string(let s) = entry.value { stringDrafts[entry.key] = s }
                }
            }
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }

    private func saveConfig() async {
        guard let configView else { return }
        var payload: [String: JsonValue] = [:]
        for entry in configView.entries {
            switch entry.fieldType {
            case .boolean:
                payload[entry.key] = .bool(boolDrafts[entry.key] ?? false)
            case .secret:
                if clearSecrets.contains(entry.key) {
                    payload[entry.key] = .null
                } else if let typed = secretDrafts[entry.key], !typed.isEmpty {
                    payload[entry.key] = .string(typed)
                }
            case .integer:
                let raw = (stringDrafts[entry.key] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                if raw.isEmpty {
                    if entry.required {
                        errorMessage = "\(entry.label) is required."
                        return
                    }
                    if entry.isSet { payload[entry.key] = .null }
                } else if let intVal = Int64(raw) {
                    payload[entry.key] = .number(Double(intVal))
                } else {
                    errorMessage = "\(entry.label) must be a whole number."
                    return
                }
            default:
                let raw = stringDrafts[entry.key] ?? ""
                if raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    if entry.required {
                        errorMessage = "\(entry.label) is required."
                        return
                    }
                    if entry.isSet { payload[entry.key] = .null }
                } else {
                    payload[entry.key] = .string(raw)
                }
            }
        }

        errorMessage = nil
        isSaving = true
        defer { isSaving = false }
        do {
            _ = try await session.client.updatePluginConfig(id: plugin.manifest.id, values: payload)
            secretDrafts.removeAll()
            onSaved("Saved configuration for \(plugin.manifest.name).")
            dismiss()
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }
}

struct PluginLogsSheet: View {
    @Environment(\.dismiss) private var dismiss
    let plugin: PluginDetail
    let session: AppSession

    @State private var lines: [String] = []
    @State private var isLoading = true
    @State private var copied = false
    @State private var errorMessage: String?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
                    if let errorMessage {
                        ErrorBanner(errorMessage, onRetry: { Task { await loadLogs() } })
                    }
                    if isLoading {
                        HStack { Spacer(); ProgressView("Loading logs..."); Spacer() }.padding(.vertical, DesignTokens.Spacing.lg)
                    } else if lines.isEmpty {
                        CalmEmptyStateRow(icon: "doc.text", message: "No log output captured yet.")
                    } else {
                        Text(lines.joined(separator: "\n"))
                            .font(DesignTokens.Typography.codeMono)
                            .foregroundStyle(DesignTokens.Colors.inkPrimary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                            .padding(DesignTokens.Spacing.sm)
                            .background(DesignTokens.Colors.porcelainGround)
                            .clipShape(RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous))
                    }
                }
                .padding(DesignTokens.Spacing.md)
            }
            .navigationTitle("\(plugin.manifest.name) Logs")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
                ToolbarItemGroup(placement: .primaryAction) {
                    Button { Task { await loadLogs() } } label: { Image(systemName: "arrow.clockwise") }
                        .accessibilityLabel("Refresh logs")
                    Button { QrImageDecoder.copyToPasteboard(lines.joined(separator: "\n")); copied = true } label: {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                    }
                    .disabled(lines.isEmpty)
                    .accessibilityLabel("Copy logs")
                }
            }
            .task { await loadLogs() }
        }
    }

    private func loadLogs() async {
        isLoading = true
        copied = false
        errorMessage = nil
        defer { isLoading = false }
        do {
            lines = try await session.client.fetchPluginLogs(id: plugin.manifest.id).lines
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }
}

struct PluginInstallSheet: View {
    @Environment(\.dismiss) private var dismiss
    let isWorking: Bool
    let onInstall: (String) async -> String?

    @State private var manifestToml = ""
    @State private var errorMessage: String?

    private static let sampleManifest = """
    id = "local-notes"
    name = "Local Notes"
    version = "0.1.0"
    description = "Example loopback sidecar plugin."
    binary = "bin/local-notes"
    capabilities = ["background"]
    max_rss_mb = 32
    autostart = false
    """

    private var canSubmit: Bool {
        !manifestToml.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isWorking
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
                    if let errorMessage {
                        ErrorBanner(errorMessage, onDismiss: { self.errorMessage = nil })
                    }
                    HStack(spacing: 4) {
                        Text("Manifest (TOML)").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                        CalmInfoHint(
                            "About Plugin Manifests",
                            text: "Binaries must reside under the router's /data plugin directory."
                        )
                    }
                    TextEditor(text: $manifestToml)
                        .font(DesignTokens.Typography.codeMono)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 220)
                        .padding(DesignTokens.Spacing.xs)
                        .background(DesignTokens.Colors.porcelainGround)
                        .overlay(
                            RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
                                .strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous))
                        .accessibilityLabel("Plugin TOML manifest")
                    CalmActionButton("Insert Example Manifest", role: .secondary) { manifestToml = Self.sampleManifest }
                        .disabled(isWorking)
                }
                .padding(DesignTokens.Spacing.md)
            }
            .navigationTitle("Install Plugin Manifest")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Install") {
                        Task {
                            errorMessage = nil
                            if let err = await onInstall(manifestToml) { errorMessage = err } else { dismiss() }
                        }
                    }
                    .disabled(!canSubmit)
                    .accessibilityIdentifier("plugins.install.submit")
                }
            }
        }
    }
}
