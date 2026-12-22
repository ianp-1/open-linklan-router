import SwiftUI
import XCTest
@testable import OpenLinklan

final class FeatureViewsAndHelpersTests: XCTestCase {
    func testLpaParserAndAtDenylist() {
        let parsed = ParsedLpaCode.parse("LPA:1$smdp.example$MATCH-123$1.2.3$1")
        XCTAssertTrue(parsed.valid)
        XCTAssertEqual(parsed.smdp, "smdp.example")
        XCTAssertEqual(parsed.matchingId, "MATCH-123")
        XCTAssertEqual(parsed.oid, "1.2.3")
        XCTAssertTrue(parsed.ccRequired)

        let eidTrailing = ParsedLpaCode.parse("LPA:1$smdp.example$")
        XCTAssertTrue(eidTrailing.valid)
        XCTAssertEqual(eidTrailing.smdp, "smdp.example")
        XCTAssertEqual(eidTrailing.matchingId, "")
        XCTAssertNil(eidTrailing.oid)
        XCTAssertFalse(eidTrailing.ccRequired)

        let eidShort = ParsedLpaCode.parse("LPA:1$smdp.example")
        XCTAssertTrue(eidShort.valid)
        XCTAssertEqual(eidShort.smdp, "smdp.example")
        XCTAssertEqual(eidShort.matchingId, "")

        let eidOidCc = ParsedLpaCode.parse("LPA:1$smdp.example$$1.2.3$1")
        XCTAssertTrue(eidOidCc.valid)
        XCTAssertEqual(eidOidCc.smdp, "smdp.example")
        XCTAssertEqual(eidOidCc.matchingId, "")
        XCTAssertEqual(eidOidCc.oid, "1.2.3")
        XCTAssertTrue(eidOidCc.ccRequired)

        let bare = ParsedLpaCode.parse("1$smdp.example$MATCH-123")
        XCTAssertTrue(bare.valid)
        XCTAssertEqual(bare.smdp, "smdp.example")
        XCTAssertEqual(bare.matchingId, "MATCH-123")
        XCTAssertNil(bare.oid)
        XCTAssertFalse(bare.ccRequired)

        XCTAssertFalse(ParsedLpaCode.parse("LPA:1$").valid)
        XCTAssertFalse(ParsedLpaCode.parse("LPA:1$$MATCH").valid)
        XCTAssertFalse(ParsedLpaCode.parse("1$").valid)
        XCTAssertFalse(ParsedLpaCode.parse("1$$MATCH").valid)
        XCTAssertFalse(ParsedLpaCode.parse("2$smdp.example$M").valid)
        XCTAssertFalse(ParsedLpaCode.parse("https://example.com").valid)
        XCTAssertTrue(AtCommandGuard.isDenylisted("at+egmr=1,7,\"1234\""))
        XCTAssertTrue(AtCommandGuard.isDenylisted("AT+WIFIPA=1"))
        XCTAssertFalse(AtCommandGuard.isDenylisted("AT+E5GOPT?"))
    }

    func testSmdpClientHeadersExecutionStatusNotificationAndProfileMetadata() async throws {
        let requests = Locked<[(URLRequest, Data)]>([])
        let mode = Locked<String>("success")
        MockURLProtocol.setHandler(forHost: "smdp.example") { request in
            requests.withLock { $0.append((request, Self.readBody(request))) }
            let current = mode.current
            if current == "failed" {
                let err = #"{"header":{"functionExecutionStatus":{"status":"Failed","statusCodeData":{"subjectCode":"8.2.6","reasonCode":"3.8","subjectIdentifier":"matchingId","message":"Activation code already used"}}}}"#
                return (httpResponse(request.url!), Data(err.utf8))
            }
            if current == "expired" {
                let err = #"{"header":{"functionExecutionStatus":{"status":"Expired","statusCodeData":{"subjectCode":"8.8.1","reasonCode":"3.1","subjectIdentifier":"transactionId","message":"Session expired"}}}}"#
                return (httpResponse(request.url!), Data(err.utf8))
            }
            if current == "warning_b64" {
                let body = #"{"header":{"functionExecutionStatus":{"status":"Executed-WithWarning"}},"transactionId":"0011","profileMetadata":"vyUKWwo=","smdpSigned2":"MA==","smdpSignature2":"XzccAA==","smdpCertificate":"MA=="}"#
                return (httpResponse(request.url!), Data(body.utf8))
            }
            if current == "legacy_obj" {
                let body = #"{"transactionId":"0011","profileMetadata":{"iccid":"8901...1234"},"smdpSigned2":"MA==","smdpSignature2":"XzccAA==","smdpCertificate":"MA=="}"#
                return (httpResponse(request.url!), Data(body.utf8))
            }
            if current == "legacy_pk" {
                let body = #"{"header":{"functionExecutionStatus":{"status":"Executed-Success"}},"transactionId":"0011","serverSigned1":"MA==","serverSignature1":"XzcA","euiccCiPkIdToBeUsed":"BAE=","serverCertificate":"MA=="}"#
                return (httpResponse(request.url!), Data(body.utf8))
            }
            if current == "notify" {
                return (httpResponse(request.url!), Data(#"{"header":{"functionExecutionStatus":{"status":"Executed-Success"}}}"#.utf8))
            }
            let body = #"{"header":{"functionExecutionStatus":{"status":"Executed-Success"}},"transactionId":"0011","serverSigned1":"MA==","serverSignature1":"XzcA","euiccCiPKIdToBeUsed":"BAA=","serverCertificate":"MA=="}"#
            return (httpResponse(request.url!), Data(body.utf8))
        }
        defer { MockURLProtocol.removeHandler(forHost: "smdp.example") }

        let client = SmdpClient(protocolClasses: [MockURLProtocol.self])
        let initResp = try await client.initiateAuthentication(
            smdpHost: "smdp.example",
            req: SmdpInitiateAuthRequest(euiccChallenge: "AQ==", euiccInfo1: "Ag==", smdpAddress: "smdp.example")
        )
        XCTAssertEqual(initResp.euiccCiPkIdToBeUsed, "BAA=")
        let encodedInit = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(initResp)) as? [String: String])
        XCTAssertEqual(encodedInit["euiccCiPKIdToBeUsed"], "BAA=")
        XCTAssertNil(encodedInit["euiccCiPkIdToBeUsed"])
        let firstReq = try XCTUnwrap(requests.current.first?.0)
        XCTAssertEqual(firstReq.value(forHTTPHeaderField: "X-Admin-Protocol"), "gsma/rsp/v2.2.2")
        XCTAssertEqual(firstReq.value(forHTTPHeaderField: "User-Agent"), "gsma-rsp-lpad")
        XCTAssertEqual(firstReq.value(forHTTPHeaderField: "Content-Type"), "application/json")
        XCTAssertEqual(firstReq.value(forHTTPHeaderField: "Accept"), "application/json")

        mode.withLock { $0 = "legacy_pk" }
        let legacyInitResp = try await client.initiateAuthentication(
            smdpHost: "smdp.example",
            req: SmdpInitiateAuthRequest(euiccChallenge: "AQ==", euiccInfo1: "Ag==", smdpAddress: "smdp.example")
        )
        XCTAssertEqual(legacyInitResp.euiccCiPkIdToBeUsed, "BAE=")

        mode.withLock { $0 = "failed" }
        do {
            _ = try await client.initiateAuthentication(
                smdpHost: "smdp.example",
                req: SmdpInitiateAuthRequest(euiccChallenge: "AQ==", euiccInfo1: "Ag==", smdpAddress: "smdp.example")
            )
            XCTFail("Expected HTTP 200 Failed status to throw")
        } catch let error as SmdpError {
            let desc = error.errorDescription ?? ""
            XCTAssertTrue(desc.contains("Failed"))
            XCTAssertTrue(desc.contains("8.2.6"))
            XCTAssertTrue(desc.contains("3.8"))
            XCTAssertTrue(desc.contains("matchingId"))
            XCTAssertTrue(desc.contains("Activation code already used"))
        }

        mode.withLock { $0 = "expired" }
        do {
            _ = try await client.getBoundProfilePackage(
                smdpHost: "smdp.example",
                req: SmdpGetBppRequest(transactionId: "0011", prepareDownloadResponse: "AA==")
            )
            XCTFail("Expected HTTP 200 Expired status to throw")
        } catch let error as SmdpError {
            XCTAssertTrue((error.errorDescription ?? "").contains("Expired"))
            XCTAssertTrue((error.errorDescription ?? "").contains("8.8.1"))
        }

        mode.withLock { $0 = "warning_b64" }
        let warnResp = try await client.authenticateClient(
            smdpHost: "smdp.example",
            req: SmdpAuthenticateClientRequest(transactionId: "0011", authenticateServerResponse: "AA==")
        )
        XCTAssertEqual(warnResp.profileMetadata, "vyUKWwo=")

        mode.withLock { $0 = "legacy_obj" }
        let legacyResp = try await client.authenticateClient(
            smdpHost: "smdp.example",
            req: SmdpAuthenticateClientRequest(transactionId: "0011", authenticateServerResponse: "AA==")
        )
        XCTAssertNil(legacyResp.profileMetadata)

        mode.withLock { $0 = "notify" }
        try await client.handleNotification(smdpHost: "smdp.example", pendingNotification: "vycA \n\tAA==")
        let notifyEntry = try XCTUnwrap(requests.current.last)
        XCTAssertEqual(notifyEntry.0.url?.path, "/gsma/rsp2/es9plus/handleNotification")
        XCTAssertEqual(notifyEntry.0.value(forHTTPHeaderField: "X-Admin-Protocol"), "gsma/rsp/v2.2.2")
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: notifyEntry.1) as? [String: String])
        XCTAssertEqual(json["pendingNotification"], "vycAAA==")
    }

    func testSmdpSigned2ConfirmationCodeBerTlvAndHashCcWhitespace() {
        // 30 { 80 02 01 02, 01 01 FF, 5F 49 01 AA }
        let ccTrue = Data([0x30, 0x0B, 0x80, 0x02, 0x01, 0x02, 0x01, 0x01, 0xFF, 0x5F, 0x49, 0x01, 0xAA]).base64EncodedString()
        XCTAssertTrue(SmdpClient.smdpSigned2RequiresConfirmationCode(ccTrue))

        // Whitespace + 2-byte tag preceding 0x01
        let spaced = "  " + String(ccTrue.prefix(4)) + "\n\t" + String(ccTrue.dropFirst(4)) + " "
        XCTAssertTrue(SmdpClient.smdpSigned2RequiresConfirmationCode(spaced))

        let ccFalse = Data([0x30, 0x07, 0x80, 0x02, 0x01, 0x02, 0x01, 0x01, 0x00]).base64EncodedString()
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(ccFalse))

        // Long-form BER-TLV length (0x81 0x85 = 133 bytes) with 0x5F49 before 0x01=0x01
        let padded = [UInt8](repeating: 0xAA, count: 127)
        var longBytes: [UInt8] = [0x30, 0x81, 0x85, 0x5F, 0x49, 0x7F]
        longBytes.append(contentsOf: padded)
        longBytes.append(contentsOf: [0x01, 0x01, 0x01])
        XCTAssertTrue(SmdpClient.smdpSigned2RequiresConfirmationCode(Data(longBytes).base64EncodedString()))

        // Malformed / missing / truncated inputs never crash
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(""))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode("!!!not-base64!!!"))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x30, 0x80, 0x01, 0x01, 0xFF]).base64EncodedString()))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x30, 0x05, 0x01, 0x01, 0xFF]).base64EncodedString()))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x31, 0x03, 0x01, 0x01, 0xFF]).base64EncodedString()))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x30, 0x02, 0x01, 0x00]).base64EncodedString()))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x30, 0x03, 0x5F, 0x49]).base64EncodedString()))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x30, 0x02, 0x5F, 0x49]).base64EncodedString()))
        XCTAssertFalse(SmdpClient.smdpSigned2RequiresConfirmationCode(Data([0x30, 0x04, 0x80, 0x02, 0x01, 0x02]).base64EncodedString()))

        let h1 = SmdpClient.computeHashCc(confirmationCode: "1234-CONF", transactionIdHex: "0000000000000001")
        let h2 = SmdpClient.computeHashCc(confirmationCode: "1234-CONF", transactionIdHex: "0000 0000\n\t0000 0001")
        XCTAssertEqual(h1?.count, 64)
        XCTAssertEqual(h1, h2)
        XCTAssertEqual(
            SmdpClient.computeHashCc(confirmationCode: "1234-CONF", transactionIdHex: "1"),
            SmdpClient.computeHashCc(confirmationCode: "1234-CONF", transactionIdHex: "01")
        )
        XCTAssertNil(SmdpClient.computeHashCc(confirmationCode: "1234-CONF", transactionIdHex: "   "))
    }

    func testDemoStateStoreDisableEsimAndSlotSwitchKeepsEuiccPresent() async throws {
        let store = DemoStateStore()
        let firstIccid = await store.euicc.profiles[0].iccid
        let secondIccid = await store.euicc.profiles[1].iccid
        _ = await store.enableEsim(iccid: firstIccid)
        let disabledResp = await store.disableEsim(iccid: firstIccid)
        XCTAssertTrue(disabledResp.ok)
        let euicc = await store.euicc
        XCTAssertFalse(euicc.singleFlightLocked)
        XCTAssertEqual(euicc.profiles.first(where: { $0.iccid == firstIccid })?.state, .disabled)
        XCTAssertEqual(euicc.profiles.first(where: { $0.iccid == secondIccid })?.state, .disabled)

        let slot0 = await store.setSimSlot(0)
        XCTAssertEqual(slot0.slot, 0)
        XCTAssertTrue(slot0.euiccPresent)

        let demoClient = AgentClient(demoMode: true)
        let clientResp = try await demoClient.disableEsimProfile(iccid: firstIccid)
        XCTAssertTrue(clientResp.ok)
        let after = try await demoClient.fetchEuicc()
        XCTAssertEqual(after.profiles.first(where: { $0.iccid == firstIccid })?.state, .disabled)
    }

    private static func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buf = [UInt8](repeating: 0, count: 1024)
        while stream.hasBytesAvailable {
            let count = stream.read(&buf, maxLength: buf.count)
            if count <= 0 { break }
            data.append(buf, count: count)
        }
        return data
    }

    @MainActor
    func testWifiQrPayloadEscapingAndCoreImageRoundTrip() throws {
        let wpa2 = WifiQrPayload.build(ssid: "Linklan;Test:5G", passphrase: "pass\"word,1", hidden: true, securityType: .wpa2)
        XCTAssertEqual(wpa2, "WIFI:T:WPA;S:Linklan\\;Test\\:5G;P:pass\\\"word\\,1;H:true;;")
        let image = try XCTUnwrap(QrCodeView.generateImage(from: wpa2))
        let pngData = try XCTUnwrap(image.pngData())
        XCTAssertEqual(QrImageDecoder.decodeString(fromImageData: pngData), wpa2)

        let transition = WifiQrPayload.build(ssid: "Linklan", passphrase: "Password123", hidden: false, securityType: .wpa2Wpa3)
        XCTAssertEqual(transition, "WIFI:T:WPA;S:Linklan;P:Password123;H:false;;")

        let wpa3 = WifiQrPayload.build(ssid: "Linklan5G", passphrase: "Password123", hidden: false, securityType: .wpa3)
        XCTAssertEqual(wpa3, "WIFI:T:SAE;S:Linklan5G;P:Password123;H:false;;")

        let open = WifiQrPayload.build(ssid: "Guest;Net", passphrase: "", hidden: false, securityType: .open)
        XCTAssertEqual(open, "WIFI:T:nopass;S:Guest\\;Net;H:false;;")
    }

    func testSoftApOptionsAndValidation() {
        XCTAssertEqual(SoftApOptions.validChannels(for: .band24Ghz), [0] + Array(1...13))
        XCTAssertEqual(SoftApOptions.validChannels(for: .band5Ghz), [0, 36, 40, 44, 48, 149, 153, 157, 161])
        XCTAssertEqual(SoftApOptions.validChannels(for: .dual), [0] + Array(1...13) + [36, 40, 44, 48, 149, 153, 157, 161])

        XCTAssertFalse(SoftApOptions.availableChannelWidths(for: .band24Ghz).contains(.mhz80))
        XCTAssertTrue(SoftApOptions.availableChannelWidths(for: .band5Ghz).contains(.mhz80))
        XCTAssertTrue(SoftApOptions.availableChannelWidths(for: .dual).contains(.mhz80))

        XCTAssertFalse(SoftApOptions.availableHwModes(for: .band24Ghz).contains(.mode11ac))
        XCTAssertTrue(SoftApOptions.availableHwModes(for: .band5Ghz).contains(.mode11ac))
        XCTAssertTrue(SoftApOptions.availableHwModes(for: .dual).contains(.mode11ac))

        XCTAssertNil(SoftApOptions.passphraseError(passphrase: "", securityType: .open, hasExistingPassphrase: false))
        XCTAssertNil(SoftApOptions.passphraseError(passphrase: "", securityType: .wpa2, hasExistingPassphrase: true))
        XCTAssertNotNil(SoftApOptions.passphraseError(passphrase: "", securityType: .wpa3, hasExistingPassphrase: false))
        XCTAssertNotNil(SoftApOptions.passphraseError(passphrase: "short", securityType: .wpa2, hasExistingPassphrase: true))
        XCTAssertNotNil(SoftApOptions.passphraseError(passphrase: "pass😀word", securityType: .wpa2, hasExistingPassphrase: true))
        XCTAssertNil(SoftApOptions.passphraseError(passphrase: "ValidPass123", securityType: .wpa3, hasExistingPassphrase: false))

        XCTAssertNotNil(SoftApOptions.ssidError(""))
        XCTAssertNotNil(SoftApOptions.ssidError(String(repeating: "A", count: 33)))
        XCTAssertNil(SoftApOptions.ssidError("OpenLinklan"))
        XCTAssertEqual(SoftApOptions.channelLabel(0), "Auto")
        XCTAssertEqual(SoftApOptions.autoShutdownLabel(0), "Off")
    }

    func testSmsSegmentMetricsGsm7AndUcs2() {
        let gsmSingle = SmsSegmentMetrics.measure(String(repeating: "A", count: 160))
        XCTAssertEqual(gsmSingle.encoding, .gsm7)
        XCTAssertEqual(gsmSingle.segmentCount, 1)

        let gsmMulti = SmsSegmentMetrics.measure(String(repeating: "A", count: 161))
        XCTAssertEqual(gsmMulti.encoding, .gsm7)
        XCTAssertEqual(gsmMulti.segmentCount, 2)

        let ucs2Single = SmsSegmentMetrics.measure("Hello 你好")
        XCTAssertEqual(ucs2Single.encoding, .ucs2)
        XCTAssertEqual(ucs2Single.segmentCount, 1)
    }

    @MainActor
    func testDemoModeAllEndpointsAndSessionNavigation() async throws {
        let session = AppSession(demoMode: true)
        XCTAssertTrue(session.isDemoMode)

        session.handleDeepLink(URL(string: "openlinklan://sms/thr_001")!)
        XCTAssertEqual(session.selectedTab, .internet)
        XCTAssertEqual(session.internetSubTab, .smsInbox)
        XCTAssertEqual(session.pendingSmsThreadId, "thr_001")

        session.openSettings(.batteryThermals)
        XCTAssertEqual(session.selectedTab, .settings)
        XCTAssertEqual(session.settingsPath, [.batteryThermals])

        let client = session.client
        _ = try await client.setSimSlot(1)
        let euicc = try await client.fetchEuicc()
        XCTAssertEqual(euicc.slot, 1)
        let bands = try await client.setModemBands(SetModemBandsRequest(lteBands: [1, 3], nrBands: [78]))
        XCTAssertEqual(bands.nrBands.filter(\.enabled).map(\.band), [78])
        let sent = try await client.sendSms(SendSmsRequest(recipient: "+15550199", body: "Test 123", slot: 1))
        XCTAssertEqual(sent.deliveryStatus, .sent)
        let afterRead = try await client.markSmsRead(threadId: "thr_001")
        XCTAssertEqual(afterRead.totalUnread, 0)
        XCTAssertEqual(afterRead.threads.first(where: { $0.threadId == "thr_001" })?.unreadCount, 0)
        let blocked = try await client.setClientBlocked(id: "cli_wifi_02", blocked: true)
        XCTAssertTrue(blocked.blocked)
        let charging = try await client.updatePowerCharging(PowerChargingUpdateRequest(enableSc: true, scTuisoc: 85, scIbatLimit: nil))
        XCTAssertEqual(charging.scTuisoc, 85)

        let lcd = try await client.updateLcdSettings(LcdSettingsUpdateRequest(otpOverlayEnabled: false, stealth: true, brightness: 80, screenTimeoutS: 30))
        XCTAssertTrue(lcd.stealth)
        XCTAssertFalse(lcd.otpOverlayEnabled)

        let otaCheck = try await client.checkOta(channel: .beta)
        XCTAssertTrue(otaCheck.updateAvailable)
        let otaApplied = try await client.applyOta(OtaApplyRequest(channel: .beta, version: "1.1.0-beta.1", buildSeq: 43))
        XCTAssertTrue(otaApplied.trialActive)
        let sched = try await client.updateScheduler(SchedulerUpdateRequest(nightlyRebootEnabled: true, nightlyRebootTime: "03:30", timezone: "UTC"))
        XCTAssertEqual(sched.nightlyRebootTime, "03:30")
        XCTAssertEqual(SmdpClient.computeHashCc(confirmationCode: "1234-CONF", transactionIdHex: "0000000000000001")?.count, 64)

        _ = RootShellView(session: session)
    }

    func testTelemetryEventLayoutNumberingAndLaneStaggering() {
        let base = Date(timeIntervalSince1970: 1_700_000_000)
        func sample(_ offset: TimeInterval, marker: String? = nil) -> TelemetrySample {
            TelemetrySample(
                timestamp: base.addingTimeInterval(offset),
                dlMbps: 100,
                ulMbps: 20,
                rsrp: -85,
                sinr: 15,
                signalQuality: .good,
                caSummary: "n78",
                primaryBand: "n78",
                eventMarker: marker
            )
        }

        XCTAssertTrue(TelemetryEventLayout.buildMarkers(from: []).isEmpty)
        XCTAssertTrue(TelemetryEventLayout.buildMarkers(from: [sample(0), sample(10, marker: "   ")]).isEmpty)

        let spaced = TelemetryEventLayout.buildMarkers(from: [
            sample(0),
            sample(45, marker: "CA active (+n41)"),
            sample(12, marker: "Band handoff n78"),
            sample(119),
        ])
        XCTAssertEqual(spaced.map(\.index), [1, 2])
        XCTAssertEqual(spaced.map(\.label), ["Band handoff n78", "CA active (+n41)"])
        XCTAssertEqual(spaced.map(\.lane), [0, 0])

        let clustered = TelemetryEventLayout.buildMarkers(from: [
            sample(0),
            sample(10, marker: "First"),
            sample(14, marker: "Second"),
            sample(18, marker: "Third"),
            sample(40, marker: "Cleared"),
            sample(100),
        ])
        XCTAssertEqual(clustered.map(\.index), [1, 2, 3, 4])
        XCTAssertEqual(clustered.map(\.lane), [0, 1, 2, 0])
    }

    @MainActor
    func testThermalGovernorBadgeLogicAndAlertPresetHelpers() {
        var gov = DemoFixtures.thermalGovernor
        gov.stage = .stage1
        gov.chargingPaused = true
        gov.nrScgShed = false
        gov.lcdDimmed = false

        var capped = DemoFixtures.charging
        capped.chargingState = .capped
        capped.enableSc = true
        capped.scTuisoc = 50
        XCTAssertEqual(
            ThermalGovernorCard.mitigationBadges(governor: gov, charging: capped),
            [ThermalMitigationBadge(label: "Charging Paused", tone: .warn)]
        )

        var activeCharging = capped
        activeCharging.chargingState = .charging
        XCTAssertEqual(
            ThermalGovernorCard.mitigationBadges(governor: gov, charging: activeCharging),
            [ThermalMitigationBadge(label: "Charge Cap 50%", tone: .warn)]
        )

        var discharging = capped
        discharging.chargingState = .discharging
        XCTAssertTrue(ThermalGovernorCard.mitigationBadges(governor: gov, charging: discharging).isEmpty)

        var thermalOverrideCharging = capped
        thermalOverrideCharging.chargingState = .charging
        thermalOverrideCharging.scTuisoc = 80
        thermalOverrideCharging.thermalCapActive = true
        XCTAssertEqual(
            ThermalGovernorCard.mitigationBadges(governor: gov, charging: thermalOverrideCharging),
            [ThermalMitigationBadge(label: "Charge Cap 50%", tone: .warn)]
        )

        var thermalOverrideCappedOff = capped
        thermalOverrideCappedOff.chargingState = .capped
        thermalOverrideCappedOff.enableSc = false
        thermalOverrideCappedOff.scTuisoc = 100
        thermalOverrideCappedOff.thermalCapActive = true
        XCTAssertEqual(
            ThermalGovernorCard.mitigationBadges(governor: gov, charging: thermalOverrideCappedOff),
            [ThermalMitigationBadge(label: "Charging Paused", tone: .warn)]
        )

        XCTAssertEqual(RouterAlertPreset.detect(for: RouterAlertPreset.essentialEvents), .essential)
        XCTAssertEqual(RouterAlertPreset.detect(for: RouterAlertKind.allKnown), .all)
        XCTAssertEqual(RouterAlertPreset.detect(for: [.wanFailover, .lowBattery]), .custom)
        XCTAssertEqual(RouterAlertPreset.formatCooldown("300"), "5m")
        XCTAssertEqual(RouterAlertPreset.formatCooldown("3600"), "1h")
        XCTAssertEqual(RouterAlertPreset.formatCooldown("45"), "45s")
        XCTAssertEqual(RouterAlertPreset.summarizeSinks([]), "None selected")
        XCTAssertEqual(RouterAlertPreset.summarizeSinks(["ntfy", "webhook", "web_push"]), "ntfy, Webhook +1")

        XCTAssertEqual(ConfigBackupDocument.parse(jsonString: ""), .failure(.emptyInput))
        XCTAssertEqual(
            ConfigBackupDocument.parse(jsonString: #"{"schema_version":2,"snapshot":{}}"#),
            .failure(.unsupportedSchemaVersion(2))
        )
        XCTAssertEqual(
            ConfigBackupDocument.parse(jsonString: #"{"schema_version":1}"#),
            .failure(.missingSnapshot)
        )
    }
}
