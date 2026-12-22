import SwiftUI
import UIKit

enum DesignTokens {
    enum Colors {
        static let porcelainGround = adaptive(light: (0.961, 0.961, 0.969), dark: (0.055, 0.055, 0.063))
        static let slateRail = adaptive(light: (0.933, 0.933, 0.941), dark: (0.086, 0.086, 0.094))
        static let cardSurface = adaptive(light: (1.0, 1.0, 1.0), dark: (0.110, 0.110, 0.118))
        static let secondarySurface = adaptive(light: (0.937, 0.937, 0.949), dark: (0.173, 0.173, 0.180))
        static let segmentedPillActive = adaptive(light: (1.0, 1.0, 1.0), dark: (0.173, 0.173, 0.180))
        static let hairlineBorder = adaptive(light: (0.886, 0.886, 0.902), dark: (0.180, 0.180, 0.196))
        static let inkPrimary = adaptive(light: (0.094, 0.094, 0.106), dark: (0.961, 0.961, 0.969))
        static let inkMuted = adaptive(light: (0.388, 0.388, 0.400), dark: (0.596, 0.596, 0.616))

        static let cobaltAction = adaptive(light: (0.000, 0.400, 0.800), dark: (0.039, 0.518, 1.000))
        static let cobaltBright = adaptive(light: (0.000, 0.478, 1.000), dark: (0.161, 0.592, 1.000))
        static let cobaltText = adaptive(light: (0.000, 0.357, 0.722), dark: (0.302, 0.639, 1.000))
        static let navActiveBg = adaptive(light: (0.922, 0.953, 0.988), dark: (0.106, 0.157, 0.220))
        static let switchOn = adaptive(light: (0.204, 0.780, 0.349), dark: (0.188, 0.820, 0.345))

        static let skyDownload = adaptive(light: (0.008, 0.518, 0.780), dark: (0.196, 0.678, 0.902))
        static let skyDownloadText = adaptive(light: (0.012, 0.412, 0.631), dark: (0.392, 0.824, 1.000))
        static let violetUpload = adaptive(light: (0.427, 0.157, 0.851), dark: (0.620, 0.467, 0.929))
        static let violetUploadText = adaptive(light: (0.357, 0.129, 0.714), dark: (0.769, 0.710, 0.992))

        static let emeraldHealthy = adaptive(light: (0.082, 0.502, 0.239), dark: (0.188, 0.820, 0.345))
        static let emeraldSoft = adaptive(light: (0.918, 0.969, 0.933), dark: (0.075, 0.149, 0.102))
        static let amberCaution = adaptive(light: (0.631, 0.322, 0.027), dark: (1.000, 0.624, 0.039))
        static let amberSoft = adaptive(light: (0.996, 0.957, 0.898), dark: (0.169, 0.125, 0.063))
        static let crimsonDanger = adaptive(light: (0.725, 0.110, 0.110), dark: (1.000, 0.357, 0.322))
        static let crimsonSoft = adaptive(light: (0.992, 0.925, 0.925), dark: (0.173, 0.086, 0.090))

        private static func adaptive(light: (Double, Double, Double), dark: (Double, Double, Double)) -> Color {
            Color(UIColor { trait in
                let c = trait.userInterfaceStyle == .dark ? dark : light
                return UIColor(red: c.0, green: c.1, blue: c.2, alpha: 1.0)
            })
        }

        static func color(for quality: SignalQuality) -> (foreground: Color, background: Color) {
            switch quality {
            case .strong: (emeraldHealthy, emeraldSoft)
            case .good: (cobaltText, navActiveBg)
            case .fair: (amberCaution, amberSoft)
            case .weak: (crimsonDanger, crimsonSoft)
            default: (inkMuted, slateRail)
            }
        }

        static func color(for severity: ThermalSeverity) -> (foreground: Color, background: Color) {
            switch severity {
            case .normal: (emeraldHealthy, emeraldSoft)
            case .elevated: (amberCaution, amberSoft)
            case .hot: (crimsonDanger, crimsonSoft)
            default: (inkMuted, slateRail)
            }
        }
    }

    enum Radius {
        static let sm: CGFloat = 8
        static let md: CGFloat = 10
        static let lg: CGFloat = 12
    }

    enum Spacing {
        static let xs: CGFloat = 4
        static let sm: CGFloat = 8
        static let md: CGFloat = 16
        static let lg: CGFloat = 24
        static let minTouchTarget: CGFloat = 44
    }

    enum Typography {
        static let sectionHeading = Font.system(.callout, weight: .semibold)
        static let metricHero = Font.system(.title, weight: .semibold).monospacedDigit()
        static let body = Font.system(.subheadline, weight: .regular)
        static let label = Font.system(.footnote, weight: .medium)
        static let numericLabel = Font.system(.footnote, weight: .medium).monospacedDigit()
        static let numericValue = Font.system(.subheadline, weight: .medium).monospacedDigit()
        static let monoData = Font.system(.subheadline, weight: .regular).monospacedDigit()
        static let codeMono = Font.system(.footnote, design: .monospaced, weight: .regular).monospacedDigit()
    }
}

extension View {
    func calmAnimation<V: Equatable>(
        _ animation: Animation = .easeOut(duration: 0.16),
        value: V,
        reduceMotion: Bool
    ) -> some View {
        self.animation(reduceMotion ? nil : animation, value: value)
    }
}
