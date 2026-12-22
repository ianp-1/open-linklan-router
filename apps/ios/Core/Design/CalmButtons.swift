import SwiftUI

enum CalmButtonRole {
    case primary, secondary, destructive, destructiveProminent

    var backgroundColor: Color {
        switch self {
        case .primary: DesignTokens.Colors.cobaltAction
        case .secondary: DesignTokens.Colors.secondarySurface
        case .destructive: DesignTokens.Colors.crimsonSoft
        case .destructiveProminent: DesignTokens.Colors.crimsonDanger
        }
    }

    var foregroundColor: Color {
        switch self {
        case .primary, .destructiveProminent: .white
        case .secondary: DesignTokens.Colors.inkPrimary
        case .destructive: DesignTokens.Colors.crimsonDanger
        }
    }

    var borderColor: Color? {
        switch self {
        case .primary, .destructiveProminent: nil
        case .secondary: DesignTokens.Colors.hairlineBorder
        case .destructive: DesignTokens.Colors.crimsonDanger.opacity(0.25)
        }
    }

    var minHeight: CGFloat {
        DesignTokens.Spacing.minTouchTarget
    }

    var font: Font {
        DesignTokens.Typography.body.weight((self == .primary || self == .destructiveProminent) ? .semibold : .medium)
    }
}

struct CalmPressButtonStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.97 : 1.0)
            .opacity(configuration.isPressed ? 0.86 : 1.0)
            .animation(reduceMotion ? nil : .spring(response: 0.22, dampingFraction: 0.85), value: configuration.isPressed)
    }
}

private struct CalmButtonSurface: ViewModifier {
    let role: CalmButtonRole
    let fullWidth: Bool
    var isEnabled = true

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.lg, style: .continuous)
        let useDisabledPrimary = !isEnabled && role == .primary
        content
            .font(role.font)
            .foregroundStyle(useDisabledPrimary ? Color.white.opacity(0.92) : role.foregroundColor)
            .lineLimit(1)
            .minimumScaleFactor(0.85)
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: role.minHeight)
            .background(useDisabledPrimary ? DesignTokens.Colors.cobaltAction.opacity(0.46) : role.backgroundColor, in: shape)
            .overlay {
                if !useDisabledPrimary, let borderColor = role.borderColor {
                    shape.strokeBorder(borderColor, lineWidth: 1)
                }
            }
            .contentShape(shape)
    }
}

struct CalmActionButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var role: CalmButtonRole = .primary
    var fullWidth = true

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .modifier(CalmButtonSurface(role: role, fullWidth: fullWidth, isEnabled: isEnabled))
            .opacity(isEnabled ? (configuration.isPressed ? 0.86 : 1.0) : (role == .primary ? 1.0 : 0.48))
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.97 : 1.0)
            .animation(reduceMotion ? nil : .spring(response: 0.22, dampingFraction: 0.85), value: configuration.isPressed)
    }
}

struct CalmActionButton: View {
    let title: String
    var systemImage: String?
    var role: CalmButtonRole = .primary
    var fullWidth = true
    let action: () -> Void

    init(_ title: String, systemImage: String? = nil, role: CalmButtonRole = .primary, fullWidth: Bool = true, action: @escaping () -> Void) {
        self.title = title; self.systemImage = systemImage; self.role = role; self.fullWidth = fullWidth; self.action = action
    }

    var body: some View {
        Button(role: (role == .destructive || role == .destructiveProminent) ? .destructive : nil, action: action) {
            if let systemImage { Label(title, systemImage: systemImage) } else { Text(title) }
        }
        .buttonStyle(CalmActionButtonStyle(role: role, fullWidth: fullWidth))
    }
}

struct CalmButtonLabel: View {
    let title: String
    var systemImage: String?
    var role: CalmButtonRole = .secondary
    var fullWidth = true

    nonisolated init(_ title: String, systemImage: String? = nil, role: CalmButtonRole = .secondary, fullWidth: Bool = true) {
        self.title = title; self.systemImage = systemImage; self.role = role; self.fullWidth = fullWidth
    }

    var body: some View {
        Group {
            if let systemImage { Label(title, systemImage: systemImage) } else { Text(title) }
        }
        .modifier(CalmButtonSurface(role: role, fullWidth: fullWidth))
    }
}
