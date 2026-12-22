import Foundation

extension DemoStateStore {
    // MARK: - Data-Plane

    func updateDataplane(_ req: DataplaneUpdateRequest) throws -> DataplaneStatus {
        if req.reapplyTuner == true {
            dataplane.tuner.applied = true
            dataplane.tuner.lastAppliedAt = Date()
        }
        if let qos = req.qos {
            guard (1...2000).contains(qos.downloadMbps), (1...2000).contains(qos.uploadMbps) else {
                throw Self.apiError(400, "bad_request", "QoS speeds must be between 1 and 2000 Mbps")
            }
            for cap in qos.clientCaps {
                if let dl = cap.downloadMbps, !(1...2000).contains(dl) {
                    throw Self.apiError(400, "bad_request", "Client download cap must be 1..=2000 Mbps")
                }
                if let ul = cap.uploadMbps, !(1...2000).contains(ul) {
                    throw Self.apiError(400, "bad_request", "Client upload cap must be 1..=2000 Mbps")
                }
            }
            dataplane.qos = qos
        }
        if let ttl = req.ttl {
            guard (1...255).contains(ttl.ipv4Ttl), (1...255).contains(ttl.ipv6Hl) else {
                throw Self.apiError(400, "bad_request", "TTL/HL must be between 1 and 255")
            }
            dataplane.ttl = ttl
        }
        var owners: [String] = []
        if dataplane.qos.enabled { owners.append("qos") }
        if dataplane.ttl.enabled { owners.append("ttl") }
        if tailscale.running { owners.append("tailscale") }
        if wireGuard.status.running { owners.append("wireguard") }
        dataplane.bpfOffload.bypassOwners = owners
        dataplane.bpfOffload.effectivelyBypassed = !owners.isEmpty
        return dataplane
    }

    // MARK: - Wi-Fi ACS

    func triggerWifiAcs(_ req: WifiAcsRequest) -> WifiAcsResponse {
        var resp = wifiAcs
        resp.scannedAt = Date()
        resp.currentChannel = softAp.channel
        if req.apply == true, let recommended = resp.recommendedChannel {
            softAp.channel = recommended
            resp.switched = true
            resp.currentChannel = recommended
        } else {
            resp.switched = false
        }
        wifiAcs = resp
        return resp
    }

    // MARK: - DNS Ad-Blocker

    func updateAdblock(_ req: AdblockUpdateRequest) throws -> AdblockStatus {
        let validateList: ([String]) throws -> [String] = { list in
            try list.map { raw in
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                guard !trimmed.isEmpty, !trimmed.contains(" ") else {
                    throw Self.apiError(400, "bad_request", "Invalid domain entry: \(raw)")
                }
                return trimmed
            }
        }
        adblock.enabled = req.enabled
        if let localLanDns = req.localLanDns {
            adblock.localLanDns = localLanDns
        }
        if let deny = req.customDeny {
            adblock.customDeny = try validateList(deny)
        }
        if let allow = req.customAllow {
            adblock.customAllow = try validateList(allow)
        }
        if let blocklist = req.blocklistDomains {
            adblock.blocklistEntries = try validateList(blocklist).count
        }
        adblock.lastUpdatedAt = Date()
        return adblock
    }

    // MARK: - Multi-Profile WireGuard, Kill Switch & Client Policies

    func upsertWireGuardProfile(_ req: WireGuardProfileUpsertRequest) throws -> WireGuardProfilesResponse {
        let name = req.name.trimmingCharacters(in: .whitespacesAndNewlines)
        let endpoint = req.endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        let iface = req.interfaceAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        let peerPub = req.peerPublicKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !endpoint.isEmpty, !iface.isEmpty, !peerPub.isEmpty, !req.allowedIps.isEmpty else {
            throw Self.apiError(400, "bad_request", "name, endpoint, interface_address, peer_public_key, and allowed_ips are required")
        }
        let mtu = req.mtu ?? 1420
        guard (1280...9000).contains(mtu) else {
            throw Self.apiError(400, "bad_request", "mtu must be 1280..=9000")
        }
        let id = req.id?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
            ?? name.lowercased().replacingOccurrences(of: " ", with: "-")
        let existing = wireGuardProfiles.profiles.first(where: { $0.id == id })
        let privOk = req.privateKey.map { !$0.isEmpty } ?? existing?.privateKeyConfigured ?? false
        guard privOk else {
            throw Self.apiError(400, "bad_request", "private_key is required for new WireGuard profile")
        }
        let pskOk = req.presharedKey.map { !$0.isEmpty } ?? existing?.presharedKeyConfigured ?? false
        let activate = req.activate ?? (wireGuardProfiles.activeProfileId == nil)
        let summary = WireGuardProfileSummary(
            id: id,
            name: name,
            active: activate,
            endpoint: endpoint,
            interfaceAddress: iface,
            peerPublicKey: peerPub,
            allowedIps: req.allowedIps,
            dns: req.dns,
            mtu: mtu,
            persistentKeepalive: req.persistentKeepalive,
            privateKeyConfigured: privOk,
            presharedKeyConfigured: pskOk
        )
        if let idx = wireGuardProfiles.profiles.firstIndex(where: { $0.id == id }) {
            wireGuardProfiles.profiles[idx] = summary
        } else {
            wireGuardProfiles.profiles.append(summary)
        }
        if activate {
            activateWireGuardProfile(id: id)
        }
        return wireGuardProfiles
    }

    func deleteWireGuardProfile(id: String) throws -> WireGuardProfilesResponse {
        guard let idx = wireGuardProfiles.profiles.firstIndex(where: { $0.id == id }) else {
            throw Self.apiError(404, "not_found", "WireGuard profile '\(id)' not found")
        }
        let wasActive = wireGuardProfiles.profiles[idx].active
        wireGuardProfiles.profiles.remove(at: idx)
        if wasActive {
            if let firstId = wireGuardProfiles.profiles.first?.id {
                activateWireGuardProfile(id: firstId)
            } else {
                wireGuardProfiles.activeProfileId = nil
                wireGuard.activeProfileId = nil
            }
        }
        return wireGuardProfiles
    }

    func importWireGuardConf(_ req: WireGuardImportConfRequest) throws -> WireGuardProfilesResponse {
        var fields: [String: String] = [:]
        for raw in req.conf.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty || line.hasPrefix("#") || line.hasPrefix("[") { continue }
            guard let eq = line.firstIndex(of: "=") else { continue }
            let key = line[..<eq].trimmingCharacters(in: .whitespaces).lowercased()
            let val = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            fields[key] = val
        }
        guard let endpoint = fields["endpoint"], !endpoint.isEmpty,
              let address = fields["address"], !address.isEmpty,
              let peerPub = fields["publickey"], !peerPub.isEmpty,
              let privKey = fields["privatekey"], !privKey.isEmpty else {
            throw Self.apiError(400, "bad_request", "WireGuard .conf requires PrivateKey, Address, PublicKey, and Endpoint")
        }
        let allowed = (fields["allowedips"] ?? "0.0.0.0/0")
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        let dns = (fields["dns"] ?? "")
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        let name = req.name?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty ?? "Imported Profile"
        return try upsertWireGuardProfile(
            WireGuardProfileUpsertRequest(
                id: req.id,
                name: name,
                endpoint: endpoint,
                interfaceAddress: address,
                peerPublicKey: peerPub,
                privateKey: privKey,
                presharedKey: fields["presharedkey"],
                allowedIps: allowed.isEmpty ? ["0.0.0.0/0"] : allowed,
                dns: dns,
                mtu: fields["mtu"].flatMap(Int.init),
                persistentKeepalive: fields["persistentkeepalive"].flatMap(Int.init),
                activate: req.activate ?? true
            )
        )
    }

    func setVpnKillSwitch(enabled: Bool) -> VpnListResponse {
        vpn.killSwitch = enabled
        wireGuard.killSwitch = enabled
        wireGuardProfiles.killSwitch = enabled
        return vpn
    }

    func setClientVpnPolicy(_ req: ClientVpnPolicyRequest) throws -> ClientVpnPolicyEntry {
        let resolvedClientId = req.clientId?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
            ?? req.ip?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
            ?? req.mac?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
        guard let clientId = resolvedClientId else {
            throw Self.apiError(400, "bad_request", "client_id, ip, or mac is required")
        }
        let table: String? = switch req.policy {
        case .wireguard: "5241"
        case .tailscale: "52"
        case .direct: "main"
        default: nil
        }
        let entry = ClientVpnPolicyEntry(
            clientId: clientId,
            mac: req.mac,
            ip: req.ip,
            policy: req.policy,
            table: table,
            pref: table != nil ? 5301 : nil
        )
        var policies = vpn.clientPolicies ?? []
        policies.removeAll { $0.clientId == clientId || (req.ip != nil && $0.ip == req.ip) }
        if req.policy != .defaultPolicy {
            policies.append(entry)
        }
        vpn.clientPolicies = policies
        return entry
    }

    private func activateWireGuardProfile(id: String) {
        wireGuardProfiles.activeProfileId = id
        for i in wireGuardProfiles.profiles.indices {
            wireGuardProfiles.profiles[i].active = (wireGuardProfiles.profiles[i].id == id)
        }
        if let active = wireGuardProfiles.profiles.first(where: { $0.id == id }) {
            wireGuard.activeProfileId = active.id
            wireGuard.endpoint = active.endpoint
            wireGuard.interfaceAddress = active.interfaceAddress
            wireGuard.peerPublicKey = active.peerPublicKey
            wireGuard.allowedIps = active.allowedIps
            wireGuard.mtu = active.mtu
            wireGuard.persistentKeepalive = active.persistentKeepalive
            wireGuard.privateKeyConfigured = active.privateKeyConfigured
            wireGuard.presharedKeyConfigured = active.presharedKeyConfigured
            wireGuard.status.endpoint = active.endpoint
        }
    }

    // MARK: - Desk Battery Care Top-Up & Thermal Governor

    func setPowerTopUp(_ req: PowerTopUpRequest) throws -> PowerChargingStatus {
        if let timeout = req.timeoutS, !(300...43200).contains(timeout) {
            throw Self.apiError(400, "bad_request", "timeout_s must be between 300 and 43200")
        }
        charging.topUpActive = req.enabled
        charging.topUpRemainingS = req.enabled ? (req.timeoutS ?? 7200) : nil
        if req.enabled {
            charging.chargingState = .charging
        } else {
            charging.chargingState = charging.enableSc && charging.batteryPct >= charging.scTuisoc ? .capped : .charging
        }
        return charging
    }

    func updateThermalGovernor(_ req: ThermalGovernorUpdateRequest) -> ThermalGovernorResponse {
        thermalGovernor.configuredProfile = req.profile
        switch req.profile {
        case .auto:
            thermalGovernor.effectiveProfile = .performance
            thermalGovernor.cpuCaps = CpuFreqCaps(littleMaxKhz: nil, bigMaxKhz: nil)
        case .performance:
            thermalGovernor.effectiveProfile = .performance
            thermalGovernor.cpuCaps = CpuFreqCaps(littleMaxKhz: nil, bigMaxKhz: nil)
        case .balanced:
            thermalGovernor.effectiveProfile = .balanced
            thermalGovernor.cpuCaps = CpuFreqCaps(littleMaxKhz: 1_800_000, bigMaxKhz: 2_000_000)
        case .eco:
            thermalGovernor.effectiveProfile = .eco
            thermalGovernor.cpuCaps = CpuFreqCaps(littleMaxKhz: 1_400_000, bigMaxKhz: 1_600_000)
        default:
            thermalGovernor.effectiveProfile = req.profile
        }
        status.powerProfile = thermalGovernor.effectiveProfile
        status.thermalStage = thermalGovernor.stage
        return thermalGovernor
    }
}

private extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}
