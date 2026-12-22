import XCTest
@testable import OpenLinklan

final class SimEndpointOverrideTests: XCTestCase {
    func testSimOverrideAcceptsLoopbackLocalAndHttpsURLs() {
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url", "http://127.0.0.1:19090"], environment: [:])?.absoluteString, "http://127.0.0.1:19090")
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url=http://localhost:9090"], environment: [:])?.absoluteString, "http://localhost:9090")
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url", "http://192.168.43.1:9090"], environment: [:])?.absoluteString, "http://192.168.43.1:9090")
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url", "http://192.168.42.1:9090"], environment: [:])?.absoluteString, "http://192.168.42.1:9090")
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url", "https://100.64.0.42:9443"], environment: [:])?.absoluteString, "https://100.64.0.42:9443")
    }

    func testSimOverrideEnvVarFallbackAndCliPrecedence() {
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan"], environment: ["LINKLAN_SIM_URL": "  http://127.0.0.1:9191  "])?.absoluteString, "http://127.0.0.1:9191")
        XCTAssertEqual(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url", "http://127.0.0.1:9292"], environment: ["LINKLAN_SIM_URL": "http://127.0.0.1:9191"])?.absoluteString, "http://127.0.0.1:9292")
        XCTAssertNil(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url", "http://example.com:9090"], environment: ["LINKLAN_SIM_URL": "http://127.0.0.1:9191"]))
    }

    func testSimOverrideRejectsInvalidAndInsecureURLs() {
        for raw in ["", "   ", "127.0.0.1:9090", "ftp://127.0.0.1:9090", "http://example.com:9090", "http://100.64.0.42:9090", "http://la7-5g.local:9090", "http://127.0.0.1:99999", "http://user:pass@127.0.0.1:9090", "http://127.0.0.1:9090/with space"] {
            XCTAssertNil(EndpointPolicy.validateSimOverrideURL(raw), "Expected rejection for: \(raw)")
        }
        XCTAssertNil(EndpointPolicy.simOverrideURL(arguments: ["OpenLinklan", "-sim-url"], environment: [:]))
    }

    @MainActor
    func testAppSessionBindsDirectlyToSimOverrideURL() async {
        let simURL = URL(string: "http://127.0.0.1:19090")!
        MockURLProtocol.setHandler(forHost: "127.0.0.1:19090") { request in
            switch request.url?.path {
            case "/api/bootstrap":
                guard var snap = try? ContractDateCodec.makeDecoder().decode(BootstrapSnapshot.self, from: TestFixtures.data("bootstrap.json")) else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                snap.status.deviceName = "LA7-SIM"
                snap.status.version = "1.0.0-sim"
                guard let body = try? ContractDateCodec.makeEncoder().encode(snap) else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                return (httpResponse(request.url!), body)
            case "/api/status":
                let json = #"{"device_name":"LA7-SIM","version":"1.0.0-sim","active_slot":"a","stock_lcd_mode":"apps-lcd","sim_slot":1,"carrier_name":"SimCarrier 5G","network_mode":"5G NR SA","ca_summary":"n78 100 MHz","primary_band":"n78","rsrp":-81.0,"sinr":21.0,"rsrq":-8.0,"rssi":-54.0,"signal_quality":"strong","dl_mbps":210.5,"ul_mbps":44.2,"nr_mode":"sa-nsa","airplane_mode":false,"mobile_data_enabled":true,"data_roaming_enabled":false,"lan_ip":"192.168.43.1","usb_ip":"192.168.42.1","wan_ip":"203.0.113.20","tailscale_ip":"100.64.0.42","tailscale_connected":true,"doh_enabled":true,"clients_count":2,"battery_pct":84,"charging_state":"capped","enable_sc":true,"sc_tuisoc":80,"uptime_s":300,"timestamp":"2026-12-18T10:00:00Z"}"#
                return (httpResponse(request.url!), Data(json.utf8))
            case "/api/health":
                let json = #"{"status":"ok","rss_bytes":4096000,"fd_count":24,"uptime_s":300,"active_slot":"a","version":"1.0.0-sim","build_seq":7,"trial_active":false,"trial_seconds_remaining":0,"rild_connected":true,"last_panic_summary":null,"last_rollback_reason":null,"timestamp":"2026-12-18T10:00:00Z"}"#
                return (httpResponse(request.url!), Data(json.utf8))
            case "/api/esim/euicc":
                guard let body = try? TestFixtures.data("esim-euicc.json") else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                return (httpResponse(request.url!), body)
            case "/api/modem/sim-slot":
                guard let body = try? TestFixtures.data("modem-sim-slot.json") else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                return (httpResponse(request.url!), body)
            case "/api/esim/notifications":
                guard let body = try? TestFixtures.data("esim-notifications.json") else {
                    return (httpResponse(request.url!, status: 500), Data())
                }
                return (httpResponse(request.url!), body)
            default:
                return (httpResponse(request.url!, headers: ["Content-Type": "text/event-stream"]), Data(": keepalive\n\n".utf8))
            }
        }
        defer { MockURLProtocol.removeHandler(forHost: "127.0.0.1:19090") }

        let session = AppSession(simOverrideURL: simURL, tokenStore: InMemoryTokenStore(initialToken: "llk_sim_test_token"), protocolClasses: [MockURLProtocol.self])
        XCTAssertFalse(session.isDemoMode)
        XCTAssertEqual(session.endpoint, ResolvedEndpoint(url: simURL, transport: .simOverride))
        XCTAssertEqual(session.discovery.candidateList(), [ResolvedEndpoint(url: simURL, transport: .simOverride)])

        await session.bootstrap()
        let clientURL = await session.client.currentBaseURL()
        XCTAssertEqual(clientURL, simURL)
        XCTAssertEqual(session.status.deviceName, "LA7-SIM")
        XCTAssertEqual(session.health.version, "1.0.0-sim")
        for _ in 0..<20 where session.euicc == nil || session.simSlot == nil || session.esimNotifications == nil {
            try? await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertNotNil(session.euicc)
        XCTAssertNotNil(session.simSlot)
        XCTAssertNotNil(session.esimNotifications)
        session.discovery.stopMonitoring()
        session.sseClient?.stop()
    }
}
