import SwiftUI

struct La7RouterDiagramView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @Binding var selectedHotspot: ControlHotspot
    let bindings: ControlBindings
    let interceptPowerButton: Bool
    let activeToast: String?
    var primaryBand: String = "--"
    var rsrp: Double = 0
    var batteryPct: Int = 0
    var networkBadge: String? = nil

    private let chassisWidth: CGFloat = 122
    private let chassisHeight: CGFloat = 244
    private let buttonProtrusion: CGFloat = 6

    var body: some View {
        HStack(alignment: .center, spacing: 0) {
            routerHardwareGraphic
                .accessibilityHidden(true)

            leaderLinesCanvas
                .frame(width: 24, height: chassisHeight)
                .accessibilityHidden(true)

            VStack(spacing: 10) {
                ForEach(ControlHotspot.allCases) { hotspot in
                    hotspotCalloutButton(hotspot)
                }
            }
            .frame(maxWidth: .infinity)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, DesignTokens.Spacing.xs)
        .sensoryFeedback(.selection, trigger: selectedHotspot)
        .calmAnimation(.spring(response: 0.28, dampingFraction: 0.84), value: selectedHotspot, reduceMotion: reduceMotion)
        .calmAnimation(.easeOut(duration: 0.2), value: activeToast, reduceMotion: reduceMotion)
    }

    private var routerHardwareGraphic: some View {
        ZStack(alignment: .leading) {
            chassisBody
                .frame(width: chassisWidth, height: chassisHeight)

            edgeButton(hotspot: .power, topOffset: 62)
            edgeButton(hotspot: .side, topOffset: 104)
            chordBracketOverlay
        }
        .frame(width: chassisWidth + buttonProtrusion + 6, height: chassisHeight, alignment: .leading)
    }

    private var chassisBody: some View {
        let outerShape = RoundedRectangle(cornerRadius: 38, style: .continuous)
        let innerBevelShape = RoundedRectangle(cornerRadius: 33, style: .continuous)
        let faceplateShape = RoundedRectangle(cornerRadius: 26, style: .continuous)

        return ZStack {
            outerShape
                .fill(outerShellGradient)
                .overlay(outerShape.strokeBorder(outerStrokeColor, lineWidth: 1))
                .shadow(
                    color: Color.black.opacity(colorScheme == .dark ? 0.34 : 0.12),
                    radius: 8,
                    x: 0,
                    y: 4
                )

            innerBevelShape
                .fill(innerBevelGradient)
                .padding(5)

            faceplateShape
                .fill(
                    LinearGradient(
                        colors: [Color(red: 0.03, green: 0.035, blue: 0.045), Color(red: 0.075, green: 0.085, blue: 0.105)],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
                .overlay(
                    faceplateShape
                        .fill(
                            LinearGradient(
                                colors: [Color.white.opacity(0.08), Color.white.opacity(0.0), Color.white.opacity(0.03)],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                        )
                )
                .overlay(faceplateShape.strokeBorder(Color.white.opacity(0.08), lineWidth: 0.75))
                .padding(13)

            VStack(spacing: 8) {
                miniatureLcdPreview
                Text("5G")
                    .font(.system(size: 15, weight: .bold, design: .rounded))
                    .foregroundStyle(Color.white.opacity(0.72))
                    .tracking(0.5)
            }
            .padding(.top, 8)
        }
    }

    private var miniatureLcdPreview: some View {
        let screenShape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        let navHint = interceptPowerButton ? "UP/DN | BOTH: OK" : "1-BTN TAP/HOLD"

        return VStack(spacing: 5) {
            HStack(spacing: 3) {
                Text(resolvedNetworkBadge)
                    .font(.system(size: 8, weight: .bold, design: .monospaced))
                    .foregroundStyle(Color(red: 0.25, green: 0.74, blue: 0.98))
                Spacer(minLength: 2)
                Image(systemName: "cellularbars")
                    .font(.system(size: 7, weight: .semibold))
                    .foregroundStyle(Color.white.opacity(0.85))
                Text("\(batteryPct)%")
                    .font(.system(size: 8, weight: .medium, design: .monospaced))
                    .foregroundStyle(Color.white.opacity(0.85))
            }

            Spacer(minLength: 2)

            if let toast = activeToast, !toast.isEmpty {
                Text(toast)
                    .font(.system(size: 8.5, weight: .bold, design: .monospaced))
                    .foregroundStyle(.white)
                    .lineLimit(2)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 4)
                    .frame(maxWidth: .infinity)
                    .background(DesignTokens.Colors.cobaltAction, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    .transition(reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.94)))
            } else {
                VStack(spacing: 2) {
                    Text(primaryBand.uppercased())
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(Color(red: 0.98, green: 0.67, blue: 0.25))
                    Text("\(Int(rsrp.rounded())) dBm")
                        .font(.system(size: 8.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(Color.white.opacity(0.82))
                    HStack(spacing: 3) {
                        ForEach(0..<4, id: \.self) { idx in
                            Capsule()
                                .fill(idx == 0 ? Color(red: 0.98, green: 0.67, blue: 0.25) : Color.white.opacity(0.32))
                                .frame(width: idx == 0 ? 10 : 6, height: 2.5)
                        }
                    }
                    .padding(.top, 3)
                }
            }

            Spacer(minLength: 2)

            Text(navHint)
                .font(.system(size: 6.8, weight: .semibold, design: .monospaced))
                .foregroundStyle(interceptPowerButton ? Color(red: 0.45, green: 0.82, blue: 1.0) : Color.white.opacity(0.68))
                .lineLimit(1)
                .minimumScaleFactor(0.75)
                .padding(.horizontal, 4)
                .padding(.vertical, 2.5)
                .frame(maxWidth: .infinity)
                .background(Color.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
        }
        .padding(6)
        .frame(width: 82, height: 110)
        .background(Color(red: 0.05, green: 0.06, blue: 0.08), in: screenShape)
        .overlay(screenShape.strokeBorder(Color.white.opacity(0.14), lineWidth: 0.75))
    }

    private func edgeButton(hotspot: ControlHotspot, topOffset: CGFloat) -> some View {
        let isActive = selectedHotspot == hotspot || selectedHotspot == .chord
        let shape = UnevenRoundedRectangle(
            topLeadingRadius: 1,
            bottomLeadingRadius: 1,
            bottomTrailingRadius: 3.5,
            topTrailingRadius: 3.5,
            style: .continuous
        )

        let fillStyle = isActive
            ? AnyShapeStyle(DesignTokens.Colors.cobaltAction)
            : AnyShapeStyle(hardwareButtonGradient)

        return Button {
            selectedHotspot = hotspot
        } label: {
            shape
                .fill(fillStyle)
                .overlay(shape.strokeBorder(isActive ? DesignTokens.Colors.cobaltBright : outerStrokeColor, lineWidth: 0.8))
                .frame(width: buttonProtrusion, height: 30)
                .padding(.vertical, 6)
                .padding(.horizontal, 8)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .offset(x: chassisWidth - 9, y: topOffset - (chassisHeight / 2) + 15)
    }

    private var chordBracketOverlay: some View {
        let isChord = selectedHotspot == .chord
        return Path { path in
            let x = chassisWidth + buttonProtrusion + 4
            path.move(to: CGPoint(x: x - 4, y: 82))
            path.addLine(to: CGPoint(x: x, y: 82))
            path.addLine(to: CGPoint(x: x, y: 114))
            path.addLine(to: CGPoint(x: x - 4, y: 114))
        }
        .stroke(
            isChord ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.hairlineBorder,
            style: StrokeStyle(lineWidth: isChord ? 2 : 1, lineCap: .round, lineJoin: .round)
        )
    }

    private var leaderLinesCanvas: some View {
        Canvas { context, size in
            let targets: [(ControlHotspot, CGPoint, CGPoint)] = [
                (.power, CGPoint(x: 0, y: 70), CGPoint(x: size.width, y: 50)),
                (.chord, CGPoint(x: 0, y: 98), CGPoint(x: size.width, y: 122)),
                (.side, CGPoint(x: 0, y: 126), CGPoint(x: size.width, y: 194)),
            ]

            for (hotspot, start, end) in targets {
                let isSelected = selectedHotspot == hotspot
                var path = Path()
                let midX = size.width * 0.48
                path.move(to: start)
                path.addLine(to: CGPoint(x: midX, y: start.y))
                path.addLine(to: CGPoint(x: midX, y: end.y))
                path.addLine(to: end)

                let color = isSelected ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.hairlineBorder
                context.stroke(
                    path,
                    with: .color(color),
                    style: StrokeStyle(lineWidth: isSelected ? 1.8 : 1.0, lineCap: .round, lineJoin: .round)
                )

                let dotRect = CGRect(x: end.x - 3, y: end.y - 3, width: 6, height: 6)
                context.fill(Path(ellipseIn: dotRect), with: .color(color))
            }
        }
    }

    private func hotspotCalloutButton(_ hotspot: ControlHotspot) -> some View {
        let isSelected = selectedHotspot == hotspot
        let summary = primarySummary(for: hotspot)
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)

        return Button {
            selectedHotspot = hotspot
        } label: {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Image(systemName: hotspot.symbolName)
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(isSelected ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted)
                        .accessibilityHidden(true)
                    Text(hotspot.badgeTitle)
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(isSelected ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkPrimary)
                        .lineLimit(1)
                }
                Text(summary)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(isSelected ? DesignTokens.Colors.inkPrimary : DesignTokens.Colors.inkMuted)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 62, alignment: .leading)
            .background(
                isSelected ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.porcelainGround,
                in: shape
            )
            .overlay {
                if isSelected {
                    shape.strokeBorder(DesignTokens.Colors.cobaltAction, lineWidth: 1.5)
                }
            }
            .contentShape(shape)
        }
        .buttonStyle(CalmPressButtonStyle())
        .accessibilityIdentifier(hotspot.accessibilityIdentifier)
        .accessibilityLabel(hotspot.title)
        .accessibilityValue(summary)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }

    private func primarySummary(for hotspot: ControlHotspot) -> String {
        if hotspot.requiresPowerIntercept && !interceptPowerButton {
            return "Stock OS"
        }
        switch hotspot {
        case .power:
            return "Tap: \(bindings.powerShort.shortLabel)"
        case .side:
            return "Tap: \(bindings.sideShort.shortLabel)"
        case .chord:
            return "Press: \(bindings.chordShort.shortLabel)"
        }
    }

    private var outerShellGradient: LinearGradient {
        if colorScheme == .dark {
            return LinearGradient(
                colors: [
                    Color(red: 0.27, green: 0.28, blue: 0.31),
                    Color(red: 0.17, green: 0.18, blue: 0.20),
                    Color(red: 0.22, green: 0.23, blue: 0.26),
                    Color(red: 0.12, green: 0.13, blue: 0.15),
                ],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        }
        return LinearGradient(
            colors: [
                Color(red: 0.96, green: 0.965, blue: 0.975),
                Color(red: 0.84, green: 0.85, blue: 0.875),
                Color(red: 0.92, green: 0.925, blue: 0.94),
                Color(red: 0.74, green: 0.76, blue: 0.79),
            ],
            startPoint: .topLeading,
            endPoint: .bottomTrailing
        )
    }

    private var innerBevelGradient: LinearGradient {
        if colorScheme == .dark {
            return LinearGradient(
                colors: [Color(red: 0.13, green: 0.14, blue: 0.16), Color(red: 0.25, green: 0.26, blue: 0.29)],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        }
        return LinearGradient(
            colors: [Color(red: 0.78, green: 0.80, blue: 0.83), Color(red: 0.95, green: 0.96, blue: 0.97)],
            startPoint: .topLeading,
            endPoint: .bottomTrailing
        )
    }

    private var hardwareButtonGradient: LinearGradient {
        if colorScheme == .dark {
            return LinearGradient(
                colors: [Color(red: 0.36, green: 0.37, blue: 0.40), Color(red: 0.22, green: 0.23, blue: 0.26)],
                startPoint: .top,
                endPoint: .bottom
            )
        }
        return LinearGradient(
            colors: [Color(red: 0.90, green: 0.91, blue: 0.93), Color(red: 0.70, green: 0.72, blue: 0.76)],
            startPoint: .top,
            endPoint: .bottom
        )
    }

    private var resolvedNetworkBadge: String {
        let trimmed = (networkBadge ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "--" : trimmed
    }

    private var outerStrokeColor: Color {
        colorScheme == .dark ? Color.white.opacity(0.16) : Color.black.opacity(0.14)
    }
}
