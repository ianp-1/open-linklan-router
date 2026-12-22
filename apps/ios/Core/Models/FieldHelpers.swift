import Foundation

struct ParsedLpaCode: Sendable, Equatable {
    var valid: Bool
    var smdp: String
    var matchingId: String
    var oid: String?
    var ccRequired: Bool

    static func parse(_ raw: String) -> ParsedLpaCode {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let body: Substring
        if trimmed.uppercased().hasPrefix("LPA:1$") {
            body = trimmed.dropFirst(6)
        } else if trimmed.hasPrefix("1$") {
            body = trimmed.dropFirst(2)
        } else {
            return ParsedLpaCode(valid: false, smdp: "", matchingId: "", oid: nil, ccRequired: false)
        }
        let parts = body
            .split(separator: "$", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        let smdp = parts.first ?? ""
        let matchingId = parts.count > 1 ? parts[1] : ""
        let oid = parts.count > 2 && !parts[2].isEmpty ? parts[2] : nil
        let ccRequired = parts.count > 3 && parts[3] == "1"
        return ParsedLpaCode(valid: !smdp.isEmpty, smdp: smdp, matchingId: matchingId, oid: oid, ccRequired: ccRequired)
    }
}

enum WifiQrPayload {
    static func build(ssid: String, passphrase: String, hidden: Bool, securityType: SoftApSecurityType) -> String {
        let hiddenFlag = hidden ? "true" : "false"
        if securityType == .open {
            return "WIFI:T:nopass;S:\(escape(ssid));H:\(hiddenFlag);;"
        }
        let auth = securityType == .wpa3 ? "SAE" : "WPA"
        return "WIFI:T:\(auth);S:\(escape(ssid));P:\(escape(passphrase));H:\(hiddenFlag);;"
    }

    private static func escape(_ value: String) -> String {
        var result = ""
        result.reserveCapacity(value.count)
        for ch in value {
            if "\\;,:\"".contains(ch) {
                result.append("\\")
            }
            result.append(ch)
        }
        return result
    }
}

enum AtCommandGuard {
    private static let denylistPrefixes = ["AT+EGMR=1", "AT+EMACW", "AT+EIMEI", "AT+EUSBMODE=1"]

    static func isDenylisted(_ command: String) -> Bool {
        let upper = command.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        return denylistPrefixes.contains(where: { upper.hasPrefix($0) }) || upper.contains("WIFIPA=")
    }
}

struct SmsSegmentMetrics: Sendable, Equatable {
    var encoding: SmsEncoding
    var segmentCount: Int
    var remainingInSegment: Int

    static func measure(_ text: String) -> SmsSegmentMetrics {
        let isGsm7 = text.unicodeScalars.allSatisfy { $0.value <= 0x7E || gsm7ExtraScalars.contains($0.value) }
        let singleLimit = isGsm7 ? 160 : 70
        let multiLimit = isGsm7 ? 153 : 67
        let encoding: SmsEncoding = isGsm7 ? .gsm7 : .ucs2
        let count = text.count
        guard count > singleLimit else {
            return SmsSegmentMetrics(encoding: encoding, segmentCount: 1, remainingInSegment: singleLimit - count)
        }
        let segments = Int(ceil(Double(count) / Double(multiLimit)))
        return SmsSegmentMetrics(encoding: encoding, segmentCount: segments, remainingInSegment: segments * multiLimit - count)
    }

    private static let gsm7ExtraScalars: Set<UInt32> = [
        0x00A3, 0x00A5, 0x00E8, 0x00E9, 0x00F9, 0x00EC, 0x00F2, 0x00C7,
        0x00D8, 0x00F8, 0x00C5, 0x00E5, 0x00C6, 0x00E6, 0x00DF, 0x00C9,
        0x00A4, 0x00A1, 0x00C4, 0x00D6, 0x00D1, 0x00DC, 0x00A7, 0x00BF,
        0x00E4, 0x00F6, 0x00F1, 0x00FC, 0x00E0, 0x20AC,
    ]
}
