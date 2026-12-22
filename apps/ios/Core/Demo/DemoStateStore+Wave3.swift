import Foundation

extension DemoStateStore {
    func runPing(_ req: PingRequest) throws -> PingResponse {
        let target = req.target.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !target.isEmpty else { throw Self.apiError(400, "bad_request", "Ping target is required.") }
        let count = min(max(req.count ?? 4, 1), 10)
        let output = """
        PING \(target): 56 data bytes
        64 bytes from \(target): seq=0 ttl=57 time=19.2 ms
        --- \(target) ping statistics ---
        \(count) packets transmitted, \(count) packets received, 0% packet loss
        """
        return PingResponse(
            ok: true,
            target: target,
            transmitted: count,
            received: count,
            packetLossPct: 0.0,
            avgRttMs: 19.2,
            output: output,
            durationMs: UInt64(count * 120)
        )
    }

    func runTraceroute(_ req: TracerouteRequest) throws -> TracerouteResponse {
        let target = req.target.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !target.isEmpty else { throw Self.apiError(400, "bad_request", "Traceroute target is required.") }
        let hops = [
            TracerouteHop(hop: 1, address: "10.0.0.1", rttMs: 14.1, timedOut: false),
            TracerouteHop(hop: 2, address: nil, rttMs: nil, timedOut: true),
            TracerouteHop(hop: 3, address: target, rttMs: 22.8, timedOut: false),
        ]
        let output = "1 10.0.0.1 14.1 ms\n2 * * *\n3 \(target) 22.8 ms"
        return TracerouteResponse(ok: true, target: target, hops: hops, output: output, durationMs: 840)
    }

    func runDnsLookup(_ req: DnsLookupRequest) throws -> DnsLookupResponse {
        let hostname = req.hostname.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !hostname.isEmpty else { throw Self.apiError(400, "bad_request", "Hostname is required.") }
        let recordType = req.recordType ?? .a
        let server = req.server?.trimmingCharacters(in: .whitespacesAndNewlines)
        let effectiveServer = (server?.isEmpty == false) ? server! : "1.1.1.1"
        let records: [String] = switch recordType {
        case .a: ["198.51.100.10"]
        case .aaaa: ["2001:db8::10"]
        case .txt: ["v=spf1 -all"]
        }
        return DnsLookupResponse(
            ok: true,
            hostname: hostname,
            recordType: recordType.rawValue,
            server: effectiveServer,
            records: records,
            durationMs: 28,
            error: nil
        )
    }

    func updateTrafficQuota(_ req: TrafficQuotaUpdateRequest) throws -> TrafficSummary {
        if let billingDay = req.billingDay, !(1...28).contains(billingDay) {
            throw Self.apiError(400, "bad_request", "Billing day must be between 1 and 28.")
        }
        if let daily = req.dailyLimitBytes {
            traffic.cellularQuota.dailyLimitBytes = daily > 0 ? daily : nil
        }
        if let monthly = req.monthlyLimitBytes {
            traffic.cellularQuota.monthlyLimitBytes = monthly > 0 ? monthly : nil
        }
        if let billingDay = req.billingDay {
            traffic.cellularQuota.billingDay = billingDay
        }
        if let enforceCap = req.enforceCap {
            traffic.cellularQuota.enforceCap = enforceCap
            let dailyHit = (traffic.cellularQuota.dailyLimitBytes ?? 0) > 0 && traffic.cellularQuota.dailyUsedBytes >= (traffic.cellularQuota.dailyLimitBytes ?? Int64.max)
            let monthlyHit = (traffic.cellularQuota.monthlyLimitBytes ?? 0) > 0 && traffic.cellularQuota.monthlyUsedBytes >= (traffic.cellularQuota.monthlyLimitBytes ?? Int64.max)
            traffic.cellularQuota.capEnforcedActive = enforceCap && (dailyHit || monthlyHit)
        }
        return traffic
    }

    func resetTraffic(scope: TrafficResetScope) -> TrafficSummary {
        switch scope {
        case .daily:
            traffic.cellularQuota.dailyUsedBytes = 0
        case .monthly:
            traffic.cellularQuota.monthlyUsedBytes = 0
        case .all:
            traffic.cellularQuota.dailyUsedBytes = 0
            traffic.cellularQuota.monthlyUsedBytes = 0
            for idx in traffic.interfaces.indices {
                traffic.interfaces[idx].rxBytes = 0
                traffic.interfaces[idx].txBytes = 0
                traffic.interfaces[idx].rxPackets = 0
            }
        }
        traffic.cellularQuota.capEnforcedActive = false
        return traffic
    }

    func updateNetConfig(_ req: NetConfig) throws -> NetConfig {
        let cleaned = req.customDnsServers
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        netConfig = NetConfig(ipv6TetherEnabled: req.ipv6TetherEnabled, customDnsServers: cleaned)
        return netConfig
    }

    func updateFirewallConfig(_ req: UserFirewallConfig) throws -> UserFirewallConfig {
        for rule in req.portForwards {
            guard (1...65535).contains(rule.externalPort), (1...65535).contains(rule.internalPort) else {
                throw Self.apiError(400, "bad_request", "Port numbers must be between 1 and 65535.")
            }
            guard !rule.internalIp.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                throw Self.apiError(400, "bad_request", "Port forward internal IP is required.")
            }
        }
        let cleanedDmz = req.dmzHost?.trimmingCharacters(in: .whitespacesAndNewlines)
        firewallConfig = UserFirewallConfig(
            firewallEnabled: req.firewallEnabled,
            ipBlocklist: req.ipBlocklist.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty },
            portForwards: req.portForwards,
            dmzHost: (cleanedDmz?.isEmpty == false) ? cleanedDmz : nil
        )
        return firewallConfig
    }

    func listAuthTokens() -> AuthTokenListResponse {
        AuthTokenListResponse(tokens: authTokens)
    }

    func createAuthToken(label: String, expiresInDays: Int?) -> AuthTokenCreatedResponse {
        let id = "tok_\(UUID().uuidString.prefix(8).lowercased())"
        let token = "llk_demo_\(UUID().uuidString.prefix(12).lowercased())"
        let now = Date()
        let expires = expiresInDays.map { now.addingTimeInterval(Double($0) * 86_400) }
        let summary = AuthTokenSummary(
            id: id,
            label: label,
            tokenPrefix: String(token.prefix(8)),
            createdAt: now,
            expiresAt: expires,
            lastUsedAt: nil
        )
        authTokens.insert(summary, at: 0)
        return AuthTokenCreatedResponse(
            id: id,
            label: label,
            token: token,
            qrPayload: "openlinklan://pair?token=\(token)",
            createdAt: now,
            expiresAt: expires
        )
    }

    func deleteAuthToken(id: String) throws -> AuthTokenRevokedResponse {
        guard let idx = authTokens.firstIndex(where: { $0.id == id }) else {
            throw Self.apiError(404, "not_found", "Token not found.")
        }
        authTokens.remove(at: idx)
        return AuthTokenRevokedResponse(id: id, revoked: true)
    }

    func changePassword(currentPassword: String, newPassword: String) throws -> ChangePasswordResponse {
        guard !currentPassword.isEmpty else {
            throw Self.apiError(400, "bad_request", "Current password is required.")
        }
        guard newPassword.count >= 8 else {
            throw Self.apiError(400, "bad_request", "New password must be at least 8 characters.")
        }
        return ChangePasswordResponse(ok: true)
    }

    func updateDeviceName(_ rawName: String) throws -> UpdateDeviceResponse {
        let trimmed = rawName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= 48 else {
            throw Self.apiError(400, "bad_request", "Device name must be 1 to 48 characters.")
        }
        status.deviceName = trimmed
        return UpdateDeviceResponse(deviceName: trimmed)
    }

    func rollbackOta() -> OtaStatus {
        otaStatus.trialActive = false
        otaStatus.trialSecondsRemaining = 0
        otaStatus.trialStatus = .rolledBack
        otaStatus.pendingVersion = nil
        otaStatus.lastRollbackReason = "Manual rollback triggered by user"
        otaStatus.progress = nil
        return otaStatus
    }

    func testObservability() -> ObservabilityTestResponse {
        observability.lastExportOkAt = ContractDateCodec.formatDate(Date())
        observability.lastError = nil
        observability.exportedSpans += 1
        return ObservabilityTestResponse(
            ok: true,
            durationMs: 42,
            traceId: "0123456789abcdef0123456789abcdef",
            error: nil
        )
    }
}
