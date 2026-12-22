import SwiftUI
import UIKit

enum Formatters {
    static func bytes(_ count: Int64) -> String {
        guard count > 0 else { return "0 B" }
        let units = ["B", "KB", "MB", "GB", "TB"]
        var value = Double(count), index = 0
        while value >= 1024 && index < units.count - 1 { value /= 1024; index += 1 }
        return String(format: (value >= 100 || index == 0) ? "%.0f %@" : "%.1f %@", value, units[index])
    }

    static func duration(_ totalSeconds: Int) -> String {
        guard totalSeconds > 0 else { return "0s" }
        let h = totalSeconds / 3600, m = (totalSeconds % 3600) / 60
        if h > 0 { return "\(h)h \(m)m" }
        return m > 0 ? "\(m)m" : "\(totalSeconds)s"
    }

    static func errorText(_ error: Error) -> String {
        guard let err = error as? AgentClientError else { return error.localizedDescription }
        return switch err {
        case .unauthorized: "Authentication required (401). Pair or sign in to continue."
        case .insecureEndpoint(let msg): "Blocked insecure endpoint: \(msg)"
        case .api(_, let apiErr): "\(apiErr.message) (\(apiErr.code))"
        case .httpStatus(let code): "Router returned HTTP \(code)."
        case .invalidResponse: "Invalid response from router."
        case .decodingFailed(let detail): "Response decode error: \(detail)"
        case .transport(let detail): "Connection failed: \(detail)"
        }
    }
}

@MainActor
func performAction(
    busy: ((Bool) -> Void)? = nil,
    onError: (String?) -> Void,
    _ op: () async throws -> Void
) async {
    busy?(true)
    defer { busy?(false) }
    do {
        try await op()
    } catch {
        onError(Formatters.errorText(error))
    }
}

struct CalmCard<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) { content }
            .font(DesignTokens.Typography.body)
            .foregroundStyle(DesignTokens.Colors.inkPrimary)
            .padding(DesignTokens.Spacing.md)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(DesignTokens.Colors.cardSurface)
            .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1))
            .clipShape(shape)
    }
}

struct CalmScreenScroll<Content: View>: View {
    var errorMessage: String?
    var statusMessage: String?
    var onRetry: (() -> Void)?
    var onDismissError: (() -> Void)?
    var onDismissStatus: (() -> Void)?
    var onRefresh: (() async -> Void)?
    var dismissKeyboard = false
    @ViewBuilder let content: Content

    var body: some View {
        let base = ScrollView {
            VStack(alignment: .leading, spacing: DesignTokens.Spacing.md) {
                if let errorMessage {
                    ErrorBanner(errorMessage, onRetry: onRetry, onDismiss: onDismissError)
                }
                if let statusMessage {
                    StatusBanner(statusMessage, onDismiss: onDismissStatus)
                }
                content
            }
            .padding(.horizontal, DesignTokens.Spacing.md)
            .padding(.top, DesignTokens.Spacing.md)
            .padding(.bottom, DesignTokens.Spacing.lg + DesignTokens.Spacing.sm)
        }
        .background(DesignTokens.Colors.porcelainGround)
        Group {
            if dismissKeyboard {
                base.scrollDismissesKeyboard(.interactively).calmKeyboardDoneToolbar()
            } else {
                base
            }
        }
        .modifier(OptionalRefreshModifier(onRefresh: onRefresh))
    }
}

private struct OptionalRefreshModifier: ViewModifier {
    let onRefresh: (() async -> Void)?
    func body(content: Content) -> some View {
        if let onRefresh { content.refreshable { await onRefresh() } } else { content }
    }
}

struct CalmSubTabShell<Tab: Hashable & Identifiable, Content: View>: View {
    let tabs: [Tab]
    @Binding var selection: Tab
    let title: (Tab) -> String
    var accessibilityTitle: ((Tab) -> String)? = nil
    let identifier: (Tab) -> String
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(spacing: 0) {
            SegmentedPillBar(
                tabs: tabs,
                selection: $selection,
                title: title,
                accessibilityTitle: accessibilityTitle,
                identifier: identifier
            )
            .padding(.horizontal, DesignTokens.Spacing.md)
            .padding(.top, DesignTokens.Spacing.sm)
            .padding(.bottom, DesignTokens.Spacing.xs)
            .sensoryFeedback(.selection, trigger: selection)
            content()
        }
        .background(DesignTokens.Colors.porcelainGround)
    }
}

struct CalmLabeledField: View {
    let label: String
    let placeholder: String
    @Binding var text: String
    var font: Font = DesignTokens.Typography.monoData
    var keyboard: UIKeyboardType = .default
    var axis: Axis = .horizontal
    var accessibilityLabel: String?

    init(_ label: String, placeholder: String, text: Binding<String>, font: Font = DesignTokens.Typography.monoData, keyboard: UIKeyboardType = .default, axis: Axis = .horizontal, accessibilityLabel: String? = nil) {
        self.label = label; self.placeholder = placeholder; self._text = text
        self.font = font; self.keyboard = keyboard; self.axis = axis; self.accessibilityLabel = accessibilityLabel
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            TextField(placeholder, text: $text, axis: axis)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(keyboard)
                .font(font)
                .calmInputStyle()
                .accessibilityLabel(accessibilityLabel ?? label)
        }
    }
}

struct CalmSearchField: View {
    let placeholder: String
    @Binding var text: String

    var body: some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            Image(systemName: "magnifyingglass")
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
                .accessibilityHidden(true)
            TextField(placeholder, text: $text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .font(DesignTokens.Typography.body)
            if !text.isEmpty {
                Button { text = "" } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear search")
            }
        }
        .calmInputStyle()
    }
}

struct CalmIconBadge: View {
    let systemImage: String
    let fg: Color
    let bg: Color
    var size: CGFloat = 30

    var body: some View {
        Image(systemName: systemImage)
            .font(DesignTokens.Typography.label.weight(.semibold))
            .foregroundStyle(fg)
            .frame(width: size, height: size)
            .background(bg, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous))
            .accessibilityHidden(true)
    }
}

enum PillTone {
    case good, warn, bad, neutral, accent

    var colors: (fg: Color, bg: Color) {
        switch self {
        case .good: (DesignTokens.Colors.emeraldHealthy, DesignTokens.Colors.emeraldSoft)
        case .warn: (DesignTokens.Colors.amberCaution, DesignTokens.Colors.amberSoft)
        case .bad: (DesignTokens.Colors.crimsonDanger, DesignTokens.Colors.crimsonSoft)
        case .neutral: (DesignTokens.Colors.inkMuted, DesignTokens.Colors.slateRail)
        case .accent: (DesignTokens.Colors.cobaltText, DesignTokens.Colors.navActiveBg)
        }
    }
}

struct StatusPill: View {
    let label: String
    var tone: PillTone = .neutral
    var showDot = true

    init(_ label: String, tone: PillTone = .neutral, showDot: Bool = true) {
        self.label = label; self.tone = tone; self.showDot = showDot
    }

    var body: some View {
        HStack(spacing: 6) {
            if showDot { Circle().fill(tone.colors.fg).frame(width: 7, height: 7) }
            Text(label).font(DesignTokens.Typography.numericLabel).foregroundStyle(tone.colors.fg).lineLimit(1)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(tone.colors.bg)
        .clipShape(Capsule())
        .accessibilityElement(children: .combine)
    }
}

struct StatusBanner: View {
    let message: String
    var tone: PillTone = .good
    var onRetry: (() -> Void)?
    var onDismiss: (() -> Void)?

    init(_ message: String, tone: PillTone = .good, onRetry: (() -> Void)? = nil, onDismiss: (() -> Void)? = nil) {
        self.message = message; self.tone = tone; self.onRetry = onRetry; self.onDismiss = onDismiss
    }

    private var iconName: String {
        switch tone {
        case .good: "checkmark.circle.fill"
        case .warn: "exclamationmark.circle.fill"
        case .bad: "exclamationmark.triangle.fill"
        case .neutral, .accent: "info.circle.fill"
        }
    }

    var body: some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            Image(systemName: iconName).foregroundStyle(tone.colors.fg).accessibilityHidden(true)
            Text(message).font(DesignTokens.Typography.body).foregroundStyle(tone.colors.fg).frame(maxWidth: .infinity, alignment: .leading)
            if let onRetry {
                Button("Retry", action: onRetry)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(tone.colors.fg)
                    .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                    .contentShape(Rectangle())
            }
            if let onDismiss {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(tone.colors.fg)
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss notice")
            }
        }
        .padding(.horizontal, DesignTokens.Spacing.sm)
        .padding(.vertical, 6)
        .background(tone.colors.bg)
        .clipShape(RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous))
        .accessibilityElement(children: .contain)
    }
}

struct ErrorBanner: View {
    let message: String
    var onRetry: (() -> Void)?
    var onDismiss: (() -> Void)?

    init(_ message: String, onRetry: (() -> Void)? = nil, onDismiss: (() -> Void)? = nil) {
        self.message = message; self.onRetry = onRetry; self.onDismiss = onDismiss
    }

    var body: some View {
        StatusBanner(message, tone: .bad, onRetry: onRetry, onDismiss: onDismiss)
    }
}

struct SegmentedPillBar<Tab: Hashable & Identifiable>: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var pillNamespace
    let tabs: [Tab]
    @Binding var selection: Tab
    let title: (Tab) -> String
    var accessibilityTitle: ((Tab) -> String)? = nil
    let identifier: (Tab) -> String

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
        Group {
            if tabs.count <= 3 {
                pillRow(expandTabs: true)
            } else {
                ScrollViewReader { proxy in
                    ScrollView(.horizontal, showsIndicators: false) {
                        pillRow(expandTabs: false)
                    }
                    .onAppear {
                        proxy.scrollTo(selection, anchor: .center)
                    }
                    .onChange(of: selection) { _, next in
                        if reduceMotion {
                            proxy.scrollTo(next, anchor: .center)
                        } else {
                            withAnimation(.easeOut(duration: 0.2)) {
                                proxy.scrollTo(next, anchor: .center)
                            }
                        }
                    }
                }
            }
        }
        .clipShape(shape)
        .background(DesignTokens.Colors.slateRail, in: shape)
        .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder.opacity(0.75), lineWidth: 1))
        .calmAnimation(.spring(response: 0.28, dampingFraction: 0.86), value: selection, reduceMotion: reduceMotion)
        .accessibilityElement(children: .contain)
    }

    private func pillRow(expandTabs: Bool) -> some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
        return HStack(spacing: 3) {
            ForEach(tabs) { tab in
                let isSelected = tab == selection
                Button { selection = tab } label: {
                    Text(title(tab))
                        .font(DesignTokens.Typography.label.weight(isSelected ? .semibold : .medium))
                        .foregroundStyle(isSelected ? DesignTokens.Colors.inkPrimary : DesignTokens.Colors.inkMuted)
                        .lineLimit(1)
                        .minimumScaleFactor(0.85)
                        .padding(.horizontal, 12)
                        .frame(maxWidth: expandTabs ? .infinity : nil, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .background {
                            if isSelected {
                                shape.fill(DesignTokens.Colors.segmentedPillActive)
                                    .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder.opacity(0.7), lineWidth: 1))
                                    .shadow(color: .black.opacity(0.06), radius: 2, y: 1)
                                    .matchedGeometryEffect(id: "segmented-active-pill", in: pillNamespace)
                            }
                        }
                        .contentShape(shape)
                }
                .id(tab)
                .buttonStyle(CalmPressButtonStyle())
                .accessibilityLabel(accessibilityTitle?(tab) ?? title(tab))
                .accessibilityIdentifier(identifier(tab))
                .accessibilityAddTraits(isSelected ? [.isSelected] : [])
            }
        }
        .padding(3)
    }
}

enum KeyValueStyle { case standard, numeric, monospaced }

struct KeyValueRow: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let label: String
    let value: String
    var style: KeyValueStyle = .standard
    var valueColor: Color = DesignTokens.Colors.inkPrimary

    init(_ label: String, value: String, style: KeyValueStyle = .standard, valueColor: Color = DesignTokens.Colors.inkPrimary) {
        self.label = label; self.value = value; self.style = style; self.valueColor = valueColor
    }

    init(_ label: String, value: String, monospaced: Bool, valueColor: Color = DesignTokens.Colors.inkPrimary) {
        self.init(label, value: value, style: monospaced ? .monospaced : .standard, valueColor: valueColor)
    }

    private var valueFont: Font {
        switch style {
        case .standard: DesignTokens.Typography.body.weight(.medium)
        case .numeric: DesignTokens.Typography.numericValue
        case .monospaced: DesignTokens.Typography.monoData
        }
    }

    var body: some View {
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    Text(label).font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
                    Text(value).font(valueFont).foregroundStyle(valueColor).multilineTextAlignment(.leading)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                HStack(alignment: .firstTextBaseline, spacing: DesignTokens.Spacing.sm) {
                    Text(label).font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
                    Spacer(minLength: DesignTokens.Spacing.sm)
                    Text(value).font(valueFont).foregroundStyle(valueColor).multilineTextAlignment(.trailing)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

struct DualRateReadout: View {
    let dlMbps: Double
    let ulMbps: Double

    var body: some View {
        VStack(alignment: .trailing, spacing: 2) {
            Text(String(format: "↓ %.1f Mbps", dlMbps)).foregroundStyle(DesignTokens.Colors.skyDownloadText)
            Text(String(format: "↑ %.1f Mbps", ulMbps)).foregroundStyle(DesignTokens.Colors.violetUploadText)
        }
        .font(DesignTokens.Typography.numericLabel)
        .lineLimit(1)
        .fixedSize(horizontal: true, vertical: false)
        .layoutPriority(1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(String(format: "Download %.1f Mbps, Upload %.1f Mbps", dlMbps, ulMbps))
    }
}

struct CalmEmptyStateRow: View {
    var icon = "tray"
    let message: String

    var body: some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            Image(systemName: icon).font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted).accessibilityHidden(true)
            Text(message).font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
        }
        .padding(.vertical, DesignTokens.Spacing.xs)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension View {
    func calmInputStyle() -> some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
        return font(DesignTokens.Typography.body)
            .foregroundStyle(DesignTokens.Colors.inkPrimary)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
            .background(DesignTokens.Colors.porcelainGround)
            .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1))
            .clipShape(shape)
    }

    func calmToggle() -> some View {
        font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkPrimary).tint(DesignTokens.Colors.switchOn)
    }

    func calmKeyboardDoneToolbar() -> some View {
        toolbar {
            ToolbarItemGroup(placement: .keyboard) {
                Spacer()
                Button("Done") {
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                }
                .font(DesignTokens.Typography.label.weight(.semibold))
            }
        }
    }

    func calmRefreshTask(
        refreshTrigger: Int,
        manualRefreshNonce: Int,
        load: @escaping @MainActor (_ forceRefresh: Bool) async -> Void
    ) -> some View {
        modifier(CalmRefreshTaskModifier(refreshTrigger: refreshTrigger, manualRefreshNonce: manualRefreshNonce, load: load))
    }
}

private struct CalmRefreshTaskModifier: ViewModifier {
    let refreshTrigger: Int
    let manualRefreshNonce: Int
    let load: @MainActor (_ forceRefresh: Bool) async -> Void
    @State private var lastManualNonce: Int?

    func body(content: Content) -> some View {
        content.task(id: "\(refreshTrigger)-\(manualRefreshNonce)") {
            let shouldForce = lastManualNonce != nil && lastManualNonce != manualRefreshNonce
            lastManualNonce = manualRefreshNonce
            await load(shouldForce)
        }
    }
}
