import Foundation

extension DemoStateStore {
    // MARK: - Auto-SIM Policy & Profile Metadata

    func updateAutoSimPolicy(_ config: AutoSimPolicyConfig) -> AutoSimPolicyResponse {
        autoSimPolicy.config = config.sanitized()
        return autoSimPolicy
    }

    func upsertEsimMetadata(
        profileKey: String,
        request: EsimProfileMetadataUpdateRequest
    ) throws -> EsimProfileMetadata {
        let trimmedKey = profileKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedKey.isEmpty else {
            throw Self.apiError(400, "bad_request", "profile_key is required")
        }
        guard !EsimProfileMetadata.isRawIdentifierKey(trimmedKey) else {
            throw Self.apiError(400, "bad_request", "profile_key must not contain raw ICCID/EID digits")
        }
        let label = request.label.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !label.isEmpty else {
            throw Self.apiError(400, "bad_request", "label is required")
        }
        let existing = esimMetadata.profiles.first(where: { $0.profileKey == trimmedKey })
        let updated = EsimProfileMetadata(
            profileKey: trimmedKey,
            label: label,
            carrier: request.carrier ?? existing?.carrier,
            countryMcc: request.countryMcc ?? existing?.countryMcc,
            roamingAllowed: request.roamingAllowed ?? existing?.roamingAllowed ?? false,
            monthlyQuotaMb: request.monthlyQuotaMb ?? existing?.monthlyQuotaMb,
            billingDay: request.billingDay ?? existing?.billingDay,
            expiresAt: request.expiresAt ?? existing?.expiresAt,
            priority: request.priority ?? existing?.priority ?? 100,
            boundApn: request.boundApn ?? existing?.boundApn,
            slot: request.slot ?? existing?.slot ?? 1,
            usedMb: request.usedMb ?? existing?.usedMb ?? 0,
            updatedAt: Date()
        )
        if let idx = esimMetadata.profiles.firstIndex(where: { $0.profileKey == trimmedKey }) {
            esimMetadata.profiles[idx] = updated
        } else {
            esimMetadata.profiles.append(updated)
        }
        esimMetadata.profiles.sort { ($0.priority, $0.profileKey) < ($1.priority, $1.profileKey) }
        return updated
    }

    func deleteEsimMetadata(profileKey: String) -> EsimMetadataListResponse {
        esimMetadata.profiles.removeAll { $0.profileKey == profileKey }
        return esimMetadata
    }

    // MARK: - Smart Wi-Fi Repeater (Clone Client MAC)

    func cloneWifiClientMac(clientId: String) throws -> WanStatus {
        let trimmed = clientId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let client = clients.clients.first(where: { $0.id == trimmed }) else {
            throw Self.apiError(404, "not_found", "Connected client '\(trimmed)' not found")
        }
        let hashByte = UInt8(abs(client.id.hashValue) % 240)
        wanStatus.wifi.macClone = String(format: "02:aa:bb:cc:dd:%02x", hashByte)
        wanStatus.updatedAt = Date()
        return wanStatus
    }

    // MARK: - Config Profiles & Backup

    private func captureConfigSnapshot() -> ConfigProfileSnapshot {
        ConfigProfileSnapshot(
            deviceName: status.deviceName,
            wanMode: wanStatus.mode,
            wanPriority: wanStatus.priority,
            ethernetRole: wanStatus.ethernet.role,
            quietApOnRndis: wanStatus.ethernet.quietAp,
            autoJoinSavedWifi: wanStatus.autoJoinSavedWifi,
            dohEnabled: doh.enabled,
            dohProvider: doh.provider,
            dohCustomUrl: doh.customUrl,
            dohNextdnsId: doh.nextdnsProfileId,
            adblockEnabled: adblock.enabled,
            tailscaleEnabled: tailscale.enabled,
            tailscaleExitNode: tailscale.exitNodeEnabled,
            tailscaleIpv6LeakProtection: tailscale.ipv6LeakProtection,
            vpnKillSwitch: vpn.killSwitch,
            powerProfile: thermalGovernor.configuredProfile,
            enableSc: charging.enableSc,
            scTuisoc: charging.scTuisoc,
            scIbatLimit: charging.scIbatLimit,
            deskPreset: charging.deskPreset,
            lcdOtpOverlay: lcd.otpOverlayEnabled,
            lcdStealth: lcd.stealth,
            lcdBrightness: lcd.brightness,
            lcdScreenTimeoutS: lcd.screenTimeoutS,
            nightlyRebootEnabled: scheduler.nightlyRebootEnabled,
            nightlyRebootTime: scheduler.nightlyRebootTime,
            timezone: scheduler.timezone,
            dailyQuotaLimitBytes: traffic.cellularQuota.dailyLimitBytes,
            monthlyQuotaLimitBytes: traffic.cellularQuota.monthlyLimitBytes,
            billingDay: traffic.cellularQuota.billingDay,
            debloatTier1Enabled: debloat.tier1Enabled,
            debloatTier2Enabled: debloat.tier2Enabled,
            alerts: routerAlerts.config
        )
    }

    private func applyConfigSnapshot(_ snapshot: ConfigProfileSnapshot) -> [String] {
        var applied: [String] = []
        if let name = snapshot.deviceName, !name.isEmpty {
            status.deviceName = name
            applied.append("device")
        }
        var wanChanged = false
        if let mode = snapshot.wanMode { wanStatus.mode = mode; wanChanged = true }
        if let priority = snapshot.wanPriority, !priority.isEmpty { wanStatus.priority = priority; wanChanged = true }
        if let role = snapshot.ethernetRole { wanStatus.ethernet.role = role; wanChanged = true }
        if let quiet = snapshot.quietApOnRndis { wanStatus.ethernet.quietAp = quiet; wanChanged = true }
        if let autoJoin = snapshot.autoJoinSavedWifi { wanStatus.autoJoinSavedWifi = autoJoin; wanChanged = true }
        if wanChanged { applied.append("wan") }

        var dnsChanged = false
        if let dohEnabled = snapshot.dohEnabled { doh.enabled = dohEnabled; status.dohEnabled = dohEnabled; dnsChanged = true }
        if let provider = snapshot.dohProvider { doh.provider = provider; dnsChanged = true }
        if let customUrl = snapshot.dohCustomUrl { doh.customUrl = customUrl; dnsChanged = true }
        if let nextdnsId = snapshot.dohNextdnsId { doh.nextdnsProfileId = nextdnsId; dnsChanged = true }
        if let adblockEnabled = snapshot.adblockEnabled { adblock.enabled = adblockEnabled; dnsChanged = true }
        if dnsChanged { applied.append("dns") }

        var vpnChanged = false
        if let tsEnabled = snapshot.tailscaleEnabled {
            _ = setTailscaleRunning(tsEnabled)
            vpnChanged = true
        }
        if let tsExit = snapshot.tailscaleExitNode { tailscale.exitNodeEnabled = tsExit; vpnChanged = true }
        if let tsIpv6 = snapshot.tailscaleIpv6LeakProtection { tailscale.ipv6LeakProtection = tsIpv6; vpnChanged = true }
        if let killSwitch = snapshot.vpnKillSwitch { vpn.killSwitch = killSwitch; vpnChanged = true }
        if vpnChanged { applied.append("vpn") }

        if let powerProfile = snapshot.powerProfile {
            thermalGovernor.configuredProfile = powerProfile
            thermalGovernor.effectiveProfile = powerProfile
            status.powerProfile = powerProfile
            applied.append("power")
        }
        if snapshot.enableSc != nil || snapshot.scTuisoc != nil || snapshot.deskPreset != nil || snapshot.scIbatLimit != nil {
            _ = updateCharging(PowerChargingUpdateRequest(
                enableSc: snapshot.enableSc,
                scTuisoc: snapshot.scTuisoc,
                scIbatLimit: snapshot.scIbatLimit,
                deskPreset: snapshot.deskPreset
            ))
            applied.append("charging")
        }
        if snapshot.lcdOtpOverlay != nil || snapshot.lcdStealth != nil || snapshot.lcdBrightness != nil || snapshot.lcdScreenTimeoutS != nil {
            _ = updateLcd(LcdSettingsUpdateRequest(
                otpOverlayEnabled: snapshot.lcdOtpOverlay,
                stealth: snapshot.lcdStealth,
                brightness: snapshot.lcdBrightness,
                screenTimeoutS: snapshot.lcdScreenTimeoutS
            ))
            applied.append("lcd")
        }
        if snapshot.nightlyRebootEnabled != nil || snapshot.nightlyRebootTime != nil || snapshot.timezone != nil {
            scheduler.nightlyRebootEnabled = snapshot.nightlyRebootEnabled ?? scheduler.nightlyRebootEnabled
            scheduler.nightlyRebootTime = snapshot.nightlyRebootTime ?? scheduler.nightlyRebootTime
            scheduler.timezone = snapshot.timezone ?? scheduler.timezone
            applied.append("scheduler")
        }
        if snapshot.dailyQuotaLimitBytes != nil || snapshot.monthlyQuotaLimitBytes != nil || snapshot.billingDay != nil {
            traffic.cellularQuota.dailyLimitBytes = snapshot.dailyQuotaLimitBytes ?? traffic.cellularQuota.dailyLimitBytes
            traffic.cellularQuota.monthlyLimitBytes = snapshot.monthlyQuotaLimitBytes ?? traffic.cellularQuota.monthlyLimitBytes
            if let day = snapshot.billingDay { traffic.cellularQuota.billingDay = min(28, max(1, day)) }
            applied.append("quota")
        }
        if snapshot.debloatTier1Enabled != nil || snapshot.debloatTier2Enabled != nil {
            _ = updateDebloat(DebloatUpdateRequest(
                tier1Enabled: snapshot.debloatTier1Enabled,
                tier2Enabled: snapshot.debloatTier2Enabled
            ))
            applied.append("debloat")
        }
        if let alerts = snapshot.alerts {
            _ = updateRouterAlerts(alerts)
            applied.append("alerts")
        }
        return applied
    }

    private func slugifyProfileName(_ name: String) -> String {
        let lowered = name.lowercased()
        var slug = ""
        var prevDash = false
        for ch in lowered {
            if ch.isASCII && (ch.isLetter || ch.isNumber) {
                slug.append(ch)
                prevDash = false
            } else if !prevDash && !slug.isEmpty {
                slug.append("-")
                prevDash = true
            }
            if slug.count >= 28 { break }
        }
        let cleaned = slug.trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        return cleaned.isEmpty ? "profile-\(Int(Date().timeIntervalSince1970) % 100_000)" : cleaned
    }

    func createConfigProfile(_ req: CreateConfigProfileRequest) throws -> ConfigProfile {
        let name = req.name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name.count <= 48 else {
            throw Self.apiError(400, "bad_request", "Profile name must be 1..48 characters.")
        }
        let now = Date()
        let baseId = slugifyProfileName(name)
        var uniqueId = baseId
        var suffix = 2
        while configProfiles.profiles.contains(where: { $0.id == uniqueId }) {
            uniqueId = "\(String(baseId.prefix(26)))-\(suffix)"
            suffix += 1
        }
        let profile = ConfigProfile(
            id: uniqueId,
            name: name,
            createdAt: now,
            updatedAt: now,
            snapshot: req.snapshot ?? captureConfigSnapshot()
        )
        configProfiles.profiles.append(profile)
        return profile
    }

    func restoreConfigProfile(id: String) throws -> RestoreConfigProfileResponse {
        guard let profile = configProfiles.profiles.first(where: { $0.id == id }) else {
            throw Self.apiError(404, "not_found", "Profile '\(id)' not found")
        }
        let applied = applyConfigSnapshot(profile.snapshot)
        configProfiles.activeProfileId = profile.id
        configProfiles.lastRestoredAt = Date()
        return RestoreConfigProfileResponse(
            ok: true,
            profileId: profile.id,
            appliedSections: applied,
            importedProfiles: 0,
            state: configProfiles
        )
    }

    func deleteConfigProfile(id: String) throws -> ConfigProfilesResponse {
        let before = configProfiles.profiles.count
        configProfiles.profiles.removeAll { $0.id == id }
        guard configProfiles.profiles.count < before else {
            throw Self.apiError(404, "not_found", "Profile '\(id)' not found")
        }
        if configProfiles.activeProfileId == id {
            configProfiles.activeProfileId = nil
        }
        return configProfiles
    }

    func exportConfigBackup() -> ConfigBackupDocument {
        ConfigBackupDocument(
            schemaVersion: 1,
            exportedAt: Date(),
            deviceName: status.deviceName.isEmpty ? "LA7-5G" : status.deviceName,
            snapshot: captureConfigSnapshot(),
            profiles: configProfiles.profiles
        )
    }

    func restoreConfigBackup(_ req: RestoreConfigBackupRequest) throws -> RestoreConfigProfileResponse {
        guard req.backup.schemaVersion == 1 else {
            throw Self.apiError(400, "bad_request", "Unsupported backup schema version.")
        }
        let applied = req.restoreSettings ? applyConfigSnapshot(req.backup.snapshot) : []
        var imported = 0
        if req.importProfiles {
            for incoming in req.backup.profiles {
                if let idx = configProfiles.profiles.firstIndex(where: { $0.id == incoming.id }) {
                    configProfiles.profiles[idx] = incoming
                } else {
                    configProfiles.profiles.append(incoming)
                }
                imported += 1
            }
        }
        if req.restoreSettings {
            configProfiles.lastRestoredAt = Date()
        }
        return RestoreConfigProfileResponse(
            ok: true,
            profileId: nil,
            appliedSections: applied,
            importedProfiles: imported,
            state: configProfiles
        )
    }

    // MARK: - Router Alert Bus

    func updateRouterAlerts(_ config: RouterAlertConfig) -> RouterAlertsResponse {
        var sanitized = config
        sanitized.cooldownS = min(86_400, max(10, sanitized.cooldownS))
        sanitized.lowBatteryPct = min(50, max(5, sanitized.lowBatteryPct))
        sanitized.quotaWarnPct = min(100, max(50, sanitized.quotaWarnPct))
        routerAlerts.config = sanitized
        return routerAlerts
    }

    func testRouterAlerts(_ req: RouterAlertTestRequest) -> RouterAlertTestResponse {
        let kind = req.kind ?? .wanFailover
        let targetSinks: [String]
        if let sink = req.sink, !sink.isEmpty {
            targetSinks = [sink]
        } else if !routerAlerts.config.sinks.isEmpty {
            targetSinks = routerAlerts.config.sinks
        } else if smsForwarding.sinks.webPush.enabled {
            targetSinks = ["web_push"]
        } else {
            targetSinks = ["ntfy"]
        }
        let event = RouterAlertEvent(
            id: "alert-test-\(Int(Date().timeIntervalSince1970))",
            kind: kind,
            severity: "info",
            title: "Test: \(kind.displayLabel)",
            message: "Synthetic alert bus test delivered to \(targetSinks.joined(separator: ", ")).",
            timestamp: Date(),
            dispatchedSinks: targetSinks,
            queuedRetries: 0
        )
        routerAlerts.recentAlerts.insert(event, at: 0)
        if routerAlerts.recentAlerts.count > 25 {
            routerAlerts.recentAlerts.removeLast(routerAlerts.recentAlerts.count - 25)
        }
        return RouterAlertTestResponse(
            ok: true,
            kind: kind,
            dispatchedSinks: targetSinks,
            message: event.message
        )
    }

    // MARK: - 24h / 7d Telemetry History & Speedtest

    func fetchTelemetryHistory(window: TelemetryHistoryWindow) -> TelemetryHistory {
        var history = DemoFixtures.telemetryHistory
        history.window = window.rawValue
        if window != .live {
            history.buckets = DemoFixtures.telemetryBuckets(window: window)
        }
        return history
    }

    func runSpeedtest(_ req: SpeedtestRequest) throws -> SpeedtestResponse {
        if let duration = req.durationS, !(1...30).contains(duration) {
            throw Self.apiError(400, "bad_request", "duration_s must be between 1 and 30")
        }
        var result = DemoFixtures.speedtest
        if let target = req.targetUrl?.trimmingCharacters(in: .whitespacesAndNewlines), !target.isEmpty {
            result.target = target
        }
        result.timestamp = Date()
        return result
    }
}
