import XCTest
@testable import OpenLinklan

final class ContractDecodingTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()

    func testDecodeAllCoreFixtures() throws {
        let status = try decoder.decode(RouterStatus.self, from: TestFixtures.data("status.json"))
        XCTAssertEqual(status.deviceName, "LA7-5G")
        XCTAssertEqual(status.simSlot, 1)
        XCTAssertEqual(status.signalQuality, .strong)
        XCTAssertEqual(status.scTuisoc, 80)

        let health = try decoder.decode(HealthStatus.self, from: TestFixtures.data("health.json"))
        XCTAssertEqual(health.status, .ok)
        XCTAssertEqual(health.buildSeq, 42)
        XCTAssertTrue(health.rildConnected)

        let history = try decoder.decode(TelemetryHistory.self, from: TestFixtures.data("telemetry-history.json"))
        XCTAssertEqual(history.capacity, 120)
        XCTAssertFalse(history.samples.isEmpty)

        let diag = try decoder.decode(DiagnosticsBundle.self, from: TestFixtures.data("diagnostics-bundle.json"))
        XCTAssertTrue(diag.redacted)
        XCTAssertEqual(diag.routerModel, "LA7-5G")

        let obs = try decoder.decode(ObservabilityStatus.self, from: TestFixtures.data("observability.json"))
        XCTAssertTrue(obs.enabled)
        XCTAssertEqual(obs.serviceName, "linklan-agent")
        XCTAssertEqual(obs.logLevel, .debug)

        let bootstrap = try decoder.decode(BootstrapSnapshot.self, from: TestFixtures.data("bootstrap.json"))
        XCTAssertEqual(bootstrap.status.deviceName, "LA7-5G")
        XCTAssertEqual(bootstrap.clients.totalCount, 3)
        XCTAssertEqual(bootstrap.thermals.zones.count, 8)
        XCTAssertEqual(bootstrap.ota.trialStatus, .idle)
        XCTAssertTrue(bootstrap.lcd.otpOverlayEnabled)
    }

    func testDecodeModemEsimAndSmsFixtures() throws {
        let simSlot = try decoder.decode(SimSlotStatus.self, from: TestFixtures.data("modem-sim-slot.json"))
        XCTAssertEqual(simSlot.slot, 1)
        XCTAssertEqual(simSlot.activeSlotLabel, "euicc_1")

        let euicc = try decoder.decode(EuiccInfo.self, from: TestFixtures.data("esim-euicc.json"))
        XCTAssertEqual(euicc.slot, 1)
        XCTAssertEqual(euicc.profiles.count, 2)
        XCTAssertEqual(euicc.profiles.first?.state, .enabled)

        let notifications = try decoder.decode(EsimNotificationsResponse.self, from: TestFixtures.data("esim-notifications.json"))
        XCTAssertEqual(notifications.notifications.first?.eventTag, "BF2B")

        let bands = try decoder.decode(ModemBandsState.self, from: TestFixtures.data("modem-bands.json"))
        XCTAssertEqual(bands.lteBands.count, 6)
        XCTAssertEqual(bands.nrBands.count, 5)

        let apns = try decoder.decode(ApnListResponse.self, from: TestFixtures.data("modem-apns.json"))
        XCTAssertEqual(apns.apns.count, 2)

        let plmn = try decoder.decode(PlmnScanResponse.self, from: TestFixtures.data("modem-plmn-scan.json"))
        XCTAssertEqual(plmn.networks.count, 3)

        XCTAssertTrue(try decoder.decode(AtCommandResponse.self, from: TestFixtures.data("modem-at.json")).ok)

        let sms = try decoder.decode(SmsThreadsResponse.self, from: TestFixtures.data("sms-threads.json"))
        XCTAssertEqual(sms.totalUnread, 1)
        XCTAssertEqual(sms.threads.first?.latestOtpCode, "482910")

        let forwarding = try decoder.decode(SmsForwardingConfig.self, from: TestFixtures.data("sms-forwarding.json"))
        XCTAssertTrue(forwarding.sinks.bark.enabled)
    }

    func testDecodeClientsServicesAndSettingsFixtures() throws {
        let clients = try decoder.decode(ClientsResponse.self, from: TestFixtures.data("clients.json"))
        XCTAssertEqual(clients.totalCount, 3)
        XCTAssertNil(clients.clients.first?.rxMbps)
        XCTAssertEqual(clients.clients.last?.connection, .wifi5g)
        XCTAssertEqual(clients.clients.first?.vendor, "Apple")
        XCTAssertEqual(clients.clients.first?.icon, "macbook")
        XCTAssertEqual(clients.clients.last?.icon, "ipad")
        XCTAssertEqual(clients.clients.last?.macRandomized, true)

        let softap = try decoder.decode(SoftApConfig.self, from: TestFixtures.data("wifi-softap.json"))
        XCTAssertEqual(softap.band, .band5Ghz)
        XCTAssertEqual(softap.channel, 149)
        XCTAssertEqual(softap.securityType, .wpa2)
        XCTAssertEqual(softap.passphraseMasked, "Test••••••••123")
        XCTAssertFalse(softap.apIsolate)
        XCTAssertEqual(softap.autoShutdownMinutes, 0)
        XCTAssertEqual(softap.txPower, .normal)
        XCTAssertTrue(softap.txPowerSupported)
        XCTAssertEqual(softap.txPowerDbm, 18)
        XCTAssertEqual(softap.channelWidth, .auto)
        XCTAssertEqual(softap.hwMode, .auto)
        XCTAssertEqual(softap.countryCode, "US")

        let encoder = ContractDateCodec.makeEncoder()
        let updateReq = SoftApUpdateRequest(
            enabled: false,
            ssid: "RouterNet",
            passphrase: nil,
            securityType: .wpa3,
            band: .band24Ghz,
            channel: 0,
            hidden: true,
            maxClients: 8,
            apIsolate: true,
            autoShutdownMinutes: 30,
            txPower: .max,
            channelWidth: .mhz40,
            hwMode: .mode11ax,
            countryCode: "DE"
        )
        let encodedObj = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(updateReq)) as? [String: Any])
        XCTAssertEqual(encodedObj["enabled"] as? Bool, false)
        XCTAssertNil(encodedObj["passphrase"])
        XCTAssertEqual(encodedObj["security_type"] as? String, "wpa3")
        XCTAssertEqual(encodedObj["channel"] as? Int, 0)
        XCTAssertEqual(encodedObj["ap_isolate"] as? Bool, true)
        XCTAssertEqual(encodedObj["auto_shutdown_minutes"] as? Int, 30)
        XCTAssertEqual(encodedObj["tx_power"] as? String, "max")
        XCTAssertEqual(encodedObj["channel_width"] as? String, "40mhz")
        XCTAssertEqual(encodedObj["hw_mode"] as? String, "11ax")
        XCTAssertEqual(encodedObj["country_code"] as? String, "DE")

        let tailscale = try decoder.decode(TailscaleStatus.self, from: TestFixtures.data("services-tailscale.json"))
        XCTAssertEqual(tailscale.state, .running)
        XCTAssertTrue(tailscale.tetherOffloadDisabled)
        XCTAssertEqual(tailscale.tailnetName, "tailnet.example.ts.net")
        XCTAssertEqual(tailscale.peers.count, 5)
        XCTAssertEqual(tailscale.peers.first?.isExitNode, true)

        XCTAssertEqual(try decoder.decode(DohStatus.self, from: TestFixtures.data("services-doh.json")).provider, .cloudflare)
        XCTAssertEqual(try decoder.decode(TrafficSummary.self, from: TestFixtures.data("traffic.json")).interfaces.count, 4)
        XCTAssertEqual(try decoder.decode(SchedulerConfig.self, from: TestFixtures.data("services-scheduler.json")).nightlyRebootTime, "04:00")
        XCTAssertEqual(try decoder.decode(PowerChargingStatus.self, from: TestFixtures.data("power-charging.json")).scTuisoc, 80)

        let thermals = try decoder.decode(PowerThermalsStatus.self, from: TestFixtures.data("power-thermals.json"))
        XCTAssertEqual(thermals.zones.count, 8)
        XCTAssertEqual(thermals.overallSeverity, .normal)

        XCTAssertEqual(try decoder.decode(DebloatStatus.self, from: TestFixtures.data("system-debloat.json")).presets.count, 2)
        let otaStatus = try decoder.decode(OtaStatus.self, from: TestFixtures.data("ota-status.json"))
        XCTAssertEqual(otaStatus.trialStatus, .idle)
        XCTAssertNil(otaStatus.progress)
        let otaWithProgJson = #"{"active_slot":"a","channel":"beta","current_version":"1.0.0","current_build_seq":1,"pending_version":"1.0.1","trial_active":true,"trial_seconds_remaining":55,"trial_status":"running","boot_stub_version":1,"min_boot_stub_version":1,"boot_stub_update_required":false,"last_rollback_reason":null,"progress":{"phase":"downloading","percent":42,"bytes_downloaded":2000000,"total_bytes":4800000,"target_version":"1.0.1","detail":"Downloading firmware"}}"#
        let otaWithProg = try decoder.decode(OtaStatus.self, from: Data(otaWithProgJson.utf8))
        XCTAssertEqual(otaWithProg.progress?.phase, .downloading)
        XCTAssertEqual(otaWithProg.progress?.percent, 42)
        XCTAssertEqual(otaWithProg.progress?.bytesDownloaded, 2_000_000)
        XCTAssertEqual(otaWithProg.progress?.totalBytes, 4_800_000)
        XCTAssertTrue(try decoder.decode(LcdSettings.self, from: TestFixtures.data("lcd-settings.json")).otpOverlayEnabled)
    }

    func testUnknownEnumFallbacks() throws {
        struct UnknownPayload: Decodable {
            let signalQuality: SignalQuality
            let stockLcdMode: StockLcdMode
            let esimProfileState: EsimProfileState
            let esimProfileClass: EsimProfileClass
            let esimDownloadPhase: EsimDownloadPhase
            let clientConnection: ClientConnection
            let clientCategory: ClientCategory
            let otaTrialStatus: OtaTrialStatus
            let thermalSeverity: ThermalSeverity
            let smsDeliveryStatus: SmsDeliveryStatus
            let nrMode: NrMode
            let dohProvider: DohProvider
            let tailscaleState: TailscaleState
        }

        let decoded = try decoder.decode(UnknownPayload.self, from: TestFixtures.data("unknown-enum-fallback.json"))
        XCTAssertEqual(decoded.signalQuality, .unknown("ultra_5g_future"))
        XCTAssertEqual(decoded.stockLcdMode, .unknown("eink_future"))
        XCTAssertEqual(decoded.esimProfileState, .unknown("carrier_suspended"))
        XCTAssertEqual(decoded.esimProfileClass, .unknown("iot_m2m"))
        XCTAssertEqual(decoded.esimDownloadPhase, .unknown("verifying_signature"))
        XCTAssertEqual(decoded.clientConnection, .unknown("usb4_ethernet"))
        XCTAssertEqual(decoded.clientCategory, .unknown("wearable"))
        XCTAssertEqual(decoded.otaTrialStatus, .unknown("staged_awaiting_window"))
        XCTAssertEqual(decoded.thermalSeverity, .unknown("critical_throttle"))
        XCTAssertEqual(decoded.smsDeliveryStatus, .unknown("carrier_deferred"))
        XCTAssertEqual(decoded.nrMode, .unknown("nr_vonr_only"))
        XCTAssertEqual(decoded.dohProvider, .unknown("mullvad"))
        XCTAssertEqual(decoded.tailscaleState, .unknown("rekeying"))
    }

    func testDateFallbackAndSnapshotStaleness() {
        XCTAssertNotNil(ContractDateCodec.parseDate("2026-12-17T09:41:18.420Z"))
        XCTAssertNotNil(ContractDateCodec.parseDate("2026-12-17T09:41:18Z"))
        let snapshot = AppGroupSnapshot(
            updatedAt: Date(timeIntervalSinceNow: -61), carrierName: "TestCarrier 5G", networkMode: "5G NR SA",
            primaryBand: "n78", rsrp: -84, signalQuality: SignalQuality.strong.rawValue,
            dlMbps: 148.4, ulMbps: 32.1, batteryPct: 80, clientsCount: 3
        )
        XCTAssertTrue(snapshot.isStale())
    }

    func testDecodeWave2ModemCellularAndEsimSchemas() throws {
        let encoder = ContractDateCodec.makeEncoder()

        let plmnResp = try decoder.decode(
            PlmnSelectResponse.self,
            from: Data(#"{"ok":true,"mode":"manual","operator":"TestCarrier 5G","mcc_mnc":"00101"}"#.utf8)
        )
        XCTAssertTrue(plmnResp.ok)
        XCTAssertEqual(plmnResp.mode, .manual)
        XCTAssertEqual(plmnResp.operatorName, "TestCarrier 5G")
        XCTAssertEqual(plmnResp.mccMnc, "00101")

        let lockReq = CellLockRequest(rat: .gsm, arfcn: 512, pci: nil, lockMode: 0, gsm1900: true)
        let lockObj = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(lockReq)) as? [String: Any])
        XCTAssertEqual(lockObj["rat"] as? String, "GSM")
        XCTAssertNil(lockObj["pci"])
        XCTAssertEqual(lockObj["gsm1900"] as? Bool, true)

        let lockState = try decoder.decode(
            CellLockState.self,
            from: Data(#"{"locked":true,"rat":"UMTS","arfcn":10562,"pci":null,"lock_mode":0,"gsm1900":false}"#.utf8)
        )
        XCTAssertEqual(lockState.rat, .umts)
        XCTAssertEqual(lockState.gsm1900, false)

        let nrModes = try decoder.decode([NrMode].self, from: Data(#"["lte_umts","umts_only"]"#.utf8))
        XCTAssertEqual(nrModes, [.lteUmts, .umtsOnly])

        let apnJson = #"{"id":4,"name":"Work","apn":"corp.apn","protocol":"IPV4V6","roaming_protocol":"IP","type":"default","mtu":1400,"active":true,"user":"alice","has_password":true,"auth_type":2,"proxy":"10.0.0.2","port":8080,"mcc":"310","mnc":"410"}"#
        let apn = try decoder.decode(ApnProfile.self, from: Data(apnJson.utf8))
        XCTAssertEqual(apn.user, "alice")
        XCTAssertEqual(apn.hasPassword, true)
        XCTAssertEqual(apn.authType, 2)
        XCTAssertEqual(apn.proxy, "10.0.0.2")
        XCTAssertEqual(apn.port, 8080)
        XCTAssertEqual(apn.mcc, "310")
        XCTAssertEqual(apn.mnc, "410")

        let euiccJson = #"{"slot":1,"eid":"89049032000000000000000000009012","eid_masked":"8904...9012","single_flight_locked":false,"pending_notifications_count":1,"profiles":[],"euicc_info2":{"svn":"2.2.2","profile_version":"2.3.1","firmware_version":"1.4.0","pp_version":"2.1.0","sas_accreditation":"TEST-SAS","free_nvm_bytes":256000,"free_ram_bytes":32768,"ci_key_count":5,"raw_info1_hex":"BF20","raw_info2_hex":"BF22"}}"#
        let euicc = try decoder.decode(EuiccInfo.self, from: Data(euiccJson.utf8))
        XCTAssertEqual(euicc.pendingNotificationsCount, 1)
        XCTAssertEqual(euicc.euiccInfo2?.svn, "2.2.2")
        XCTAssertEqual(euicc.euiccInfo2?.freeNvmBytes, 256_000)
        XCTAssertEqual(euicc.euiccInfo2?.rawInfo1Hex, "BF20")
        XCTAssertEqual(euicc.euiccInfo2?.rawInfo2Hex, "BF22")

        let cancelResp = try decoder.decode(
            EsimDownloadCancelResponse.self,
            from: Data(#"{"cancelled":true,"message":"cancelled"}"#.utf8)
        )
        XCTAssertTrue(cancelResp.cancelled)
        XCTAssertEqual(cancelResp.message, "cancelled")

        let notif = try decoder.decode(EsimNotificationsResponse.self, from: TestFixtures.data("esim-notifications.json"))
        XCTAssertEqual(notif.notifications.first?.notificationAddress, "smdp.example.test")
        XCTAssertEqual(notif.notifications.first?.attempts, 1)

        var statusJson = try XCTUnwrap(JSONSerialization.jsonObject(with: TestFixtures.data("status.json")) as? [String: Any])
        statusJson["serving_pci"] = 142
        statusJson["serving_arfcn"] = 627264
        statusJson["serving_rat"] = 78
        statusJson["lte_rsrp"] = -91
        statusJson["lte_sinr"] = 11
        statusJson["nr_rsrp"] = -84
        statusJson["nr_sinr"] = 18
        let status = try decoder.decode(RouterStatus.self, from: JSONSerialization.data(withJSONObject: statusJson))
        XCTAssertEqual(status.servingPci, 142)
        XCTAssertEqual(status.servingArfcn, 627264)
        XCTAssertEqual(status.lteRsrp, -91)
        XCTAssertEqual(status.nrSinr, 18)
    }
}
