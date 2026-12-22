import SwiftUI

struct GeneralPowerView: View {
    @Bindable var session: AppSession

    private var bundle: DiagnosticsBundle? {
        get { session.featureCache.diagnosticsBundle }
        nonmutating set { session.featureCache.diagnosticsBundle = newValue }
    }
    @State private var deviceName = ""
    @State private var confirmModemReset = false
    @State private var confirmReboot = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false
    @State private var refreshNonce = 0

    private var routerDisplayLabel: String {
        let trimmed = deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { return trimmed }
        if let model = bundle?.routerModel, !model.isEmpty { return model }
        return "Router"
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: {
                refreshNonce += 1
                Task { await loadHealth() }
            },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: {
                refreshNonce += 1
                await loadHealth()
            },
            dismissKeyboard: true
        ) {
            CalmCard {
                HStack {
                    Text("Device Identity").font(DesignTokens.Typography.sectionHeading)
                    Spacer()
                    if isWorking { ProgressView().controlSize(.small) }
                }
                CalmLabeledField(
                    "Router Device Name",
                    placeholder: bundle.flatMap { $0.routerModel.isEmpty ? nil : $0.routerModel } ?? "Router name",
                    text: $deviceName,
                    font: DesignTokens.Typography.body,
                    accessibilityLabel: "Router device name"
                )
                CalmActionButton("Save Device Name", role: .secondary) {
                    Task { await saveDeviceName() }
                }
                .disabled(isWorking || deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("general.device.save")
            }

            ConfigProfilesSection(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: refreshNonce
            )

            if let bundle {
                CalmCard {
                    HStack {
                        Text("Agent Health").font(DesignTokens.Typography.sectionHeading)
                        Spacer()
                        StatusPill(bundle.health.status.rawValue.uppercased(), tone: bundle.health.status == .ok ? .good : .warn)
                    }
                    KeyValueRow("Model / Slot", value: "\(bundle.routerModel) · Slot \(bundle.activeSlot.uppercased())", style: .monospaced)
                    KeyValueRow("RSS / Open FDs", value: "\(Formatters.bytes(Int64(bundle.health.rssBytes))) / \(bundle.health.fdCount)", style: .numeric)
                    KeyValueRow("rild-atci Connected", value: bundle.health.rildConnected ? "Yes" : "No")
                    if let panic = bundle.lastPanicSummary, !panic.isEmpty {
                        KeyValueRow("Last Panic (last_panic.txt)", value: panic, style: .monospaced)
                    }
                    if let rollback = bundle.lastRollbackReason, !rollback.isEmpty {
                        KeyValueRow("Last Rollback Reason", value: rollback, style: .monospaced)
                    }
                }
            } else {
                CalmLoadingCard(title: "Agent Health")
            }

            CalmCard {
                Text("Hardware Power Actions").font(DesignTokens.Typography.sectionHeading)
                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmActionButton("Modem Reset", role: .destructive) { confirmModemReset = true }
                        .disabled(isWorking)
                        .accessibilityIdentifier("general.power.modemReset")
                    CalmActionButton("Reboot Router", role: .destructiveProminent) { confirmReboot = true }
                        .disabled(isWorking)
                        .accessibilityIdentifier("general.power.reboot")
                }
            }
        }
        .navigationTitle("General & Power")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: session.reloadGeneration) {
            deviceName = session.status.deviceName
            await loadHealth()
        }
        .alert("Reset Cellular Modem?", isPresented: $confirmModemReset) {
            Button("Modem Reset", role: .destructive) { Task { await triggerAction { try await session.client.resetModem() } } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Cycles modem RF stack (AT+CFUN=0 -> 1) without rebooting Android or dropping Wi-Fi SoftAP.")
        }
        .alert("Reboot \(routerDisplayLabel)?", isPresented: $confirmReboot) {
            Button("Reboot", role: .destructive) { Task { await triggerAction { try await session.client.rebootRouter() } } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Schedules a full router reboot; Wi-Fi and cellular links will drop briefly.")
        }
        .sensoryFeedback(.warning, trigger: confirmModemReset || confirmReboot)
    }

    private func loadHealth() async {
        await performAction(onError: { errorMessage = $0 }) {
            bundle = try await session.client.fetchDiagnosticsBundle()
        }
    }

    private func saveDeviceName() async {
        let trimmed = deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.updateDeviceName(trimmed)
            deviceName = res.deviceName
            session.status.deviceName = res.deviceName
            statusBanner = "Device renamed to \(res.deviceName)"
        }
    }

    private func triggerAction(_ op: () async throws -> ActionAcceptedResponse) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            statusBanner = try await op().message
        }
    }
}
