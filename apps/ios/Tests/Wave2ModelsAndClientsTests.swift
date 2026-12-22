import SwiftUI
import XCTest
@testable import OpenLinklan

final class Wave2ModelsAndClientsTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()

    func testDecodePowerHardwareAndThermalGovernorGoldenFixtures() throws {
        let hw = try decoder.decode(PowerHardwareResponse.self, from: TestFixtures.data("power-hardware.json"))
        XCTAssertTrue(hw.adc.available)
        XCTAssertEqual(hw.adc.vbusMv, 5050)
        XCTAssertEqual(hw.adc.vsysMv, 4200)
        XCTAssertEqual(hw.adc.vbatMv, 4185)
        XCTAssertEqual(hw.adc.ibusMa, 720)
        XCTAssertEqual(hw.adc.ibatMa, 0)
        XCTAssertEqual(hw.adc.routerWatts, 3.636, accuracy: 0.001)
        XCTAssertEqual(hw.adc.tempJcC ?? 0, 36.2, accuracy: 0.01)

        XCTAssertTrue(hw.usbPd.available)
        XCTAssertTrue(hw.usbPd.peReady)
        XCTAssertEqual(hw.usbPd.powerRole, "sink")
        XCTAssertEqual(hw.usbPd.aicrMa, 2000)
        XCTAssertEqual(hw.usbPd.remoteSrcPdos.count, 2)
        XCTAssertEqual(hw.usbPd.remoteSrcPdos[1].pdoType, .fixed)
        XCTAssertEqual(hw.usbPd.remoteSrcPdos[1].maxWatts, 18.0, accuracy: 0.01)
        XCTAssertEqual(hw.usbPd.localPdos.count, 1)
        XCTAssertFalse(hw.usbPd.underpoweredHub)

        XCTAssertEqual(hw.usbInventory.devices.count, 2)
        XCTAssertEqual(hw.usbInventory.externalDeviceCount, 1)
        XCTAssertEqual(hw.usbInventory.hubCount, 1)
        XCTAssertEqual(hw.usbInventory.devices[1].driver, "r8152")
        XCTAssertFalse(hw.usbInventory.devices[1].isRootHub)
        XCTAssertEqual(try decoder.decode(PowerHardwareResponse.self, from: encoder.encode(hw)), hw)

        let gov = try decoder.decode(ThermalGovernorResponse.self, from: TestFixtures.data("power-thermal-governor.json"))
        XCTAssertEqual(gov.configuredProfile, .auto)
        XCTAssertEqual(gov.effectiveProfile, .performance)
        XCTAssertEqual(gov.stage, .normal)
        XCTAssertFalse(gov.chargingPaused)
        XCTAssertFalse(gov.nrScgShed)
        XCTAssertFalse(gov.lcdDimmed)
        XCTAssertNil(gov.cpuCaps.littleMaxKhz)
        XCTAssertNil(gov.cpuCaps.bigMaxKhz)
        XCTAssertEqual(gov.cooldownDwellRequiredS, 120)
        XCTAssertFalse(gov.clmutt.isThrottled)
        XCTAssertEqual(gov.ppmThermalCurPowerMw, 3450)
        XCTAssertEqual(gov.littleCluster.curKhz, 1_200_000)
        XCTAssertEqual(gov.bigCluster.cpuinfoMaxKhz, 2_400_000)
        XCTAssertEqual(try decoder.decode(ThermalGovernorResponse.self, from: encoder.encode(gov)), gov)
    }

    func testSoftApBandwidth80MhzAndAutoCountryWireKeys() throws {
        var softApJson = try XCTUnwrap(JSONSerialization.jsonObject(with: TestFixtures.data("wifi-softap.json")) as? [String: Any])
        softApJson["bandwidth_80mhz"] = true
        softApJson["auto_country"] = true
        let decoded = try decoder.decode(SoftApConfig.self, from: JSONSerialization.data(withJSONObject: softApJson))
        XCTAssertEqual(decoded.bandwidth80mhz, true)
        XCTAssertEqual(decoded.autoCountry, true)

        let reencoded = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(decoded)) as? [String: Any])
        XCTAssertEqual(reencoded["bandwidth_80mhz"] as? Bool, true)
        XCTAssertEqual(reencoded["auto_country"] as? Bool, true)
        XCTAssertNil(reencoded["bandwidth80_mhz"])

        let req = SoftApUpdateRequest(
            enabled: true,
            ssid: "Linklan6",
            passphrase: nil,
            securityType: .wpa2Wpa3,
            band: .band5Ghz,
            channel: 36,
            hidden: false,
            maxClients: 16,
            apIsolate: true,
            autoShutdownMinutes: 0,
            txPower: .normal,
            channelWidth: .mhz80,
            hwMode: .mode11ax,
            countryCode: nil,
            bandwidth80mhz: true,
            autoCountry: true
        )
        let reqObj = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(req)) as? [String: Any])
        XCTAssertEqual(reqObj["bandwidth_80mhz"] as? Bool, true)
        XCTAssertEqual(reqObj["auto_country"] as? Bool, true)
        XCTAssertNil(reqObj["bandwidth80_mhz"])
        XCTAssertEqual(try decoder.decode(SoftApUpdateRequest.self, from: encoder.encode(req)), req)
    }

    func testAdditiveWave2FieldsAndUnknownEnumFallbacks() throws {
        var statusJson = try XCTUnwrap(JSONSerialization.jsonObject(with: TestFixtures.data("status.json")) as? [String: Any])
        statusJson["router_watts"] = 4.12
        statusJson["thermal_stage"] = "stage2"
        statusJson["power_profile"] = "balanced"
        statusJson["sc_tuisoc"] = 50
        let status = try decoder.decode(RouterStatus.self, from: JSONSerialization.data(withJSONObject: statusJson))
        XCTAssertEqual(status.routerWatts ?? 0, 4.12, accuracy: 0.001)
        XCTAssertEqual(status.thermalStage, .stage2)
        XCTAssertEqual(status.powerProfile, .balanced)
        XCTAssertEqual(status.scTuisoc, 50)

        var chJson = try XCTUnwrap(JSONSerialization.jsonObject(with: TestFixtures.data("power-charging.json")) as? [String: Any])
        chJson["desk_preset"] = "desk_50"
        chJson["top_up_active"] = true
        chJson["top_up_remaining_s"] = 3600
        chJson["router_watts"] = 3.85
        chJson["underpowered_hub"] = true
        chJson["underpowered_hub_reason"] = "5V 0.5A SDP source"
        chJson["pd_ready"] = false
        let ch = try decoder.decode(PowerChargingStatus.self, from: JSONSerialization.data(withJSONObject: chJson))
        XCTAssertEqual(ch.deskPreset, .desk50)
        XCTAssertEqual(ch.topUpActive, true)
        XCTAssertEqual(ch.topUpRemainingS, 3600)
        XCTAssertEqual(ch.routerWatts ?? 0, 3.85, accuracy: 0.001)
        XCTAssertEqual(ch.underpoweredHub, true)
        XCTAssertEqual(ch.underpoweredHubReason, "5V 0.5A SDP source")
        XCTAssertEqual(ch.pdReady, false)
        XCTAssertEqual(ch.chargeFullDesignAnomaly, true)

        struct UnknownWave2Enums: Decodable {
            let policy: VpnPolicyTarget
            let preset: DeskChargePreset
            let pdo: UsbPdPdoType
            let profile: PowerProfile
            let stage: CooldownStage
        }
        let unknownJson = """
        {
          "policy": "socks5_future",
          "preset": "desk_40_future",
          "pdo": "epr_240w",
          "profile": "turbo_future",
          "stage": "stage4_future"
        }
        """
        let u = try decoder.decode(UnknownWave2Enums.self, from: Data(unknownJson.utf8))
        XCTAssertEqual(u.policy, .unknown("socks5_future"))
        XCTAssertEqual(u.preset, .unknown("desk_40_future"))
        XCTAssertEqual(u.pdo, .unknown("epr_240w"))
        XCTAssertEqual(u.profile, .unknown("turbo_future"))
        XCTAssertEqual(u.stage, .unknown("stage4_future"))
    }

    func testWireGuardProfileRequestsRedactSecrets() {
        let upsert = WireGuardProfileUpsertRequest(
            name: "Travel",
            endpoint: "198.51.100.20:51820",
            interfaceAddress: "10.66.66.3/32",
            peerPublicKey: "peer-pub",
            privateKey: "synthetic-priv-secret",
            presharedKey: "synthetic-psk-secret",
            allowedIps: ["0.0.0.0/0"]
        )
        XCTAssertFalse(upsert.description.contains("synthetic-priv-secret"))
        XCTAssertFalse(upsert.description.contains("synthetic-psk-secret"))
        XCTAssertTrue(upsert.description.contains("<redacted>"))

        let importReq = WireGuardImportConfRequest(
            name: "Import",
            conf: "[Interface]\nPrivateKey = synthetic-conf-secret\n",
            activate: true
        )
        XCTAssertFalse(importReq.description.contains("synthetic-conf-secret"))
        XCTAssertTrue(importReq.description.contains("<redacted>"))
    }

    func testDemoClientWave2EndpointsAndMutations() async throws {
        let client = AgentClient(demoMode: true)

        // 1. Data-plane: GET + PUT (reapply tuner, QoS, TTL) + validation
        let dp0 = try await client.fetchDataplane()
        XCTAssertTrue(dp0.tuner.applied)
        let dp1 = try await client.updateDataplane(
            DataplaneUpdateRequest(
                reapplyTuner: true,
                qos: QosConfig(enabled: true, uploadMbps: 40, downloadMbps: 180, wanIface: "ccmni0", clientCaps: [
                    QosClientCap(clientId: "cli_wifi_01", ip: "192.168.43.20", mac: nil, downloadMbps: 80, uploadMbps: 15),
                ]),
                ttl: TtlConfig(enabled: true, ipv4Ttl: 65, ipv6Hl: 65)
            )
        )
        XCTAssertTrue(dp1.qos.enabled)
        XCTAssertEqual(dp1.qos.downloadMbps, 180)
        XCTAssertTrue(dp1.ttl.enabled)
        XCTAssertTrue(dp1.bpfOffload.effectivelyBypassed)
        XCTAssertTrue(dp1.bpfOffload.bypassOwners.contains("qos"))
        XCTAssertTrue(dp1.bpfOffload.bypassOwners.contains("ttl"))

        do {
            _ = try await client.updateDataplane(
                DataplaneUpdateRequest(ttl: TtlConfig(enabled: true, ipv4Ttl: 0, ipv6Hl: 65))
            )
            XCTFail("Expected 400 for TTL=0")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 400)
        }

        // 2. Wi-Fi ACS scan & apply
        let acsScan = try await client.triggerWifiAcs(WifiAcsRequest(apply: false, band: .band5Ghz))
        XCTAssertFalse(acsScan.switched)
        XCTAssertFalse(acsScan.candidates.isEmpty)
        let acsApply = try await client.triggerWifiAcs(WifiAcsRequest(apply: true, band: .band5Ghz))
        XCTAssertTrue(acsApply.switched)
        XCTAssertEqual(acsApply.currentChannel, acsApply.recommendedChannel)

        // 3. Ad-blocker GET + PUT
        let ab0 = try await client.fetchAdblock()
        XCTAssertTrue(ab0.enabled)
        let ab1 = try await client.updateAdblock(
            AdblockUpdateRequest(
                enabled: true,
                localLanDns: true,
                customDeny: ["tracker.test"],
                customAllow: ["ok.test"]
            )
        )
        XCTAssertEqual(ab1.customDeny, ["tracker.test"])
        XCTAssertEqual(ab1.customAllow, ["ok.test"])

        // 4. Multi-profile WireGuard, .conf import, kill switch, and client policy
        let wgProfiles0 = try await client.fetchWireGuardProfiles()
        XCTAssertEqual(wgProfiles0.profiles.count, 2)
        let imported = try await client.importWireGuardConf(
            WireGuardImportConfRequest(
                name: "Tokyo",
                conf: """
                [Interface]
                PrivateKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
                Address = 10.66.68.2/32
                DNS = 1.1.1.1
                MTU = 1380

                [Peer]
                PublicKey = CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=
                Endpoint = 198.51.100.88:51820
                AllowedIPs = 0.0.0.0/0, ::/0
                PersistentKeepalive = 25
                """,
                activate: true
            )
        )
        XCTAssertEqual(imported.profiles.count, 3)
        XCTAssertEqual(imported.activeProfileId, "tokyo")
        let afterDelete = try await client.deleteWireGuardProfile(id: "tokyo")
        XCTAssertEqual(afterDelete.profiles.count, 2)

        let ksOn = try await client.setVpnKillSwitch(enabled: true)
        XCTAssertEqual(ksOn.killSwitch, true)
        let policyEntry = try await client.setClientVpnPolicy(
            ClientVpnPolicyRequest(clientId: "cli_wifi_01", mac: nil, ip: "192.168.43.20", policy: .wireguard)
        )
        XCTAssertEqual(policyEntry.policy, .wireguard)
        XCTAssertEqual(policyEntry.table, "5241")

        // 5. Desk Battery Care 50%, Top-Up 100%, Power Hardware, and Thermal Governor
        let desk50 = try await client.updatePowerCharging(
            PowerChargingUpdateRequest(enableSc: true, scTuisoc: 50, scIbatLimit: nil, deskPreset: .desk50)
        )
        XCTAssertEqual(desk50.scTuisoc, 50)
        XCTAssertEqual(desk50.deskPreset, .desk50)

        let topUp = try await client.setPowerTopUp(PowerTopUpRequest(enabled: true, timeoutS: 3600))
        XCTAssertEqual(topUp.topUpActive, true)
        XCTAssertEqual(topUp.topUpRemainingS, 3600)
        let topUpOff = try await client.setPowerTopUp(PowerTopUpRequest(enabled: false))
        XCTAssertEqual(topUpOff.topUpActive, false)

        let hw = try await client.fetchPowerHardware()
        XCTAssertTrue(hw.adc.available)

        let gov0 = try await client.fetchThermalGovernor()
        XCTAssertEqual(gov0.configuredProfile, .auto)
        let govEco = try await client.updateThermalGovernor(ThermalGovernorUpdateRequest(profile: .eco))
        XCTAssertEqual(govEco.configuredProfile, .eco)
        XCTAssertEqual(govEco.effectiveProfile, .eco)
        XCTAssertEqual(govEco.cpuCaps.bigMaxKhz, 1_600_000)
    }

    @MainActor
    func testWave2ViewsAndNavigationSmoke() {
        let session = AppSession(demoMode: true)
        XCTAssertTrue(NetworkSubTab.allCases.contains(.traffic))
        XCTAssertEqual(NetworkSubTab.traffic.title, "Traffic & QoS")
        session.navigation.networkSubTab = .traffic
        XCTAssertEqual(session.networkSubTab, .traffic)

        _ = TrafficView(session: session)
        _ = DataplaneQoSSection(session: session, statusBanner: .constant(nil), errorMessage: .constant(nil))
        _ = DohView(session: session)
        _ = SoftApView(session: session)
        _ = BatteryThermalsView(session: session)
        _ = PowerHardwareSheet(session: session)
        _ = ThermalGovernorCard(governor: DemoFixtures.thermalGovernor, isWorking: false) { _ in }
    }
}
