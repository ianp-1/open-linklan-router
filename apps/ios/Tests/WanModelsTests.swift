import XCTest
@testable import OpenLinklan

final class WanModelsTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()

    func testDecodeWanFixturesAndRoundTrip() throws {
        let wan = try decoder.decode(WanStatus.self, from: TestFixtures.data("wan.json"))
        XCTAssertEqual(wan.mode, .autoFailover)
        XCTAssertEqual(wan.priority, [.cellular, .ethernet, .wifi])
        XCTAssertEqual(wan.activeWan, .wifi)
        XCTAssertEqual(wan.activeIface, "wlan0")
        XCTAssertTrue(wan.failoverActive)
        XCTAssertTrue(wan.autoJoinSavedWifi)
        XCTAssertEqual(wan.sources.cellular.health, .noInternet)
        XCTAssertEqual(wan.sources.cellular.consecutiveFails, 3)
        XCTAssertTrue(wan.sources.cellular.hasHttpProxy)
        XCTAssertEqual(wan.sources.wifi.health, .healthy)
        XCTAssertEqual(wan.sources.wifi.probeRttMs, 22)
        XCTAssertEqual(wan.sources.ethernet.health, .linkDown)
        XCTAssertEqual(wan.wifi.connectedSsid, "OpenLinklan_Hotel")
        XCTAssertEqual(wan.wifi.band, .twoFourGhz)
        XCTAssertEqual(wan.wifi.concurrency, .dbdc)
        XCTAssertEqual(wan.wifi.apChannel, 149)
        XCTAssertFalse(wan.wifi.apDrifted)
        XCTAssertEqual(wan.ethernet.usbRole, .none)
        XCTAssertEqual(wan.ethernet.role, .wan)
        XCTAssertEqual(wan.captivePortal.state, .clear)
        XCTAssertEqual(wan.probe, .defaultConfig)
        let wanRoundTrip = try decoder.decode(WanStatus.self, from: encoder.encode(wan))
        XCTAssertEqual(wanRoundTrip, wan)

        // Legacy WanStatus without probe field decodes with safe defaults
        var legacyObj = try XCTUnwrap(JSONSerialization.jsonObject(with: TestFixtures.data("wan.json")) as? [String: Any])
        legacyObj.removeValue(forKey: "probe")
        let legacyWan = try decoder.decode(WanStatus.self, from: JSONSerialization.data(withJSONObject: legacyObj))
        XCTAssertEqual(legacyWan.probe, .defaultConfig)

        let scan = try decoder.decode(WifiWanScanResponse.self, from: TestFixtures.data("wan-wifi-scan.json"))
        XCTAssertTrue(scan.radioEnabled)
        XCTAssertFalse(scan.stale)
        XCTAssertEqual(scan.networks.count, 3)
        XCTAssertEqual(scan.networks[0].band, .twoFourGhz)
        XCTAssertTrue(scan.networks[0].dbdcPreferred)
        XCTAssertEqual(scan.networks[1].security, .wpa2Wpa3)
        let scanRoundTrip = try decoder.decode(WifiWanScanResponse.self, from: encoder.encode(scan))
        XCTAssertEqual(scanRoundTrip, scan)

        let profilesData = try TestFixtures.data("wan-wifi-profiles.json")
        let profilesRaw = String(decoding: profilesData, as: UTF8.self)
        XCTAssertFalse(profilesRaw.contains("passphrase"))
        XCTAssertFalse(profilesRaw.contains("\"psk\""))
        let profiles = try decoder.decode(WifiWanProfilesResponse.self, from: profilesData)
        XCTAssertEqual(profiles.profiles.count, 2)
        XCTAssertTrue(profiles.profiles.allSatisfy(\.pskSaved))
        XCTAssertTrue(profiles.profiles.allSatisfy { !$0.hidden })
        XCTAssertNil(profiles.profiles[1].lastConnectedAt)
        let profilesRoundTrip = try decoder.decode(WifiWanProfilesResponse.self, from: encoder.encode(profiles))
        XCTAssertEqual(profilesRoundTrip, profiles)
    }

    func testConnectRequestRedactsPassphraseInDescription() {
        let req = WifiWanConnectRequest(
            ssid: "TestHotel",
            security: .wpa2,
            passphrase: "synthetic-secret-value",
            saveProfile: true,
            preferOppositeBand: true
        )
        XCTAssertFalse(req.description.contains("synthetic-secret-value"))
        XCTAssertFalse(req.debugDescription.contains("synthetic-secret-value"))
        XCTAssertTrue(req.description.contains("<redacted>"))
    }

    func testRouterStatusOptionalWanFields() throws {
        let legacy = try decoder.decode(RouterStatus.self, from: TestFixtures.data("status.json"))
        XCTAssertNil(legacy.activeWan)
        XCTAssertNil(legacy.wanFailoverActive)
        XCTAssertNil(legacy.captivePortalActive)
        XCTAssertNil(legacy.ethernetRole)
        XCTAssertNil(legacy.wifiWanSsid)

        var enriched = legacy
        enriched.activeWan = .wifi
        enriched.wanFailoverActive = true
        enriched.captivePortalActive = false
        enriched.ethernetRole = .wan
        enriched.wifiWanSsid = "OpenLinklan_Hotel"
        let decoded = try decoder.decode(RouterStatus.self, from: encoder.encode(enriched))
        XCTAssertEqual(decoded.activeWan, .wifi)
        XCTAssertEqual(decoded.wanFailoverActive, true)
        XCTAssertEqual(decoded.captivePortalActive, false)
        XCTAssertEqual(decoded.ethernetRole, .wan)
        XCTAssertEqual(decoded.wifiWanSsid, "OpenLinklan_Hotel")
    }

    func testSseWanStateFixtureDecodesNatively() throws {
        var parser = SseFrameParser()
        let frames = parser.feed(try TestFixtures.data("sms-otp-and-ota.txt", subdirectory: "fixtures/sse")) + parser.finish()
        let wanFrame = try XCTUnwrap(frames.first(where: { $0.event == "WanState" }))
        let decoded = try decoder.decode(SseEvent.self, from: try XCTUnwrap(wanFrame.data?.data(using: .utf8)))
        guard case .wanState(let wan) = decoded else {
            return XCTFail("Expected .wanState event, got \(decoded)")
        }
        XCTAssertEqual(wan.activeWan, .wifi)
        XCTAssertEqual(wan.activeIface, "wlan0")
        XCTAssertEqual(wan.mode, .autoFailover)
        XCTAssertTrue(wan.failoverActive)
        XCTAssertEqual(wan.ethernetRole, .wan)
        XCTAssertEqual(wan.captiveState, .clear)
        XCTAssertEqual(wan.assistRemainingS, 0)
        XCTAssertTrue(wan.wifiRadioEnabled)
        XCTAssertEqual(wan.wifiWanSsid, "OpenLinklan_Hotel")
        XCTAssertEqual(wan.wifiConcurrency, .dbdc)
        XCTAssertFalse(wan.quietAp)
    }

    func testWanUnknownEnumFallbacks() throws {
        struct Payload: Decodable {
            let mode: WanMode
            let source: WanSource
            let activeWan: WanActiveSource
            let health: WanHealth
            let ethernetRole: EthernetRole
            let usbRole: UsbRole
            let concurrency: WifiConcurrencyMode
            let band: WifiBand
            let security: WifiSecurity
            let captivePhase: CaptivePortalPhase
        }
        let json = """
        {
          "mode": "satellite_only",
          "source": "satellite",
          "active_wan": "starlink",
          "health": "throttled",
          "ethernet_role": "bridge_future",
          "usb_role": "drp_future",
          "concurrency": "mlo",
          "band": "6ghz",
          "security": "owe",
          "captive_phase": "browser_open"
        }
        """
        let p = try decoder.decode(Payload.self, from: Data(json.utf8))
        XCTAssertEqual(p.mode, .unknown("satellite_only"))
        XCTAssertEqual(p.source, .unknown("satellite"))
        XCTAssertEqual(p.activeWan, .unknown("starlink"))
        XCTAssertEqual(p.health, .unknown("throttled"))
        XCTAssertEqual(p.ethernetRole, .unknown("bridge_future"))
        XCTAssertEqual(p.usbRole, .unknown("drp_future"))
        XCTAssertEqual(p.concurrency, .unknown("mlo"))
        XCTAssertEqual(p.band, .unknown("6ghz"))
        XCTAssertEqual(p.security, .unknown("owe"))
        XCTAssertEqual(p.captivePhase, .unknown("browser_open"))
    }

    func testEndpointPolicyLegacyDhcpHostRange() {
        for thirdOctet in 42...49 {
            let url = URL(string: "http://192.168.\(thirdOctet).1:9090")!
            XCTAssertNoThrow(try EndpointPolicy.validate(url: url), "Expected acceptance for \(url)")
            XCTAssertTrue(EndpointPolicy.isRouterLocalHost(url.host))
        }
        for rejected in [
            "http://192.168.41.1:9090",
            "http://192.168.43.2:9090",
            "http://192.168.49.254:9090",
            "http://192.168.50.1:9090",
            "http://192.168.43.01:9090",
            "http://100.64.0.42:9090",
            "http://example.com:9090",
        ] {
            let url = URL(string: rejected)!
            XCTAssertThrowsError(try EndpointPolicy.validate(url: url), "Expected rejection for \(rejected)")
            XCTAssertFalse(EndpointPolicy.isRouterLocalHost(url.host))
        }
    }

    func testDemoStateStoreWanMutationsAndConflictGuard() async throws {
        let client = AgentClient(demoMode: true)

        let initial = try await client.fetchWanStatus()
        XCTAssertEqual(initial.activeWan, .wifi)

        // Priority reorder + mode switch + probe config update
        let customProbe = WanProbeConfig(targets: ["8.8.8.8:443", "1.1.1.1:53"], intervalS: 25, timeoutMs: 1500, failThreshold: 2, recoverThreshold: 1)
        let reordered = try await client.updateWanPolicy(
            WanPolicyUpdateRequest(mode: .autoFailover, priority: [.ethernet, .wifi, .cellular], autoJoinSavedWifi: false, probe: customProbe)
        )
        XCTAssertEqual(reordered.priority, [.ethernet, .wifi, .cellular])
        XCTAssertFalse(reordered.autoJoinSavedWifi)
        XCTAssertEqual(reordered.probe, customProbe)

        // Invalid probe rejected with 400
        do {
            _ = try await client.updateWanPolicy(
                WanPolicyUpdateRequest(mode: .autoFailover, priority: [.ethernet, .wifi, .cellular], probe: WanProbeConfig(targets: ["1.1.1.1:0"]))
            )
            XCTFail("Expected 400 Bad Request for invalid probe")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 400)
        }

        // Wi-Fi scan
        let scan = try await client.scanWanWifi()
        XCTAssertTrue(scan.radioEnabled)
        XCTAssertFalse(scan.stale)

        // Hidden network connect marks profile hidden without exposing passphrase
        _ = try await client.connectWanWifi(
            WifiWanConnectRequest(ssid: "Hidden_Backhaul", security: .wpa2, passphrase: "synthetic-hidden-key", saveProfile: true, preferOppositeBand: true, hidden: true)
        )
        let profilesAfterHidden = try await client.fetchWanWifiProfiles()
        XCTAssertTrue(profilesAfterHidden.profiles.contains(where: { $0.ssid == "Hidden_Backhaul" && $0.hidden && $0.pskSaved }))

        // Same-band connect triggers SCC + apDrifted without storing passphrase
        let connected = try await client.connectWanWifi(
            WifiWanConnectRequest(ssid: "OpenLinklan_Hotel_5G", security: .wpa2Wpa3, passphrase: "synthetic-demo-key", saveProfile: true, preferOppositeBand: false)
        )
        XCTAssertEqual(connected.wifi.connectedSsid, "OpenLinklan_Hotel_5G")
        XCTAssertEqual(connected.wifi.concurrency, .scc)
        XCTAssertTrue(connected.wifi.apDrifted)
        let profiles = try await client.fetchWanWifiProfiles()
        XCTAssertTrue(profiles.profiles.contains(where: { $0.ssid == "OpenLinklan_Hotel_5G" && $0.pskSaved }))

        // Forget profile
        let removedId = try XCTUnwrap(profiles.profiles.first(where: { $0.ssid == "OpenLinklan_Hotel_5G" })?.id)
        let afterDelete = try await client.deleteWanWifiProfile(id: removedId)
        XCTAssertFalse(afterDelete.profiles.contains(where: { $0.id == removedId }))

        // Ethernet role -> LAN Out + Quiet AP
        let lanOut = try await client.updateEthernetRole(EthernetRoleUpdateRequest(role: .lanTether, quietAp: true))
        XCTAssertEqual(lanOut.ethernet.role, .lanTether)
        XCTAssertTrue(lanOut.ethernet.quietAp)
        XCTAssertEqual(lanOut.sources.ethernet.health, .disabled)

        // 409 Conflict guard: cannot set ethernet_only while lan_tether
        do {
            _ = try await client.updateWanPolicy(
                WanPolicyUpdateRequest(mode: .ethernetOnly, priority: [.ethernet, .wifi, .cellular])
            )
            XCTFail("Expected 409 Conflict")
        } catch let AgentClientError.api(statusCode, error) {
            XCTAssertEqual(statusCode, 409)
            XCTAssertEqual(error.code, "conflict")
        }

        // Switch back to WAN In, lock ethernet_only, then verify reverse 409 Conflict
        _ = try await client.updateEthernetRole(EthernetRoleUpdateRequest(role: .wan, quietAp: false))
        _ = try await client.updateWanPolicy(
            WanPolicyUpdateRequest(mode: .ethernetOnly, priority: [.ethernet, .wifi, .cellular])
        )
        do {
            _ = try await client.updateEthernetRole(EthernetRoleUpdateRequest(role: .lanTether))
            XCTFail("Expected 409 Conflict")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 409)
        }

        // Disconnect Wi-Fi and test captive portal assist clamping
        let disconnected = try await client.disconnectWanWifi()
        XCTAssertNil(disconnected.wifi.connectedSsid)

        await client.demoStore.setCaptiveDetectedForTest()
        let assistOn = try await client.setCaptivePortalAssist(CaptivePortalAssistRequest(enabled: true, ttlS: 999))
        XCTAssertEqual(assistOn.captivePortal.state, .assistActive)
        XCTAssertEqual(assistOn.captivePortal.assistRemainingS, 600)
        let assistOff = try await client.setCaptivePortalAssist(CaptivePortalAssistRequest(enabled: false))
        XCTAssertEqual(assistOff.captivePortal.state, .detected)
        XCTAssertEqual(assistOff.captivePortal.assistRemainingS, 0)
    }

    @MainActor
    func testAppSessionWanStateAndWidgetSnapshotCompat() throws {
        let session = AppSession(demoMode: true)
        XCTAssertEqual(session.wanStatus?.activeWan, .wifi)
        session.openWanServices()
        XCTAssertEqual(session.selectedTab, .internet)
        XCTAssertEqual(session.internetSubTab, .wan)

        let sse = SseWanStateData(
            timestamp: Date(),
            activeWan: .ethernet,
            activeIface: "eth0",
            mode: .autoFailover,
            failoverActive: false,
            ethernetRole: .wan,
            captiveState: .detected,
            assistRemainingS: 0,
            wifiRadioEnabled: false,
            wifiWanSsid: nil,
            wifiConcurrency: .idle,
            quietAp: true
        )
        session.applyWanState(sse)
        XCTAssertEqual(session.status.activeWan, .ethernet)
        XCTAssertEqual(session.status.captivePortalActive, true)
        XCTAssertEqual(session.wanStatus?.ethernet.quietAp, true)

        // Legacy AppGroupSnapshot JSON without WAN fields decodes cleanly
        let legacyJson = #"{"updatedAt":0,"carrierName":"TestCarrier 5G","networkMode":"5G NR SA","primaryBand":"n78","rsrp":-84,"signalQuality":"strong","dlMbps":148.4,"ulMbps":32.1,"batteryPct":80,"clientsCount":3}"#
        let legacySnap = try JSONDecoder().decode(AppGroupSnapshot.self, from: Data(legacyJson.utf8))
        XCTAssertNil(legacySnap.activeWan)

        var policy = WidgetReloadPolicy(minimumIntervalSeconds: 45)
        let t0 = Date(timeIntervalSince1970: 1_700_000_000)
        XCTAssertTrue(policy.shouldReload(primaryBand: "n78", signalQuality: "strong", activeWan: "cellular", now: t0))
        XCTAssertFalse(policy.shouldReload(primaryBand: "n78", signalQuality: "strong", activeWan: "cellular", now: t0.addingTimeInterval(5)))
        XCTAssertTrue(policy.shouldReload(primaryBand: "n78", signalQuality: "strong", activeWan: "wifi", now: t0.addingTimeInterval(6)))
    }

    func testEthernetIpAndMacCloneCompatAndDemoMutations() async throws {
        // Legacy EthernetWanStatus and WifiWanStatus omit new optional fields.
        let legacyWifiJson = #"{"radio_enabled":false,"connected_ssid":null,"band":null,"freq_mhz":null,"rssi_dbm":null,"link_speed_mbps":null,"score":null,"concurrency":"idle","ap_channel":null,"ap_drifted":false}"#
        let legacyWifi = try decoder.decode(WifiWanStatus.self, from: Data(legacyWifiJson.utf8))
        XCTAssertNil(legacyWifi.macClone)

        let legacyEthJson = #"{"usb_role":"none","role":"wan","carrier":false,"speed_mbps":null,"duplex":null,"rndis_up":false,"quiet_ap":false}"#
        let legacyEth = try decoder.decode(EthernetWanStatus.self, from: Data(legacyEthJson.utf8))
        XCTAssertEqual(legacyEth.ipConfig, .defaultConfig)
        XCTAssertNil(legacyEth.macClone)

        let staticCfg = EthernetIpConfig(
            mode: .staticIp,
            ipv4Cidr: "192.168.10.2/24",
            gateway: "192.168.10.1",
            dnsServers: ["1.1.1.1", "9.9.9.9"],
            domains: "home.arpa"
        )
        let decodedIp = try decoder.decode(EthernetIpConfig.self, from: encoder.encode(staticCfg))
        XCTAssertEqual(decodedIp, staticCfg)

        XCTAssertNil(EthernetIpConfig(mode: .staticIp, ipv4Cidr: "192.168.10.2/24", gateway: "192.168.10.1", dnsServers: ["1.1.1.1"]).validationError())
        XCTAssertNotNil(EthernetIpConfig(mode: .staticIp, ipv4Cidr: "192.168.10.0/24", gateway: "192.168.10.1", dnsServers: ["1.1.1.1"]).validationError())
        XCTAssertNotNil(EthernetIpConfig(mode: .staticIp, ipv4Cidr: "192.168.10.2/31", gateway: "192.168.10.1", dnsServers: ["1.1.1.1"]).validationError())
        XCTAssertNotNil(EthernetIpConfig(mode: .staticIp, ipv4Cidr: "192.168.10.2/24", gateway: "224.0.0.1", dnsServers: ["1.1.1.1"]).validationError())
        XCTAssertEqual(try? WanMacValidator.normalizeUnicast("02-00-00-00-00-AB").get(), "02:00:00:00:00:ab")
        if case .success = WanMacValidator.normalizeUnicast("03:00:00:00:00:01") {
            XCTFail("expected multicast MAC rejection")
        }
        if case .success = WanMacValidator.normalizeUnicast("01:00:5e:00:00:01") {
            XCTFail("expected multicast MAC rejection")
        }

        let client = AgentClient(demoMode: true)
        let appliedStatic = try await client.updateEthernetIp(staticCfg)
        XCTAssertEqual(appliedStatic.ethernet.ipConfig, staticCfg)
        XCTAssertEqual(appliedStatic.sources.ethernet.ip, "192.168.10.2")

        let clonedEth = try await client.updateWanMac(WanMacUpdateRequest(source: .ethernet, mac: "02:00:00:00:00:AB"))
        XCTAssertEqual(clonedEth.ethernet.macClone, "02:00:00:00:00:ab")
        let restoredEth = try await client.updateWanMac(WanMacUpdateRequest(source: .ethernet, mac: nil))
        XCTAssertNil(restoredEth.ethernet.macClone)

        do {
            _ = try await client.updateWanMac(WanMacUpdateRequest(source: .wifi, mac: "ff:ff:ff:ff:ff:ff"))
            XCTFail("Expected 400 for broadcast MAC")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 400)
        }

        _ = try await client.updateEthernetRole(EthernetRoleUpdateRequest(role: .lanTether))
        do {
            _ = try await client.updateEthernetIp(staticCfg)
            XCTFail("Expected 409 when role is lan_tether")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 409)
        }
    }
}

private extension DemoStateStore {
    func setCaptiveDetectedForTest() {
        wanStatus.captivePortal.state = .detected
        wanStatus.captivePortal.portalUrl = "http://captive.example/login"
    }
}
