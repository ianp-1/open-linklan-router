import SwiftUI
import XCTest
@testable import OpenLinklan

final class Tier3ModelsAndClientsTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()

    func testDecodeAllFiveTier3GoldenFixturesAndRoundTrip() throws {
        // 1. esim-auto-policy.json
        let policy = try decoder.decode(AutoSimPolicyResponse.self, from: TestFixtures.data("esim-auto-policy.json"))
        XCTAssertTrue(policy.config.enabled)
        XCTAssertTrue(policy.config.failoverOnDeadWan)
        XCTAssertEqual(policy.config.failoverOnQuotaPct, 95)
        XCTAssertTrue(policy.config.failoverOnPoorRf)
        XCTAssertEqual(policy.config.poorRfRsrpDbm, -118.0, accuracy: 0.01)
        XCTAssertEqual(policy.config.maxSwitchesPerHour, 2)
        XCTAssertEqual(policy.status.activeSlot, 1)
        XCTAssertEqual(policy.status.activeProfileKey, "p_demo_home01")
        XCTAssertEqual(policy.status.servingMcc, "310")
        XCTAssertFalse(policy.status.pausedByEsimLock)
        XCTAssertEqual(try decoder.decode(AutoSimPolicyResponse.self, from: encoder.encode(policy)), policy)

        // 2. esim-metadata.json
        let meta = try decoder.decode(EsimMetadataListResponse.self, from: TestFixtures.data("esim-metadata.json"))
        XCTAssertEqual(meta.profiles.count, 2)
        XCTAssertEqual(meta.profiles[0].profileKey, "p_demo_home01")
        XCTAssertEqual(meta.profiles[0].monthlyQuotaMb, 51200)
        XCTAssertEqual(meta.profiles[0].boundApn, "internet")
        XCTAssertEqual(meta.profiles[1].slot, 0)
        XCTAssertTrue(meta.profiles[1].roamingAllowed)
        XCTAssertEqual(try decoder.decode(EsimMetadataListResponse.self, from: encoder.encode(meta)), meta)

        // 3. config-profiles.json
        let profiles = try decoder.decode(ConfigProfilesResponse.self, from: TestFixtures.data("config-profiles.json"))
        XCTAssertEqual(profiles.activeProfileId, "hotel-travel")
        XCTAssertNotNil(profiles.lastRestoredAt)
        XCTAssertEqual(profiles.profiles.count, 2)
        XCTAssertEqual(profiles.profiles[0].id, "home-desk")
        XCTAssertEqual(profiles.profiles[0].snapshot.powerProfile, .performance)
        XCTAssertEqual(profiles.profiles[0].snapshot.scTuisoc, 60)
        XCTAssertEqual(profiles.profiles[1].id, "hotel-travel")
        XCTAssertEqual(profiles.profiles[1].snapshot.dohProvider, .quad9)
        XCTAssertTrue(profiles.profiles[0].snapshot.summaryLine.contains("Cap 60%"))
        XCTAssertEqual(try decoder.decode(ConfigProfilesResponse.self, from: encoder.encode(profiles)), profiles)

        // 4. services-alerts.json
        let alerts = try decoder.decode(RouterAlertsResponse.self, from: TestFixtures.data("services-alerts.json"))
        XCTAssertTrue(alerts.config.enabled)
        XCTAssertEqual(alerts.config.cooldownS, 300)
        XCTAssertEqual(alerts.config.enabledEvents.count, 8)
        XCTAssertEqual(alerts.config.sinks, ["ntfy", "webhook"])
        XCTAssertEqual(alerts.recentAlerts.count, 1)
        XCTAssertEqual(alerts.recentAlerts[0].kind, .wanFailover)
        XCTAssertEqual(alerts.retryQueueDepth, 0)
        XCTAssertEqual(try decoder.decode(RouterAlertsResponse.self, from: encoder.encode(alerts)), alerts)

        // 5. diagnostics-speedtest.json
        let speed = try decoder.decode(SpeedtestResponse.self, from: TestFixtures.data("diagnostics-speedtest.json"))
        XCTAssertTrue(speed.ok)
        XCTAssertEqual(speed.dlMbps, 142.8, accuracy: 0.01)
        XCTAssertEqual(speed.ulMbps, 46.5, accuracy: 0.01)
        XCTAssertEqual(speed.bloatMs, 15.8, accuracy: 0.01)
        XCTAssertEqual(speed.grade, .a)
        XCTAssertEqual(speed.bytesDownloaded, 4_194_304)
        XCTAssertEqual(try decoder.decode(SpeedtestResponse.self, from: encoder.encode(speed)), speed)
    }

    func testAdditiveModelsUnknownEnumsAndSecretRedaction() throws {
        // 6-sink SMS forwarding golden fixture decoding
        let smsFwd = try decoder.decode(SmsForwardingConfig.self, from: TestFixtures.data("sms-forwarding.json"))
        XCTAssertTrue(smsFwd.sinks.bark.e2eConfigured)
        XCTAssertFalse(smsFwd.sinks.ntfy.authConfigured)
        XCTAssertFalse(smsFwd.sinks.webhook.hmacConfigured)
        XCTAssertFalse(smsFwd.sinks.smtp.enabled)
        XCTAssertEqual(smsFwd.sinks.smsToSms.allowlist, ["+15550148820"])
        XCTAssertFalse(smsFwd.sinks.apns.paidTeamOptedIn)
        XCTAssertEqual(smsFwd.retryQueue.maxEntries, 50)

        // Secret redaction on SmsForwardingUpdateRequest
        let updateReq = SmsForwardingUpdateRequest(
            enabled: true,
            extractOtp: true,
            barkKey: "synthetic-bark-secret",
            ntfyToken: "synthetic-ntfy-secret",
            webhookHmacSecret: "synthetic-hmac-secret",
            smtpPassword: "synthetic-smtp-secret"
        )
        XCTAssertFalse(updateReq.description.contains("synthetic-bark-secret"))
        XCTAssertFalse(updateReq.description.contains("synthetic-ntfy-secret"))
        XCTAssertFalse(updateReq.description.contains("synthetic-hmac-secret"))
        XCTAssertFalse(updateReq.description.contains("synthetic-smtp-secret"))
        XCTAssertTrue(updateReq.description.contains("<redacted>"))

        // Additive WAN quality probe & Wi-Fi auto_randomize_mac
        let probe = WanProbeConfig(maxRttMs: 250, maxLossPct: 10, qualityDegradeEnabled: true)
        XCTAssertNil(probe.validationError())
        XCTAssertNotNil(WanProbeConfig(maxRttMs: 20).validationError())
        XCTAssertNotNil(WanProbeConfig(maxLossPct: 0).validationError())

        // Unknown enum fallbacks
        struct UnknownTier3: Decodable {
            let rule: ScheduleRuleAction
            let alert: RouterAlertKind
            let grade: BufferbloatGrade
            let channel: OtaChannel
        }
        let raw = #"{"rule":"custom_action","alert":"new_alert","grade":"S+","channel":"nightly"}"#
        let decoded = try decoder.decode(UnknownTier3.self, from: Data(raw.utf8))
        XCTAssertEqual(decoded.rule, .unknown("custom_action"))
        XCTAssertEqual(decoded.alert, .unknown("new_alert"))
        XCTAssertEqual(decoded.grade, .unknown("S+"))
        XCTAssertEqual(decoded.channel, .nightly)
    }

    func testDemoClientTier3EndpointsAndMutations() async throws {
        let client = AgentClient(demoMode: true)

        // 1. Auto-SIM Policy & Profile Metadata
        let p0 = try await client.fetchAutoSimPolicy()
        XCTAssertTrue(p0.config.enabled)
        let p1 = try await client.updateAutoSimPolicy(AutoSimPolicyConfig(enabled: false, maxSwitchesPerHour: 1))
        XCTAssertFalse(p1.config.enabled)
        XCTAssertEqual(p1.config.maxSwitchesPerHour, 1)

        let upserted = try await client.upsertEsimMetadata(
            profileKey: "p_eu_trip",
            request: EsimProfileMetadataUpdateRequest(label: "EU Data", carrier: "EuroTel", countryMcc: "262", roamingAllowed: true, monthlyQuotaMb: 20480, priority: 15, boundApn: "internet", slot: 1)
        )
        XCTAssertEqual(upserted.profileKey, "p_eu_trip")

        // Reject raw >=15-digit ICCID/EID keys
        do {
            _ = try await client.upsertEsimMetadata(
                profileKey: "89012601234567890123",
                request: EsimProfileMetadataUpdateRequest(label: "Bad Key")
            )
            XCTFail("Expected 400 when profile_key contains >=15 digits")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 400)
        }

        let afterDelete = try await client.deleteEsimMetadata(profileKey: "p_eu_trip")
        XCTAssertFalse(afterDelete.profiles.contains(where: { $0.profileKey == "p_eu_trip" }))

        // 2. Smart Wi-Fi Clone Client MAC
        let firstClient = try XCTUnwrap(DemoFixtures.clients.clients.first)
        let clonedWan = try await client.cloneWifiClientMac(clientId: firstClient.id)
        XCTAssertNotNil(clonedWan.wifi.macClone)

        // 3. Config Profiles & Backup
        let profiles0 = try await client.fetchConfigProfiles()
        XCTAssertGreaterThanOrEqual(profiles0.profiles.count, 2)
        let createdProfile = try await client.createConfigProfile(CreateConfigProfileRequest(name: "Desk Lab"))
        XCTAssertEqual(createdProfile.name, "Desk Lab")
        let restoredProfile = try await client.restoreConfigProfile(id: createdProfile.id)
        XCTAssertTrue(restoredProfile.ok)
        XCTAssertEqual(restoredProfile.profileId, createdProfile.id)
        XCTAssertEqual(restoredProfile.state.activeProfileId, createdProfile.id)
        XCTAssertFalse(restoredProfile.appliedSections.isEmpty)

        let backupDoc = try await client.exportConfigBackup()
        XCTAssertEqual(backupDoc.schemaVersion, 1)
        let backupJson = try backupDoc.prettyPrintedJSON()
        let reparsed = try ConfigBackupDocument.parse(jsonString: backupJson).get()
        XCTAssertEqual(reparsed.deviceName, backupDoc.deviceName)
        let restoredBackup = try await client.restoreConfigBackup(
            RestoreConfigBackupRequest(backup: reparsed, restoreSettings: true, importProfiles: true)
        )
        XCTAssertTrue(restoredBackup.ok)
        XCTAssertGreaterThanOrEqual(restoredBackup.importedProfiles, 2)

        let afterDeleteProfile = try await client.deleteConfigProfile(id: createdProfile.id)
        XCTAssertFalse(afterDeleteProfile.profiles.contains(where: { $0.id == createdProfile.id }))

        // 4. Multi-Rule Scheduler
        let sched = try await client.updateScheduler(
            SchedulerUpdateRequest(
                nightlyRebootEnabled: true,
                nightlyRebootTime: "04:00",
                timezone: "UTC",
                rules: [
                    ScheduleRule(id: "r1", name: "Overnight Desk Cap", enabled: true, daysOfWeek: [1, 2, 3, 4, 5], hour: 23, minute: 0, action: .deskCap, deskCapSoc: 60),
                ]
            )
        )
        XCTAssertEqual(sched.rules.count, 1)
        XCTAssertEqual(sched.rules[0].deskCapSoc, 60)

        // 5. Router Alerts & SMS Queue
        let alerts0 = try await client.fetchRouterAlerts()
        XCTAssertTrue(alerts0.config.enabled)
        let testRes = try await client.testRouterAlerts(RouterAlertTestRequest(kind: .lowBattery))
        XCTAssertTrue(testRes.ok)
        XCTAssertEqual(testRes.kind, .lowBattery)
        let queue = try await client.fetchSmsForwardingQueue()
        XCTAssertEqual(queue.maxEntries, 50)

        // 6. 24h / 7d History & Speedtest
        let hist24 = try await client.fetchTelemetryHistory(window: .hours24)
        XCTAssertEqual(hist24.window, "24h")
        XCTAssertFalse(hist24.buckets?.isEmpty ?? true)
        let hist7d = try await client.fetchTelemetryHistory(window: .days7)
        XCTAssertEqual(hist7d.window, "7d")
        XCTAssertFalse(hist7d.buckets?.isEmpty ?? true)

        let speed = try await client.runSpeedtest(SpeedtestRequest(durationS: 3))
        XCTAssertTrue(speed.ok)
        XCTAssertEqual(speed.grade, .a)

        // 7. OTA nightly channel
        let nightlyCheck = try await client.checkOta(channel: .nightly)
        XCTAssertEqual(nightlyCheck.latestManifest?.channel, .nightly)
    }

    func testExpandedAppIntentsAndLiveActivityMapping() async throws {
        let client = AgentClient(demoMode: true)

        let slotMsg = try await SwitchSimSlotIntent(slot: .physical0).execute(client: client)
        XCTAssertTrue(slotMsg.contains("Slot 0"))

        let vpnMsg = try await ToggleVpnIntent(provider: .tailscale, enabled: true).execute(client: client)
        XCTAssertTrue(vpnMsg.contains("Tailscale"))

        let wanMsg = try await SwitchWanModeIntent(mode: .cellularOnly).execute(client: client)
        XCTAssertTrue(wanMsg.contains("Cellular Only"))

        let finderMsg = try await StartSignalFinderIntent(durationSeconds: 90).execute(client: client)
        XCTAssertTrue(finderMsg.contains("Signal-Finder"))

        let speedMsg = try await RunSpeedtestIntent(durationSeconds: 3).execute(client: client)
        XCTAssertTrue(speedMsg.contains("Mbps"))

        let resetMsg = try await ResetModemIntent().execute(client: client)
        XCTAssertFalse(resetMsg.isEmpty)

        let statusMsg = try await GetRouterStatusIntent().execute(client: client)
        XCTAssertTrue(statusMsg.contains("dBm"))

        XCTAssertEqual(OpenLinklanAppShortcuts.appShortcuts.count, 9)

        #if canImport(ActivityKit)
        var status = DemoFixtures.status
        status.activeWan = .wifi
        status.wanFailoverActive = true
        let state = await MainActor.run { LiveActivityCoordinator.makeContentState(from: status) }
        XCTAssertEqual(state.activeWan, "Wi-Fi")
        XCTAssertEqual(state.alertBadge, "Failover")
        #endif
    }

    @MainActor
    func testTier3ViewsAndNavigationSmoke() {
        let session = AppSession(demoMode: true)
        XCTAssertTrue(ServicesSubTab.allCases.contains(.automation))
        XCTAssertEqual(ServicesSubTab.automation.title, "Automation")
        session.navigation.servicesSubTab = .automation
        XCTAssertEqual(session.servicesSubTab, .automation)

        _ = InternetView(session: session)
        _ = NetworkView(session: session)
        _ = ServicesView(session: session)
        _ = AutomationView(session: session)
        _ = ConfigProfilesSection(session: session, statusBanner: .constant(nil), errorMessage: .constant(nil))
        _ = SchedulerSection(session: session, statusBanner: .constant(nil), errorMessage: .constant(nil))
        _ = NetFirewallSection(session: session, statusBanner: .constant(nil), errorMessage: .constant(nil))
        _ = GeneralPowerView(session: session)
        _ = SecurityView(session: session)
        _ = NetworkToolsView(session: session)
        _ = LogsTelemetryView(session: session)
        _ = TelemetryHistoryCard(session: session)
        _ = SmsForwardingSheet(session: session)
        _ = UpdatesView(session: session)
        _ = PluginsView(session: session)
        _ = WanView(session: session)
    }
}
