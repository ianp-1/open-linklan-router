import XCTest
@testable import OpenLinklan

final class PlatformModelsAndStoresTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()

    func testDecodePlatformFixturesAndRoundTrip() throws {
        let plugins = try decoder.decode(PluginsListResponse.self, from: TestFixtures.data("plugins.json"))
        XCTAssertEqual(plugins.plugins.count, 1)
        XCTAssertEqual(plugins.totalRssBytes, 16_777_216)
        let first = try XCTUnwrap(plugins.plugins.first)
        XCTAssertEqual(first.manifest.id, "demo-dns")
        XCTAssertEqual(first.manifest.capabilities, [.dns, .uiProxy])
        XCTAssertEqual(first.manifest.configFields.count, 2)
        XCTAssertEqual(first.manifest.configFields[0].fieldType, .select)
        XCTAssertEqual(first.manifest.configFields[0].defaultValue, .string("standard"))
        XCTAssertEqual(first.status.state, .running)
        XCTAssertFalse(first.status.overRssLimit)
        XCTAssertEqual(try decoder.decode(PluginsListResponse.self, from: encoder.encode(plugins)), plugins)

        let vpn = try decoder.decode(VpnListResponse.self, from: TestFixtures.data("vpn.json"))
        XCTAssertEqual(vpn.backends.count, 1)
        XCTAssertEqual(vpn.backends[0].id, "wireguard")
        XCTAssertEqual(vpn.backends[0].tunnelIface, "wg0")
        XCTAssertEqual(vpn.backends[0].bypassPref, 5241)
        XCTAssertEqual(vpn.clientRoutes.count, 1)
        XCTAssertEqual(vpn.clientRoutes[0].ip, "192.168.43.20")
        XCTAssertEqual(try decoder.decode(VpnListResponse.self, from: encoder.encode(vpn)), vpn)

        let net = try decoder.decode(NetDiagnosticsResponse.self, from: TestFixtures.data("diagnostics-net.json"))
        XCTAssertEqual(net.netPlane.ipv4WanTable, "ccmni0")
        XCTAssertNil(net.netPlane.ipv6WanTable)
        XCTAssertTrue(net.netPlane.offloadDisabled)
        XCTAssertEqual(net.netPlane.offloadOwners, ["wireguard"])
        XCTAssertEqual(net.netPlane.lanInterfaces, ["ap0", "rndis0"])
        XCTAssertEqual(net.dns.desiredOwner, .doh(port: 5353))
        XCTAssertEqual(net.dns.effectiveOwner, .doh(port: 5353))
        XCTAssertFalse(net.dns.captiveBypass)
        XCTAssertEqual(net.recentCommands.count, 1)
        XCTAssertEqual(net.plugins.first?.id, "demo-dns")
        XCTAssertEqual(try decoder.decode(NetDiagnosticsResponse.self, from: encoder.encode(net)), net)
    }

    func testAdditivePlatformFieldsOnStatusAndBootstrap() throws {
        let legacyStatus = try decoder.decode(RouterStatus.self, from: TestFixtures.data("status.json"))
        XCTAssertNil(legacyStatus.activeVpnCount)
        XCTAssertNil(legacyStatus.activePluginCount)

        var enrichedStatus = legacyStatus
        enrichedStatus.activeVpnCount = 2
        enrichedStatus.activePluginCount = 1
        let decodedStatus = try decoder.decode(RouterStatus.self, from: encoder.encode(enrichedStatus))
        XCTAssertEqual(decodedStatus.activeVpnCount, 2)
        XCTAssertEqual(decodedStatus.activePluginCount, 1)

        let legacyBootstrap = try decoder.decode(BootstrapSnapshot.self, from: TestFixtures.data("bootstrap.json"))
        XCTAssertNil(legacyBootstrap.capabilities)
        XCTAssertNil(legacyBootstrap.plugins)
        XCTAssertNil(legacyBootstrap.tunnels)

        var enrichedBootstrap = legacyBootstrap
        enrichedBootstrap.capabilities = ["plugins", "vpn_wireguard"]
        enrichedBootstrap.plugins = DemoFixtures.netDiagnostics.plugins
        enrichedBootstrap.tunnels = DemoFixtures.vpnList.backends
        let decodedBootstrap = try decoder.decode(BootstrapSnapshot.self, from: encoder.encode(enrichedBootstrap))
        XCTAssertEqual(decodedBootstrap.capabilities, ["plugins", "vpn_wireguard"])
        XCTAssertEqual(decodedBootstrap.plugins?.first?.id, "demo-dns")
        XCTAssertEqual(decodedBootstrap.tunnels?.first?.id, "wireguard")
    }

    func testUnknownEnumFallbacksAndDnsOwnerRoundTrip() throws {
        struct Payload: Decodable {
            let capability: PluginCapability
            let state: PluginState
            let fieldType: PluginConfigFieldType
            let dnsOwner: DnsOwner
        }
        let json = """
        {
          "capability": "mesh_proxy",
          "state": "degraded",
          "field_type": "cidr_list",
          "dns_owner": { "kind": "adguard_future", "port": 5354 }
        }
        """
        let p = try decoder.decode(Payload.self, from: Data(json.utf8))
        XCTAssertEqual(p.capability, .unknown("mesh_proxy"))
        XCTAssertEqual(p.state, .unknown("degraded"))
        XCTAssertEqual(p.fieldType, .unknown("cidr_list"))
        XCTAssertEqual(p.dnsOwner, .unknown("adguard_future"))

        let owners: [DnsOwner] = [
            .stock,
            .doh(port: 5353),
            .vpnDns(backend: "wireguard", port: 5354),
            .plugin(id: "demo-dns", port: 5355),
        ]
        for owner in owners {
            XCTAssertEqual(try decoder.decode(DnsOwner.self, from: encoder.encode(owner)), owner)
        }
    }

    func testJsonValueEncodesWholeNumberAsExactInteger() throws {
        let intBytes = try encoder.encode(JsonValue.number(42.0))
        XCTAssertEqual(String(decoding: intBytes, as: UTF8.self), "42")
        let floatBytes = try encoder.encode(JsonValue.number(3.5))
        XCTAssertEqual(String(decoding: floatBytes, as: UTF8.self), "3.5")
    }

    func testWireGuardUpdateRequestRedactsSecrets() {
        let req = WireGuardUpdateRequest(
            endpoint: "198.51.100.10:51820",
            interfaceAddress: "10.66.66.2/32",
            peerPublicKey: "peer-pub-value",
            privateKey: "synthetic-private-key-material",
            presharedKey: "synthetic-preshared-key-material",
            allowedIps: ["0.0.0.0/0"],
            mtu: 1420,
            persistentKeepalive: 25,
            enabled: true,
            autoStart: true
        )
        XCTAssertFalse(req.description.contains("synthetic-private-key-material"))
        XCTAssertFalse(req.description.contains("synthetic-preshared-key-material"))
        XCTAssertFalse(req.debugDescription.contains("synthetic-private-key-material"))
        XCTAssertFalse(req.debugDescription.contains("synthetic-preshared-key-material"))
        XCTAssertTrue(req.description.contains("<redacted>"))
    }

    @MainActor
    func testAppSessionDecomposedStores() {
        let session = AppSession(demoMode: true)
        XCTAssertEqual(PrimaryTab.allCases, [.dashboard, .internet, .network, .services, .settings])
        XCTAssertEqual(InternetSubTab.allCases, [.esim, .bandsRf, .wan, .smsInbox, .atConsole])
        XCTAssertEqual(NetworkSubTab.allCases, [.clients, .wifiAp, .topology, .traffic])
        XCTAssertEqual(ServicesSubTab.allCases, [.vpn, .dns, .automation, .plugins])
        XCTAssertEqual(ServicesSubTab.plugins.title, "Plugins")

        session.navigation.servicesSubTab = .plugins
        XCTAssertEqual(session.servicesSubTab, .plugins)
        session.openWanServices()
        XCTAssertEqual(session.navigation.selectedTab, .internet)
        XCTAssertEqual(session.navigation.internetSubTab, .wan)
        session.openAlerts()
        XCTAssertEqual(session.navigation.selectedTab, .services)
        XCTAssertEqual(session.navigation.servicesSubTab, .automation)
        for dest: SettingsDestination in [
            .generalPower, .batteryThermals, .lcdSettings, .controls,
            .security, .updates, .cleanup, .networkTools, .logsTelemetry,
        ] {
            session.openSettings(dest)
            XCTAssertEqual(session.navigation.selectedTab, .settings)
            XCTAssertEqual(session.navigation.settingsPath, [dest])
        }

        XCTAssertEqual(session.telemetryStore.status.deviceName, DemoFixtures.status.deviceName)
        XCTAssertEqual(session.telemetryStore.health.status, DemoFixtures.health.status)
        XCTAssertFalse(session.telemetryStore.clientsResponse.clients.isEmpty)

        XCTAssertNotNil(session.cellularStore.simSlot)
        XCTAssertNotNil(session.cellularStore.euicc)
        session.cellularStore.clearCellularCache()
        XCTAssertNil(session.cellularStore.simSlot)
        XCTAssertNil(session.cellularStore.euicc)

        XCTAssertNotNil(session.servicesStore.wanStatus)
        XCTAssertTrue(session.servicesStore.capabilities?.contains("plugins") == true)
        XCTAssertEqual(session.servicesStore.pluginsSummary?.first?.id, "demo-dns")
        XCTAssertEqual(session.servicesStore.tunnels?.first?.id, "wireguard")
        session.servicesStore.clearPlatformCache()
        XCTAssertNil(session.servicesStore.capabilities)
        XCTAssertNil(session.servicesStore.pluginsSummary)
        XCTAssertNil(session.servicesStore.tunnels)
    }

    func testDemoPluginLifecycleAndConfigSecrets() async throws {
        let client = AgentClient(demoMode: true)

        // Install valid manifest & reject invalid id
        let toml = """
        id = "sidecar-one"
        name = "Sidecar One"
        version = "1.2.3"
        binary = "bin/sidecar-one"
        capabilities = ["background"]
        max_rss_mb = 32
        autostart = true
        """
        let installed = try await client.installPlugin(PluginInstallRequest(manifestToml: toml))
        XCTAssertEqual(installed.manifest.id, "sidecar-one")
        XCTAssertEqual(installed.status.state, .stopped)

        do {
            _ = try await client.installPlugin(PluginInstallRequest(manifestToml: "id = \"BAD_ID!\""))
            XCTFail("Expected 400 for invalid plugin id")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 400)
        }

        let started = try await client.startPlugin(id: "sidecar-one")
        XCTAssertEqual(started.status.state, .running)
        let restarted = try await client.restartPlugin(id: "sidecar-one")
        XCTAssertEqual(restarted.status.state, .running)
        XCTAssertEqual(restarted.status.restartCount, 1)
        let stopped = try await client.stopPlugin(id: "sidecar-one")
        XCTAssertEqual(stopped.status.state, .stopped)

        let logs = try await client.fetchPluginLogs(id: "sidecar-one")
        XCTAssertTrue(logs.lines.contains(where: { $0.contains("started") }))
        XCTAssertTrue(logs.lines.contains(where: { $0.contains("restarted") }))
        XCTAssertTrue(logs.lines.contains(where: { $0.contains("stopped") }))

        // Config secret masking, omit-preserves, null-clears
        let savedSecret = try await client.updatePluginConfig(id: "demo-dns", values: ["api_secret": .string("synthetic-token")])
        XCTAssertEqual(savedSecret.secretPresent["api_secret"], true)
        XCTAssertEqual(savedSecret.values["api_secret"], .string("••••••"))

        let preserved = try await client.updatePluginConfig(id: "demo-dns", values: ["mode": .string("strict")])
        XCTAssertEqual(preserved.values["mode"], .string("strict"))
        XCTAssertEqual(preserved.secretPresent["api_secret"], true)
        XCTAssertEqual(preserved.values["api_secret"], .string("••••••"))

        let cleared = try await client.updatePluginConfig(id: "demo-dns", values: ["api_secret": .null])
        XCTAssertEqual(cleared.secretPresent["api_secret"], false)
        XCTAssertNil(cleared.values["api_secret"])

        // Uninstall removes plugin and subsequent lookup returns 404
        try await client.uninstallPlugin(id: "sidecar-one")
        do {
            _ = try await client.getPlugin(id: "sidecar-one")
            XCTFail("Expected 404 after uninstall")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 404)
        }
    }

    func testDemoWireGuardRoutesAndNetDiagnostics() async throws {
        let client = AgentClient(demoMode: true)
        let initial = try await client.fetchWireGuard()
        XCTAssertTrue(initial.privateKeyConfigured)
        XCTAssertFalse(initial.presharedKeyConfigured)

        // Reject invalid MTU (500 -> 400)
        do {
            _ = try await client.updateWireGuard(
                WireGuardUpdateRequest(
                    endpoint: initial.endpoint,
                    interfaceAddress: initial.interfaceAddress,
                    peerPublicKey: initial.peerPublicKey,
                    allowedIps: initial.allowedIps,
                    mtu: 500,
                    persistentKeepalive: initial.persistentKeepalive,
                    enabled: true,
                    autoStart: true
                )
            )
            XCTFail("Expected 400 for out-of-range MTU")
        } catch let AgentClientError.api(statusCode, error) {
            XCTAssertEqual(statusCode, 400)
            XCTAssertEqual(error.code, "bad_request")
        }

        // Omitted private key is preserved; setting PSK then omitting preserves PSK
        let withPsk = try await client.updateWireGuard(
            WireGuardUpdateRequest(
                endpoint: initial.endpoint,
                interfaceAddress: initial.interfaceAddress,
                peerPublicKey: initial.peerPublicKey,
                privateKey: nil,
                presharedKey: "synthetic-psk",
                allowedIps: ["0.0.0.0/0", "::/0"],
                mtu: 1380,
                persistentKeepalive: 30,
                enabled: true,
                autoStart: false
            )
        )
        XCTAssertTrue(withPsk.privateKeyConfigured)
        XCTAssertTrue(withPsk.presharedKeyConfigured)
        XCTAssertEqual(withPsk.mtu, 1380)
        XCTAssertFalse(withPsk.autoStart)

        let keptPsk = try await client.updateWireGuard(
            WireGuardUpdateRequest(
                endpoint: withPsk.endpoint,
                interfaceAddress: withPsk.interfaceAddress,
                peerPublicKey: withPsk.peerPublicKey,
                privateKey: nil,
                presharedKey: nil,
                allowedIps: withPsk.allowedIps,
                mtu: 1420,
                persistentKeepalive: 25,
                enabled: true,
                autoStart: true
            )
        )
        XCTAssertTrue(keptPsk.privateKeyConfigured)
        XCTAssertTrue(keptPsk.presharedKeyConfigured)

        let down = try await client.wireGuardDown()
        XCTAssertFalse(down.status.running)
        XCTAssertFalse(down.status.connected)
        let up = try await client.wireGuardUp()
        XCTAssertTrue(up.status.running)
        XCTAssertTrue(up.status.connected)

        // Client routes add / update / delete reflected in net diagnostics
        let added = try await client.setClientVpnRoute(ClientRouteRequest(ip: "192.168.43.55", table: "5241"))
        XCTAssertEqual(added.ip, "192.168.43.55")
        let updated = try await client.setClientVpnRoute(ClientRouteRequest(ip: "192.168.43.55", table: "5242"))
        XCTAssertEqual(updated.pref, added.pref)
        XCTAssertEqual(updated.table, "5242")

        let diag = try await client.fetchNetDiagnostics()
        XCTAssertTrue(diag.netPlane.clientRoutes.contains(where: { $0.ip == "192.168.43.55" && $0.table == "5242" }))
        XCTAssertEqual(diag.dns.desiredOwner, .doh(port: 5353))
        XCTAssertEqual(diag.plugins.first?.id, "demo-dns")

        try await client.deleteClientVpnRoute(ip: "192.168.43.55")
        let diagAfter = try await client.fetchNetDiagnostics()
        XCTAssertFalse(diagAfter.netPlane.clientRoutes.contains(where: { $0.ip == "192.168.43.55" }))
    }
}
