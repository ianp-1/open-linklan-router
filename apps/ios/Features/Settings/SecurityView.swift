import SwiftUI

struct SecurityView: View {
    @Bindable var session: AppSession

    @State private var currentPassword = ""
    @State private var newPassword = ""
    @State private var confirmNewPassword = ""
    @State private var tokens: [AuthTokenSummary] = []
    @State private var newTokenLabel = ""
    @State private var mintedToken: AuthTokenCreatedResponse?
    @State private var tokenToRevoke: AuthTokenSummary?
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadTokens() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadTokens() },
            dismissKeyboard: true
        ) {
            CalmCard {
                HStack {
                    Text("Change Admin Password").font(DesignTokens.Typography.sectionHeading)
                    Spacer()
                    if isWorking { ProgressView().controlSize(.small) }
                }
                SecureField("Current password", text: $currentPassword)
                    .textContentType(.password)
                    .calmInputStyle()
                SecureField("New password (8+ chars)", text: $newPassword)
                    .textContentType(.newPassword)
                    .calmInputStyle()
                SecureField("Confirm new password", text: $confirmNewPassword)
                    .textContentType(.newPassword)
                    .calmInputStyle()
                CalmActionButton("Update Password", role: .primary) {
                    Task { await submitPasswordChange() }
                }
                .disabled(
                    isWorking
                        || currentPassword.isEmpty
                        || newPassword.count < 8
                        || newPassword != confirmNewPassword
                )
                .accessibilityIdentifier("security.password.save")
            }

            CalmCard {
                HStack {
                    Text("Bearer Tokens").font(DesignTokens.Typography.sectionHeading)
                    Spacer()
                    Button("Refresh") { Task { await loadTokens() } }
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.cobaltText)
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                        .disabled(isWorking)
                }

                HStack(spacing: DesignTokens.Spacing.sm) {
                    TextField("New token label", text: $newTokenLabel)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .calmInputStyle()
                        .accessibilityLabel("New token label")
                    CalmActionButton("Mint", role: .primary, fullWidth: false) {
                        Task { await mintToken() }
                    }
                    .disabled(isWorking || newTokenLabel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityIdentifier("security.tokens.mint")
                }

                if let created = mintedToken {
                    Divider()
                    VStack(alignment: .leading, spacing: 6) {
                        StatusPill("New token ready: \(created.label)", tone: .good)
                        Text(created.token)
                            .font(DesignTokens.Typography.codeMono)
                            .textSelection(.enabled)
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            CalmActionButton("Copy Token", systemImage: "doc.on.doc", role: .secondary, fullWidth: false) {
                                QrImageDecoder.copyToPasteboard(created.token)
                                statusBanner = "Copied token \(created.label)"
                            }
                            CalmActionButton("Copy Pair URI", systemImage: "qrcode", role: .secondary, fullWidth: false) {
                                QrImageDecoder.copyToPasteboard(created.qrPayload)
                                statusBanner = "Copied pairing URI"
                            }
                            Button("Dismiss") { mintedToken = nil }
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                                .contentShape(Rectangle())
                        }
                    }
                    .padding(.vertical, 4)
                }

                if tokens.isEmpty {
                    CalmEmptyStateRow(icon: "key", message: "No bearer tokens found.")
                } else {
                    ForEach(tokens) { tok in
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(tok.label).font(DesignTokens.Typography.body.weight(.medium))
                                Text("\(tok.tokenPrefix)... · created \(tok.createdAt.formatted(date: .abbreviated, time: .omitted))")
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            Button(role: .destructive) {
                                tokenToRevoke = tok
                            } label: {
                                Image(systemName: "trash")
                                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                                    .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(isWorking)
                            .accessibilityLabel("Revoke token \(tok.label)")
                        }
                    }
                }
            }
        }
        .navigationTitle("Admin Password")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: session.reloadGeneration) { await loadTokens() }
        .alert("Revoke Bearer Token?", isPresented: Binding(get: { tokenToRevoke != nil }, set: { if !$0 { tokenToRevoke = nil } })) {
            Button("Revoke", role: .destructive) {
                if let tok = tokenToRevoke {
                    tokenToRevoke = nil
                    Task { await revokeToken(tok) }
                }
            }
            Button("Cancel", role: .cancel) { tokenToRevoke = nil }
        } message: {
            Text("Devices using \"\(tokenToRevoke?.label ?? "")\" will immediately lose API access.")
        }
    }

    private func loadTokens() async {
        if let list = try? await session.client.listAuthTokens() {
            tokens = list.tokens
        }
    }

    private func mintToken() async {
        let label = newTokenLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let created = try await session.client.createToken(label: label, expiresInDays: 365, saveToKeychain: false)
            mintedToken = created
            newTokenLabel = ""
            await loadTokens()
            statusBanner = "Minted bearer token \"\(created.label)\""
        }
    }

    private func revokeToken(_ tok: AuthTokenSummary) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.deleteAuthToken(id: tok.id)
            tokens.removeAll { $0.id == tok.id }
            statusBanner = "Revoked token \"\(tok.label)\""
        }
    }

    private func submitPasswordChange() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.changePassword(currentPassword: currentPassword, newPassword: newPassword)
            currentPassword = ""
            newPassword = ""
            confirmNewPassword = ""
            statusBanner = "Admin password updated"
        }
    }
}
