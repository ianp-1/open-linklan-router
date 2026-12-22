import SwiftUI

struct LcdSettingsView: View {
    @Bindable var session: AppSession

    @State private var otpOverlayEnabled = false
    @State private var stealth = false
    @State private var savedStealth = false
    @State private var brightness = 0.0
    @State private var screenTimeoutS = 30.0
    @State private var didHydrateDraft = false
    @State private var confirmStealth = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isSaving = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadLcd() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadLcd() }
        ) {
            CalmCard {
                HStack {
                    HStack(spacing: 4) {
                        Text("Front Screen").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint("About Front Screen", text: "Controls the small display built into the router hardware.")
                    }
                    Spacer()
                    if isSaving { ProgressView().controlSize(.small) }
                }
                CalmHintToggleRow("SMS OTP Overlay (15s)", hint: "Briefly flashes incoming verification codes on the router display for 15 seconds.", isOn: $otpOverlayEnabled)
                CalmHintToggleRow("Stealth Mode (Screen Off)", hint: "Keeps the router display powered off to save power and eliminate light.", isOn: $stealth)
                if !stealth {
                    CalmDisclosureSection(
                        "Display Brightness & Timeout",
                        summary: "\(Int(brightness))/255 · \(Int(screenTimeoutS))s"
                    ) {
                        sliderRow("Backlight Brightness", valueText: "\(Int(brightness))/255", value: $brightness, range: 0...255, step: 5, a11y: "\(Int(brightness)) of 255")
                        sliderRow("Screen Timeout", valueText: "\(Int(screenTimeoutS))s", value: $screenTimeoutS, range: 10...600, step: 10, a11y: "\(Int(screenTimeoutS)) seconds")
                    }
                }
                CalmActionButton("Apply LCD Settings", role: .primary) {
                    if stealth && !savedStealth { confirmStealth = true } else { Task { await saveLcd() } }
                }
                .disabled(isSaving)
            }
        }
        .navigationTitle("Front Display")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            if !didHydrateDraft {
                syncDraft(from: session.lcdSettings)
            }
        }
        .task(id: session.reloadGeneration) { await loadLcd() }
        .alert("Turn Off Front LCD?", isPresented: $confirmStealth) {
            Button("Enable Stealth Mode", role: .destructive) { Task { await saveLcd() } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Stealth Mode powers off the router's built-in display until you switch it back on.") }
        .sensoryFeedback(.warning, trigger: confirmStealth)
    }

    private func sliderRow(_ title: String, valueText: String, value: Binding<Double>, range: ClosedRange<Double>, step: Double, a11y: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title).font(DesignTokens.Typography.body)
                Spacer()
                Text(valueText).font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.cobaltText)
            }
            Slider(value: value, in: range, step: step).tint(DesignTokens.Colors.cobaltAction).accessibilityValue(a11y)
        }
    }

    private func syncDraft(from cfg: LcdSettings) {
        didHydrateDraft = true
        otpOverlayEnabled = cfg.otpOverlayEnabled; stealth = cfg.stealth; savedStealth = cfg.stealth
        brightness = Double(cfg.brightness); screenTimeoutS = Double(cfg.screenTimeoutS)
    }

    private func loadLcd() async {
        await performAction(onError: { errorMessage = $0 }) {
            let cfg = try await session.client.fetchLcdSettings()
            session.lcdSettings = cfg
            syncDraft(from: cfg)
        }
    }

    private func saveLcd() async {
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateLcdSettings(LcdSettingsUpdateRequest(
                otpOverlayEnabled: otpOverlayEnabled, stealth: stealth, brightness: Int(brightness), screenTimeoutS: Int(screenTimeoutS)
            ))
            session.lcdSettings = updated
            syncDraft(from: updated)
            statusBanner = "LCD settings applied"
        }
    }
}
