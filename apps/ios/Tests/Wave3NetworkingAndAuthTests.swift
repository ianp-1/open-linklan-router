import XCTest
@testable import OpenLinklan

final class Wave3NetworkingAndAuthTests: XCTestCase {
    private let encoder = ContractDateCodec.makeEncoder()
    private let decoder = ContractDateCodec.makeDecoder()

    @MainActor
    func testPairDeepLinkOpensAuthSheetAndParsesPayload() {
        let nav = RouterNavigationStore()
        let validURL = URL(string: "openlinklan://pair?url=http%3A%2F%2F192.168.43.1%3A9090&token=llk_pair_test")!
        let result = nav.handleDeepLink(validURL)
        XCTAssertEqual(result?.host, "pair")
        XCTAssertTrue(nav.isAuthSheetPresented)
        XCTAssertEqual(nav.pendingPairingPayload?.endpoint, EndpointPolicy.wifiURL)
        XCTAssertEqual(nav.pendingPairingPayload?.token, "llk_pair_test")
        XCTAssertEqual(nav.pendingPairingURI, validURL.absoluteString)
        XCTAssertNil(nav.pendingPairingError)

        nav.consumePendingPairing()
        XCTAssertNil(nav.pendingPairingPayload)
        XCTAssertNil(nav.pendingPairingURI)
        XCTAssertNil(nav.pendingPairingError)

        nav.isAuthSheetPresented = false
        let badURL = URL(string: "openlinklan://pair?url=http%3A%2F%2F100.64.0.42%3A9090&token=bad")!
        _ = nav.handleDeepLink(badURL)
        XCTAssertTrue(nav.isAuthSheetPresented)
        XCTAssertNil(nav.pendingPairingPayload)
        XCTAssertNotNil(nav.pendingPairingError)
    }

    func testWave3ModelRoundTripAndPasswordRedaction() throws {
        let pingReq = PingRequest(target: "1.1.1.1", count: 4, timeoutS: 5, interfaceName: "ccmni1")
        XCTAssertEqual(try decoder.decode(PingRequest.self, from: encoder.encode(pingReq)), pingReq)

        let trReq = TracerouteRequest(target: "1.1.1.1", maxHops: 15, timeoutS: 3, interfaceName: nil)
        XCTAssertEqual(try decoder.decode(TracerouteRequest.self, from: encoder.encode(trReq)), trReq)

        let dnsReq = DnsLookupRequest(hostname: "example.com", server: "1.1.1.1", recordType: .aaaa)
        XCTAssertEqual(try decoder.decode(DnsLookupRequest.self, from: encoder.encode(dnsReq)), dnsReq)
        XCTAssertEqual(String(decoding: try encoder.encode(DnsRecordType.txt), as: UTF8.self), "\"TXT\"")

        let fw = UserFirewallConfig(
            firewallEnabled: true,
            ipBlocklist: ["198.51.100.10"],
            portForwards: [
                PortForwardRule(id: "pf-1", name: "SSH", proto: .both, externalPort: 2222, internalIp: "192.168.43.10", internalPort: 22, enabled: true)
            ],
            dmzHost: nil
        )
        XCTAssertEqual(try decoder.decode(UserFirewallConfig.self, from: encoder.encode(fw)), fw)

        let quotaReq = TrafficQuotaUpdateRequest(dailyLimitBytes: 1_000_000, monthlyLimitBytes: 5_000_000, billingDay: 15, enforceCap: true)
        XCTAssertEqual(try decoder.decode(TrafficQuotaUpdateRequest.self, from: encoder.encode(quotaReq)), quotaReq)

        let resetReq = TrafficResetRequest(scope: .monthly)
        XCTAssertEqual(try decoder.decode(TrafficResetRequest.self, from: encoder.encode(resetReq)), resetReq)

        let pwReq = ChangePasswordRequest(currentPassword: "old-secret-value", newPassword: "new-secret-value")
        XCTAssertFalse(pwReq.description.contains("old-secret-value"))
        XCTAssertFalse(pwReq.description.contains("new-secret-value"))
        XCTAssertFalse(pwReq.debugDescription.contains("old-secret-value"))
        XCTAssertTrue(pwReq.description.contains("<redacted>"))
        XCTAssertEqual(try decoder.decode(ChangePasswordResponse.self, from: encoder.encode(ChangePasswordResponse(ok: true))).ok, true)

        let delTok = AuthTokenRevokedResponse(id: "tok_1", revoked: true)
        XCTAssertEqual(try decoder.decode(AuthTokenRevokedResponse.self, from: encoder.encode(delTok)), delTok)

        let updDev = UpdateDeviceRequest(deviceName: "LA7-Travel")
        XCTAssertEqual(try decoder.decode(UpdateDeviceRequest.self, from: encoder.encode(updDev)), updDev)
    }

    func testWave3EndpointsInDemoMode() async throws {
        let tokenStore = InMemoryTokenStore(initialToken: "llk_active_owner")
        let client = AgentClient(tokenStore: tokenStore, demoMode: true)

        let ping = try await client.runPing(PingRequest(target: "1.1.1.1", count: 3))
        XCTAssertTrue(ping.ok)
        XCTAssertEqual(ping.received, 3)

        let trace = try await client.runTraceroute(TracerouteRequest(target: "1.1.1.1", maxHops: 10))
        XCTAssertTrue(trace.ok)
        XCTAssertFalse(trace.hops.isEmpty)

        let dns = try await client.runDnsLookup(DnsLookupRequest(hostname: "example.com", server: nil, recordType: .aaaa))
        XCTAssertTrue(dns.ok)
        XCTAssertEqual(dns.recordType, "AAAA")

        let netCfg = try await client.updateNetConfig(NetConfig(ipv6TetherEnabled: false, customDnsServers: ["9.9.9.9"]))
        XCTAssertFalse(netCfg.ipv6TetherEnabled)
        XCTAssertEqual(netCfg.customDnsServers, ["9.9.9.9"])

        let fw = try await client.updateFirewallConfig(
            UserFirewallConfig(
                firewallEnabled: true,
                ipBlocklist: ["198.51.100.20"],
                portForwards: [
                    PortForwardRule(id: "pf-2", name: "Web", proto: .tcp, externalPort: 8080, internalIp: "192.168.43.12", internalPort: 80, enabled: true)
                ],
                dmzHost: "192.168.43.12"
            )
        )
        XCTAssertEqual(fw.portForwards.count, 1)
        XCTAssertEqual(fw.dmzHost, "192.168.43.12")

        let quota = try await client.updateTrafficQuota(
            TrafficQuotaUpdateRequest(dailyLimitBytes: 100, monthlyLimitBytes: 500, billingDay: 12, enforceCap: true)
        )
        XCTAssertEqual(quota.cellularQuota.billingDay, 12)
        XCTAssertEqual(quota.cellularQuota.enforceCap, true)

        let reset = try await client.resetTraffic(scope: .all)
        XCTAssertEqual(reset.cellularQuota.dailyUsedBytes, 0)
        XCTAssertEqual(reset.cellularQuota.monthlyUsedBytes, 0)

        let updatedClient = try await client.updateClient(id: "cli_wifi_02", request: UpdateClientRequest(rateLimitMbps: 25))
        XCTAssertEqual(updatedClient.rateLimitMbps, 25)

        let minted = try await client.createToken(label: "iPad", expiresInDays: 90, saveToKeychain: false)
        let savedActive = try await tokenStore.loadToken(account: KeychainTokenStore.defaultAccount)
        XCTAssertEqual(savedActive, "llk_active_owner")

        let tokens = try await client.listAuthTokens()
        XCTAssertTrue(tokens.tokens.contains(where: { $0.id == minted.id }))

        let deleted = try await client.deleteAuthToken(id: minted.id)
        XCTAssertEqual(deleted.id, minted.id)
        XCTAssertTrue(deleted.revoked)

        let pwRes = try await client.changePassword(currentPassword: "old-password", newPassword: "new-password-123")
        XCTAssertTrue(pwRes.ok)

        let devRes = try await client.updateDeviceName("LA7-Road")
        XCTAssertEqual(devRes.deviceName, "LA7-Road")

        let obsTest = try await client.testObservability()
        XCTAssertTrue(obsTest.ok)

        let rolled = try await client.rollbackOta()
        XCTAssertEqual(rolled.trialStatus, .rolledBack)

        let setup = try await client.setupAuth(password: "initial-password-1")
        XCTAssertTrue(setup.setupComplete)

        let out = try await client.logout()
        XCTAssertFalse(out.authenticated)
    }
}
