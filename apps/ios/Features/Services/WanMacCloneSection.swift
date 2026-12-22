import SwiftUI

struct WanMacCloneSection: View {
    let source: WanMacSource
    let currentMac: String?
    let defaultLabel: String
    let note: String
    let isWorking: Bool
    let onUpdate: (WanMacUpdateRequest) -> Void

    @State private var draftMac = ""
    @State private var touched = false

    private var trimmed: String { draftMac.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var validation: Result<String, WanValidationError>? {
        trimmed.isEmpty ? nil : WanMacValidator.normalizeUnicast(trimmed)
    }
    private var canApply: Bool {
        guard case .success(let norm) = validation else { return false }
        return norm != (currentMac ?? "")
    }

    var body: some View {
        CalmDisclosureSection("MAC Address Clone") {
            KeyValueRow("Active MAC", value: currentMac ?? defaultLabel, style: .monospaced)
            Text(note).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            VStack(alignment: .leading, spacing: 4) {
                Text("Custom Unicast MAC").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                TextField("02:00:00:00:00:ab", text: $draftMac)
                    .font(DesignTokens.Typography.codeMono).textInputAutocapitalization(.never).autocorrectionDisabled()
                    .calmInputStyle().onChange(of: draftMac) { _, _ in touched = true }.disabled(isWorking)
            }
            if touched, case .some(.failure(let err)) = validation {
                Text(err.message).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.crimsonDanger)
            }
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton("Apply MAC", role: .secondary) {
                    if case .success(let norm) = validation { onUpdate(WanMacUpdateRequest(source: source, mac: norm)) }
                }
                .disabled(isWorking || !canApply)
                CalmActionButton("Restore", role: .secondary, fullWidth: false) {
                    onUpdate(WanMacUpdateRequest(source: source, mac: nil))
                }
                .disabled(isWorking || currentMac == nil)
            }
        }
        .onAppear { draftMac = currentMac ?? ""; touched = false }
        .onChange(of: currentMac) { _, next in draftMac = next ?? ""; touched = false }
    }
}

struct WanSelectChip: View {
    let title: String
    let selected: Bool
    var disabled = false
    var faded = false
    var id: String?
    let action: () -> Void

    init(_ title: String, selected: Bool, disabled: Bool = false, faded: Bool = false, id: String? = nil, action: @escaping () -> Void) {
        self.title = title; self.selected = selected; self.disabled = disabled; self.faded = faded; self.id = id; self.action = action
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
        let button = Button(action: action) {
            Text(title)
                .font(DesignTokens.Typography.label.weight(selected ? .semibold : .medium))
                .foregroundStyle(selected ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkPrimary)
                .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                .background(selected ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.porcelainGround, in: shape)
                .overlay(shape.strokeBorder(selected ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.hairlineBorder, lineWidth: 1))
                .contentShape(shape)
        }
        .buttonStyle(CalmPressButtonStyle())
        .disabled(disabled)
        .opacity(faded ? 0.5 : 1.0)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
        if let id { button.accessibilityIdentifier(id) } else { button }
    }
}
