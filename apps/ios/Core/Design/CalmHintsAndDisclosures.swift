import SwiftUI

struct CalmLoadingCard: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let title: String
    var message: String = "Loading from router…"
    @State private var isPulsing = false

    var body: some View {
        let barOpacity: Double = reduceMotion ? 0.65 : (isPulsing ? 0.85 : 0.45)
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                Text(title)
                    .font(DesignTokens.Typography.sectionHeading)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer(minLength: DesignTokens.Spacing.xs)
                ProgressView().controlSize(.small)
            }
            VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
                skeletonBar(height: 16, widthFraction: 0.62, opacity: barOpacity)
                HStack(spacing: DesignTokens.Spacing.md) {
                    skeletonBar(height: 12, widthFraction: 0.36, opacity: barOpacity)
                    Spacer(minLength: DesignTokens.Spacing.sm)
                    skeletonBar(height: 12, widthFraction: 0.24, opacity: barOpacity)
                }
                HStack(spacing: DesignTokens.Spacing.md) {
                    skeletonBar(height: 12, widthFraction: 0.44, opacity: barOpacity)
                    Spacer(minLength: DesignTokens.Spacing.sm)
                    skeletonBar(height: 12, widthFraction: 0.28, opacity: barOpacity)
                }
            }
            .padding(.top, 2)
            .accessibilityHidden(true)
        }
        .onAppear {
            guard !reduceMotion, !isPulsing else { return }
            withAnimation(.easeInOut(duration: 1.05).repeatForever(autoreverses: true)) {
                isPulsing = true
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(title), \(message)")
    }

    private func skeletonBar(height: CGFloat, widthFraction: CGFloat, opacity: Double) -> some View {
        RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
            .fill(DesignTokens.Colors.slateRail.opacity(opacity))
            .frame(maxWidth: .infinity)
            .frame(height: height)
            .scaleEffect(x: widthFraction, y: 1.0, anchor: .leading)
    }
}

struct CalmInfoHint: View {
    let label: String
    let text: String
    @State private var isPresented = false

    init(_ label: String, text: String) {
        self.label = label; self.text = text
    }

    var body: some View {
        Button { isPresented.toggle() } label: {
            Image(systemName: "info.circle")
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityHint(text)
        .popover(isPresented: $isPresented, arrowEdge: .top) {
            Text(text)
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 270, alignment: .leading)
                .padding(12)
                .presentationCompactAdaptation(.popover)
        }
    }
}

struct CalmHintToggleRow: View {
    let title: String
    var subtitle: String?
    let hintTitle: String
    let hint: String
    @Binding var isOn: Bool
    var disabled = false

    init(_ title: String, subtitle: String? = nil, hintTitle: String? = nil, hint: String, isOn: Binding<Bool>, disabled: Bool = false) {
        self.title = title; self.subtitle = subtitle; self.hintTitle = hintTitle ?? "About \(title)"
        self.hint = hint; self._isOn = isOn; self.disabled = disabled
    }

    var body: some View {
        HStack(alignment: .center, spacing: DesignTokens.Spacing.sm) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Text(title).font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkPrimary)
                    CalmInfoHint(hintTitle, text: hint)
                }
                if let subtitle {
                    Text(subtitle)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            Toggle("", isOn: $isOn)
                .labelsHidden()
                .tint(DesignTokens.Colors.switchOn)
                .disabled(disabled)
                .accessibilityLabel(title)
        }
        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
    }
}

struct CalmDisclosureSection<Content: View>: View {
    let title: String
    var summary: String?
    @ViewBuilder let content: () -> Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isExpanded: Bool

    init(_ title: String, summary: String? = nil, defaultExpanded: Bool = false, @ViewBuilder content: @escaping () -> Content) {
        self.title = title
        self.summary = summary
        self._isExpanded = State(initialValue: defaultExpanded)
        self.content = content
    }

    private var accessibilityStateValue: String {
        if isExpanded { return "Expanded" }
        if let summary, !summary.isEmpty { return "Collapsed, \(summary)" }
        return "Collapsed"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Divider()
            Button {
                if reduceMotion { isExpanded.toggle() }
                else { withAnimation(.easeOut(duration: 0.16)) { isExpanded.toggle() } }
            } label: {
                HStack(spacing: DesignTokens.Spacing.xs) {
                    Text(title)
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Spacer(minLength: DesignTokens.Spacing.xs)
                    if !isExpanded, let summary, !summary.isEmpty {
                        Text(summary)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    Image(systemName: "chevron.right")
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .rotationEffect(.degrees(isExpanded ? 90 : 0))
                        .accessibilityHidden(true)
                }
                .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(accessibilityStateValue)

            if isExpanded {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) { content() }
                    .padding(.bottom, DesignTokens.Spacing.xs)
            }
        }
    }
}
