import SwiftUI
import UniformTypeIdentifiers

struct WireGuardImportConfSheet: View {
    @Environment(\.dismiss) private var dismiss
    let onImport: (WireGuardImportConfRequest) async throws -> Void

    @State private var name = ""
    @State private var confText = ""
    @State private var activate = true
    @State private var showFileImporter = false
    @State private var errorMessage: String?
    @State private var isImporting = false

    private var canSubmit: Bool {
        !confText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isImporting
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.md) {
                    if let errorMessage {
                        ErrorBanner(errorMessage) { self.errorMessage = nil }
                    }

                    CalmCard {
                        HStack(spacing: 4) {
                            Text("Import WireGuard .conf")
                                .font(DesignTokens.Typography.sectionHeading)
                            CalmInfoHint(
                                "About Config Import",
                                text: "Paste a standard WireGuard configuration or load a .conf file. Private keys are sent write-only and never echoed back."
                            )
                        }

                        CalmLabeledField(
                            "Profile Name (Optional)",
                            placeholder: "e.g. Tokyo Travel",
                            text: $name,
                            font: DesignTokens.Typography.body
                        )

                        CalmActionButton("Choose .conf File", systemImage: "doc.badge.plus", role: .secondary) {
                            showFileImporter = true
                        }
                        .accessibilityIdentifier("wireguard.import.pickFile")

                        VStack(alignment: .leading, spacing: 4) {
                            Text("WireGuard Configuration")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            TextEditor(text: $confText)
                                .font(DesignTokens.Typography.codeMono)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                                .frame(minHeight: 180)
                                .padding(8)
                                .background(DesignTokens.Colors.porcelainGround)
                                .overlay(
                                    RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
                                        .strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous))
                                .accessibilityIdentifier("wireguard.import.editor")
                        }

                        Toggle("Activate Profile Immediately", isOn: $activate)
                            .calmToggle()

                        CalmActionButton(isImporting ? "Importing..." : "Import Profile", systemImage: "square.and.arrow.down", role: .primary) {
                            Task { await submit() }
                        }
                        .disabled(!canSubmit)
                        .accessibilityIdentifier("wireguard.import.submit")
                    }
                }
                .padding(DesignTokens.Spacing.md)
            }
            .background(DesignTokens.Colors.porcelainGround)
            .navigationTitle("Import .conf")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .fileImporter(
                isPresented: $showFileImporter,
                allowedContentTypes: [.plainText, .data],
                allowsMultipleSelection: false
            ) { result in
                switch result {
                case .success(let urls):
                    guard let url = urls.first else { return }
                    let scoped = url.startAccessingSecurityScopedResource()
                    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                    do {
                        confText = try String(contentsOf: url, encoding: .utf8)
                        if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            name = url.deletingPathExtension().lastPathComponent
                        }
                        errorMessage = nil
                    } catch {
                        errorMessage = "Could not read file: \(error.localizedDescription)"
                    }
                case .failure(let error):
                    errorMessage = error.localizedDescription
                }
            }
            .onDisappear { confText = "" }
        }
    }

    private func submit() async {
        let trimmedConf = confText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedConf.isEmpty else { return }
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let req = WireGuardImportConfRequest(
            name: trimmedName.isEmpty ? nil : trimmedName,
            conf: trimmedConf,
            activate: activate
        )
        isImporting = true
        defer { isImporting = false }
        do {
            try await onImport(req)
            confText = ""
            dismiss()
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }
}
