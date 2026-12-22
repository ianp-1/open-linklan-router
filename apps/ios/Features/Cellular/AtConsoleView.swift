import SwiftUI

struct AtConsoleView: View {
    @Bindable var session: AppSession

    @State private var commandText = "AT+E5GOPT?"
    @State private var history: [AtCommandResponse] = []
    @State private var showDenylistConfirm = false
    @State private var errorMessage: String?
    @State private var isSending = false

    private let presets = ["AT+ECSQ", "AT+E5GOPT?", "AT+EPBSEH?", "AT+COPS?"]

    var body: some View {
        CalmScreenScroll(errorMessage: errorMessage, onDismissError: { errorMessage = nil }, dismissKeyboard: true) {
            CalmCard {
                HStack {
                    HStack(spacing: 4) {
                        Text("rild-atci AT Console").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About AT Console",
                            text: "Commands run directly against /dev/socket/rild-atci with NVRAM/IMEI denylist enforcement."
                        )
                    }
                    Spacer()
                    if isSending { ProgressView().controlSize(.small) }
                }

                HStack(spacing: DesignTokens.Spacing.sm) {
                    TextField("AT+E5GOPT?", text: $commandText)
                        .textInputAutocapitalization(.characters)
                        .autocorrectionDisabled()
                        .font(DesignTokens.Typography.codeMono)
                        .calmInputStyle()
                        .accessibilityLabel("AT command")
                        .accessibilityIdentifier("at.command.input")

                    CalmActionButton("Send", role: .primary, fullWidth: false) {
                        if AtCommandGuard.isDenylisted(commandText) { showDenylistConfirm = true }
                        else { Task { await dispatchCommand() } }
                    }
                    .disabled(isSending || commandText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: DesignTokens.Spacing.xs) {
                        ForEach(presets, id: \.self) { preset in
                            Button(preset) { commandText = preset }
                                .buttonStyle(CalmActionButtonStyle(role: .secondary, fullWidth: false))
                                .font(DesignTokens.Typography.codeMono)
                                .accessibilityLabel("Preset command \(preset)")
                        }
                    }
                }
            }

            if history.isEmpty {
                CalmCard {
                    CalmEmptyStateRow(icon: "terminal", message: "Run a read-only or diagnostic AT command to view responses.")
                }
            } else {
                ForEach(Array(history.enumerated()), id: \.offset) { _, entry in
                    CalmCard {
                        HStack {
                            Text(entry.command).font(DesignTokens.Typography.codeMono).foregroundStyle(DesignTokens.Colors.inkPrimary)
                            Spacer()
                            StatusPill(
                                entry.blockedByDenylist ? "Blocked" : (entry.ok ? "OK · \(entry.durationMs)ms" : "CME \(entry.cmeError ?? 0)"),
                                tone: entry.blockedByDenylist || !entry.ok ? .bad : .good,
                                showDot: false
                            )
                        }
                        Text(entry.response).font(DesignTokens.Typography.codeMono).foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                }
            }
        }
        .alert("Command Blocked by Safety Policy", isPresented: $showDenylistConfirm) {
            Button("OK", role: .cancel) {}
        } message: {
            let device = session.status.deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
            Text("NVRAM/IMEI/Wi-Fi PA/USB host-mode writes are blocked on \(device.isEmpty ? "this router" : device) to prevent hardware corruption.")
        }
    }

    private func dispatchCommand() async {
        errorMessage = nil
        await performAction(busy: { isSending = $0 }, onError: { errorMessage = $0 }) {
            history.insert(try await session.client.sendAtCommand(commandText), at: 0)
        }
    }
}
