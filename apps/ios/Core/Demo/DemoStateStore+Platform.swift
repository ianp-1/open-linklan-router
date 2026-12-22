import Foundation

extension DemoStateStore {
    private static let secretMask = "••••••"

    private static func isValidPluginId(_ id: String) -> Bool {
        let bytes = Array(id.utf8)
        let ok: (UInt8) -> Bool = { ($0 >= 97 && $0 <= 122) || ($0 >= 48 && $0 <= 57) }
        return !bytes.isEmpty && bytes.count <= 32 && ok(bytes[0]) && bytes.dropFirst().allSatisfy { ok($0) || $0 == 45 }
    }

    func pluginSummaries() -> [PluginSummary] {
        plugins.plugins.map { d in
            PluginSummary(
                id: d.manifest.id, name: d.manifest.name, version: d.manifest.version,
                capabilities: d.manifest.capabilities, state: d.status.state,
                uiEnabled: d.manifest.capabilities.contains(.uiProxy) && d.manifest.uiPort != nil,
                uiPort: d.manifest.uiPort, autostart: d.manifest.autostart, overRssLimit: d.status.overRssLimit
            )
        }
    }

    func syncRouterStatusPlatformCounts() {
        plugins.totalRssBytes = plugins.plugins.reduce(UInt64(0)) { $0 &+ ($1.status.rssBytes ?? 0) }
        status.activeVpnCount = vpn.backends.filter { $0.running || $0.connected }.count
        status.activePluginCount = plugins.plugins.filter { $0.status.state == .running }.count
    }

    func installPlugin(_ req: PluginInstallRequest) throws -> PluginDetail {
        let fields = Dictionary(uniqueKeysWithValues: req.manifestToml.split(whereSeparator: \.isNewline).compactMap { raw -> (String, String)? in
            let line = raw.trimmingCharacters(in: .whitespaces)
            guard !line.isEmpty, !line.hasPrefix("#"), !line.hasPrefix("["), let eq = line.firstIndex(of: "=") else { return nil }
            let key = line[..<eq].trimmingCharacters(in: .whitespaces)
            let val = line[line.index(after: eq)...].trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            return key.isEmpty || val.isEmpty ? nil : (key, val)
        })
        guard let id = fields["id"], Self.isValidPluginId(id) else {
            throw Self.apiError(400, "bad_request", "plugin id must be 1..=32 lowercase alphanumeric or hyphen chars")
        }
        if plugins.plugins.contains(where: { $0.manifest.id == id && $0.status.state == .running }) {
            throw Self.apiError(409, "conflict", "stop plugin '\(id)' before updating its manifest")
        }
        let caps = (fields["capabilities"] ?? "").trimmingCharacters(in: CharacterSet(charactersIn: "[]")).split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces.union(CharacterSet(charactersIn: "\""))) }
            .filter { !$0.isEmpty }.map(PluginCapability.init(rawValue:))
        let maxRss = fields["max_rss_mb"].flatMap(Int.init)
        let manifest = PluginManifest(
            id: id, name: fields["name"] ?? id, version: fields["version"] ?? "0.1.0",
            description: fields["description"] ?? "", binary: fields["binary"] ?? "bin/\(id)",
            sha256: fields["sha256"] ?? String(repeating: "0", count: 64), capabilities: caps,
            uiPort: fields["ui_port"].flatMap(Int.init), dnsPort: fields["dns_port"].flatMap(Int.init),
            maxRssMb: maxRss, autostart: fields["autostart"] == "true"
        )
        let detail = PluginDetail(manifest: manifest, status: PluginRuntimeStatus(id: id, state: .stopped, maxRssMb: maxRss, overRssLimit: false, restartCount: 0))
        if let idx = plugins.plugins.firstIndex(where: { $0.manifest.id == id }) { plugins.plugins[idx] = detail }
        else { plugins.plugins.append(detail) }
        pluginLogs[id] = ["\(ContractDateCodec.formatDate(Date())) stdout installed \(id) v\(manifest.version)"]
        pluginRawConfigs[id] = pluginRawConfigs[id] ?? [:]
        syncRouterStatusPlatformCounts()
        return detail
    }

    func getPlugin(id: String) throws -> PluginDetail { plugins.plugins[try pluginIndex(id: id)] }

    func uninstallPlugin(id: String) throws {
        guard Self.isValidPluginId(id) else { throw Self.apiError(400, "bad_request", "invalid plugin id") }
        plugins.plugins.removeAll { $0.manifest.id == id }
        pluginLogs.removeValue(forKey: id)
        pluginRawConfigs.removeValue(forKey: id)
        syncRouterStatusPlatformCounts()
    }

    func startPlugin(id: String) throws -> PluginDetail { try setPluginState(id: id, running: true, restarted: false) }
    func stopPlugin(id: String) throws -> PluginDetail { try setPluginState(id: id, running: false, restarted: false) }
    func restartPlugin(id: String) throws -> PluginDetail { try setPluginState(id: id, running: true, restarted: true) }

    func fetchPluginLogs(id: String) throws -> PluginLogsResponse {
        _ = try pluginIndex(id: id)
        return PluginLogsResponse(id: id, lines: pluginLogs[id] ?? [])
    }

    func fetchPluginConfig(id: String) throws -> PluginConfigView {
        buildConfigView(manifest: try getPlugin(id: id).manifest, raw: pluginRawConfigs[id] ?? [:])
    }

    func updatePluginConfig(id: String, values updates: [String: JsonValue]) throws -> PluginConfigView {
        let manifest = try getPlugin(id: id).manifest
        var merged = pluginRawConfigs[id] ?? [:]
        for (key, value) in updates {
            guard let field = manifest.configFields.first(where: { $0.key == key }) else {
                throw Self.apiError(400, "bad_request", "unknown config field '\(key)'")
            }
            if value == .null {
                if field.required { throw Self.apiError(400, "bad_request", "required config field '\(key)' cannot be null") }
                merged.removeValue(forKey: key)
                continue
            }
            guard Self.isValidConfigValue(field: field, value: value) else {
                throw Self.apiError(400, "bad_request", "invalid value for config field '\(key)'")
            }
            merged[key] = value
        }
        for field in manifest.configFields where field.required {
            let eff = merged[field.key] ?? field.defaultValue
            let missing: Bool = switch eff { case nil, .null: true; case .string(let s): s.isEmpty; default: false }
            if missing { throw Self.apiError(400, "bad_request", "required config field '\(field.key)' is missing") }
        }
        pluginRawConfigs[id] = merged
        return buildConfigView(manifest: manifest, raw: merged)
    }

    // MARK: - VPN & WireGuard

    func updateWireGuard(_ req: WireGuardUpdateRequest) throws -> WireGuardConfigStatus {
        let endpoint = req.endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        let ifaceAddr = req.interfaceAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        let peerPub = req.peerPublicKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if let mtu = req.mtu, !(1280...9000).contains(mtu) {
            throw Self.apiError(400, "bad_request", "mtu must be in 1280..=9000")
        }
        let nextPriv = req.privateKey.map { !$0.isEmpty } ?? wireGuard.privateKeyConfigured
        guard nextPriv else { throw Self.apiError(400, "bad_request", "wireguard private_key is not configured") }
        guard !endpoint.isEmpty, !ifaceAddr.isEmpty, !peerPub.isEmpty, !req.allowedIps.isEmpty else {
            throw Self.apiError(400, "bad_request", "endpoint, interface_address, peer_public_key, and allowed_ips are required")
        }
        wireGuard.enabled = req.enabled
        wireGuard.autoStart = req.autoStart
        wireGuard.endpoint = endpoint
        wireGuard.interfaceAddress = ifaceAddr
        wireGuard.peerPublicKey = peerPub
        wireGuard.allowedIps = req.allowedIps
        wireGuard.mtu = req.mtu
        wireGuard.persistentKeepalive = req.persistentKeepalive
        wireGuard.privateKeyConfigured = nextPriv
        wireGuard.presharedKeyConfigured = req.presharedKey.map { !$0.isEmpty } ?? wireGuard.presharedKeyConfigured
        if let killSwitch = req.killSwitch {
            wireGuard.killSwitch = killSwitch
            vpn.killSwitch = killSwitch
            wireGuardProfiles.killSwitch = killSwitch
        }
        wireGuard.status.endpoint = endpoint
        syncWireGuardBackend()
        return wireGuard
    }

    func wireGuardUp() throws -> WireGuardConfigStatus {
        guard wireGuard.privateKeyConfigured, !wireGuard.endpoint.isEmpty else {
            throw Self.apiError(400, "bad_request", "wireguard is not configured")
        }
        wireGuard.status.running = true; wireGuard.status.connected = true; wireGuard.status.lastError = nil
        syncWireGuardBackend()
        return wireGuard
    }

    func wireGuardDown() throws -> WireGuardConfigStatus {
        wireGuard.status.running = false; wireGuard.status.connected = false
        syncWireGuardBackend()
        return wireGuard
    }

    func setClientVpnRoute(_ req: ClientRouteRequest) throws -> ClientRouteEntry {
        let ip = req.ip.trimmingCharacters(in: .whitespacesAndNewlines)
        let table = req.table.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !ip.isEmpty, !table.isEmpty else { throw Self.apiError(400, "bad_request", "ip and table are required") }
        if let idx = vpn.clientRoutes.firstIndex(where: { $0.ip == ip }) {
            let entry = ClientRouteEntry(ip: ip, table: table, pref: vpn.clientRoutes[idx].pref)
            vpn.clientRoutes[idx] = entry
            return entry
        }
        let entry = ClientRouteEntry(ip: ip, table: table, pref: max(5300, (vpn.clientRoutes.map(\.pref).max() ?? 5299) + 1))
        vpn.clientRoutes.append(entry)
        return entry
    }

    func deleteClientVpnRoute(ip rawIp: String) throws {
        let ip = rawIp.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !ip.isEmpty else { throw Self.apiError(400, "bad_request", "missing client ip") }
        vpn.clientRoutes.removeAll { $0.ip == ip }
    }

    func fetchNetDiagnostics() -> NetDiagnosticsResponse {
        var snapshot = netDiagnostics
        snapshot.netPlane.clientRoutes = vpn.clientRoutes
        snapshot.netPlane.registeredVpns = vpn.backends.map { BypassOwnerInfo(owner: $0.id, pref: $0.bypassPref, fwmark: $0.bypassFwmark, tunnelIface: $0.tunnelIface) }
        snapshot.dns.desiredOwner = doh.enabled ? .doh(port: 5353) : .stock
        snapshot.dns.effectiveOwner = snapshot.dns.desiredOwner
        snapshot.plugins = pluginSummaries()
        snapshot.timestamp = Date()
        return snapshot
    }

    // MARK: - Helpers

    private func pluginIndex(id: String) throws -> Int {
        guard Self.isValidPluginId(id) else { throw Self.apiError(400, "bad_request", "invalid plugin id") }
        guard let idx = plugins.plugins.firstIndex(where: { $0.manifest.id == id }) else {
            throw Self.apiError(404, "not_found", "plugin '\(id)' not found")
        }
        return idx
    }

    private func setPluginState(id: String, running: Bool, restarted: Bool) throws -> PluginDetail {
        let idx = try pluginIndex(id: id)
        if restarted { plugins.plugins[idx].status.restartCount += 1 }
        plugins.plugins[idx].status.state = running ? .running : .stopped
        plugins.plugins[idx].status.pid = running ? (4321 + idx) : nil
        plugins.plugins[idx].status.rssBytes = running ? 16_777_216 : nil
        if running {
            plugins.plugins[idx].status.startedAt = Date()
            plugins.plugins[idx].status.lastError = nil
        } else {
            plugins.plugins[idx].status.overRssLimit = false
            plugins.plugins[idx].status.backoffSecs = nil
        }
        var lines = pluginLogs[id] ?? []
        lines.append("\(ContractDateCodec.formatDate(Date())) stdout \(restarted ? "restarted" : (running ? "started" : "stopped"))")
        if lines.count > 200 { lines.removeFirst(lines.count - 200) }
        pluginLogs[id] = lines
        syncRouterStatusPlatformCounts()
        return plugins.plugins[idx]
    }

    private func syncWireGuardBackend() {
        if let idx = vpn.backends.firstIndex(where: { $0.id == "wireguard" }) { vpn.backends[idx] = wireGuard.status }
        else { vpn.backends.append(wireGuard.status) }
        syncRouterStatusPlatformCounts()
    }

    private func buildConfigView(manifest: PluginManifest, raw: [String: JsonValue]) -> PluginConfigView {
        var entries: [PluginConfigEntry] = []
        var values: [String: JsonValue] = [:]
        var secretPresent: [String: Bool] = [:]
        for field in manifest.configFields {
            let eff = raw[field.key] ?? field.defaultValue
            let isSet: Bool = switch eff { case nil, .null: false; case .string(let s): !s.isEmpty; default: true }
            let viewVal: JsonValue?
            if field.fieldType == .secret {
                secretPresent[field.key] = isSet
                viewVal = isSet ? .string(Self.secretMask) : nil
            } else {
                viewVal = eff
            }
            if let viewVal { values[field.key] = viewVal }
            entries.append(PluginConfigEntry(
                key: field.key, label: field.label, fieldType: field.fieldType, required: field.required,
                description: field.description, options: field.options, value: viewVal, isSet: isSet
            ))
        }
        return PluginConfigView(pluginId: manifest.id, entries: entries, values: values, secretPresent: secretPresent)
    }

    private static func isValidConfigValue(field: PluginConfigField, value: JsonValue) -> Bool {
        switch (field.fieldType, value) {
        case (.string, .string), (.secret, .string), (.boolean, .bool): true
        case (.integer, .number(let n)): n.isFinite && n.rounded() == n
        case (.select, .string(let choice)): field.options.contains(choice)
        default: false
        }
    }
}
