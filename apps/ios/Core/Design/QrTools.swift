import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
import UIKit

struct QrCodeView: View {
    private static let ciContext = CIContext()

    let payload: String
    var size: CGFloat = 176
    @State private var renderedImage: UIImage?
    @State private var cachedPayload = ""

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
        Group {
            if let rendered = renderedImage {
                Image(uiImage: rendered).interpolation(.none).resizable().scaledToFit()
            } else {
                Text("QR unavailable").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
        .frame(width: size, height: size)
        .padding(12)
        .background(Color.white)
        .clipShape(shape)
        .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1))
        .accessibilityLabel("QR code for \(payload.prefix(24))")
        .task(id: payload) {
            if cachedPayload == payload, renderedImage != nil { return }
            if !cachedPayload.isEmpty {
                try? await Task.sleep(for: .milliseconds(120))
                guard !Task.isCancelled else { return }
            }
            renderedImage = Self.generateImage(from: payload)
            cachedPayload = payload
        }
    }

    static func generateImage(from string: String) -> UIImage? {
        guard !string.isEmpty, let data = string.data(using: .utf8) else { return nil }
        let filter = CIFilter.qrCodeGenerator()
        filter.message = data
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 8, y: 8))
        return ciContext.createCGImage(scaled, from: scaled.extent).map(UIImage.init(cgImage:))
    }
}

enum QrImageDecoder {
    static func decodeString(fromImageData data: Data) -> String? {
        guard let uiImage = UIImage(data: data), let ciImage = CIImage(image: uiImage) else { return nil }
        let detector = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])
        let features = detector?.features(in: ciImage) as? [CIQRCodeFeature]
        return features?.compactMap(\.messageString).first(where: { !$0.isEmpty })
    }

    static func copyToPasteboard(_ text: String) {
        UIPasteboard.general.string = text
    }
}
