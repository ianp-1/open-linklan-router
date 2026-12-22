import Foundation

extension DemoStateStore {
    func updateCharging(_ req: PowerChargingUpdateRequest) -> PowerChargingStatus {
        if let preset = req.deskPreset {
            charging.deskPreset = preset
            switch preset {
            case .off:
                charging.enableSc = false
                charging.scTuisoc = 100
            case .desk50:
                charging.enableSc = true
                charging.scTuisoc = 50
            case .desk60:
                charging.enableSc = true
                charging.scTuisoc = 60
            case .daily80:
                charging.enableSc = true
                charging.scTuisoc = 80
            default:
                if let enableSc = req.enableSc { charging.enableSc = enableSc }
                if let scTuisoc = req.scTuisoc { charging.scTuisoc = min(100, max(50, scTuisoc)) }
            }
        } else {
            charging.enableSc = req.enableSc ?? charging.enableSc
            if let scTuisoc = req.scTuisoc {
                charging.scTuisoc = min(100, max(50, scTuisoc))
            }
            if !charging.enableSc {
                charging.deskPreset = .off
            } else if charging.scTuisoc == 50 {
                charging.deskPreset = .desk50
            } else if charging.scTuisoc == 60 {
                charging.deskPreset = .desk60
            } else if charging.scTuisoc == 80 {
                charging.deskPreset = .daily80
            } else {
                charging.deskPreset = .custom
            }
        }
        charging.scIbatLimit = req.scIbatLimit ?? charging.scIbatLimit
        charging.topUpActive = false
        charging.topUpRemainingS = nil
        charging.chargingState = charging.enableSc && charging.batteryPct >= charging.scTuisoc ? .capped : .charging
        status.enableSc = charging.enableSc
        status.scTuisoc = charging.scTuisoc
        return charging
    }

    func updateLcd(_ req: LcdSettingsUpdateRequest) -> LcdSettings {
        lcd.otpOverlayEnabled = req.otpOverlayEnabled ?? lcd.otpOverlayEnabled
        lcd.stealth = req.stealth ?? lcd.stealth
        lcd.brightness = req.brightness ?? lcd.brightness
        lcd.screenTimeoutS = req.screenTimeoutS ?? lcd.screenTimeoutS
        return lcd
    }

    func updateDebloat(_ req: DebloatUpdateRequest) -> DebloatStatus {
        let tier1 = req.tier1Enabled ?? debloat.tier1Enabled
        let tier2 = req.tier2Enabled ?? debloat.tier2Enabled
        debloat.tier1Enabled = tier1
        debloat.tier2Enabled = tier2
        for i in debloat.targets.indices {
            if let targetId = req.targetId, targetId == debloat.targets[i].id, let explicit = req.disabled {
                debloat.targets[i].disabled = explicit
            } else if debloat.targets[i].tier == 1, req.tier1Enabled != nil {
                debloat.targets[i].disabled = tier1
            } else if debloat.targets[i].tier == 2, req.tier2Enabled != nil {
                debloat.targets[i].disabled = tier2
            }
        }
        for i in debloat.presets.indices {
            if debloat.presets[i].tier == 1 { debloat.presets[i].enabled = tier1 }
            else if debloat.presets[i].tier == 2 { debloat.presets[i].enabled = tier2 }
        }
        debloat.reclaimedPssMb = (debloat.targets.filter(\.disabled).reduce(0.0) { $0 + $1.pssMb } * 10).rounded() / 10
        return debloat
    }

    func checkOta(_ channel: OtaChannel?) -> OtaCheckResponse {
        let ch = channel ?? otaStatus.channel
        let version = switch ch {
        case .beta: "1.1.0-beta.1"
        case .nightly: "1.2.0-nightly.1"
        default: "1.0.1"
        }
        let manifest = OtaManifest(channel: ch, version: version, buildSeq: otaStatus.currentBuildSeq + 1, binarySize: 4_812_800)
        return OtaCheckResponse(updateAvailable: true, currentVersion: otaStatus.currentVersion, latestManifest: manifest, bootStubCompatible: true, message: "Update \(manifest.version) available on \(ch.rawValue) channel.")
    }

    func applyOta(_ req: OtaApplyRequest) -> OtaStatus {
        let ch = req.channel ?? otaStatus.channel
        otaStatus.channel = ch
        let defaultVersion = switch ch {
        case .beta: "1.1.0-beta.1"
        case .nightly: "1.2.0-nightly.1"
        default: "1.0.1"
        }
        let pending = req.version ?? defaultVersion
        otaStatus.pendingVersion = pending
        otaStatus.trialActive = true
        otaStatus.trialSecondsRemaining = 60
        otaStatus.trialStatus = .running
        otaStatus.lastRollbackReason = nil
        otaStatus.progress = OtaProgress(
            phase: .verifyingBoot,
            percent: 94,
            bytesDownloaded: 5_120_000,
            totalBytes: 5_120_000,
            targetVersion: pending,
            detail: "Verifying update (60s remaining)"
        )
        return otaStatus
    }

    func updateScheduler(_ req: SchedulerUpdateRequest) -> SchedulerConfig {
        scheduler.nightlyRebootEnabled = req.nightlyRebootEnabled
        scheduler.nightlyRebootTime = req.nightlyRebootTime
        scheduler.timezone = req.timezone ?? scheduler.timezone
        if let rules = req.rules {
            scheduler.rules = rules
        }
        return scheduler
    }

    func updateObservability(_ req: ObservabilityUpdateRequest) -> ObservabilityStatus {
        observability.enabled = req.enabled
        observability.endpoint = req.endpoint
        let svc = req.serviceName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        observability.serviceName = svc.isEmpty ? "linklan-agent" : svc
        observability.tracesEnabled = req.tracesEnabled
        observability.logsEnabled = req.logsEnabled
        observability.metricsEnabled = req.metricsEnabled
        observability.logLevel = req.logLevel
        observability.metricsIntervalS = min(3600, max(15, req.metricsIntervalS))
        if let headers = req.headers { observability.headerKeys = Array(headers.keys).sorted() }
        observability.lastError = nil
        return observability
    }

    func ingestTelemetry(_ batch: ClientTelemetryBatch) -> ClientTelemetryIngestResponse {
        ClientTelemetryIngestResponse(
            enabled: observability.enabled,
            acceptedSpans: observability.enabled ? UInt32(batch.spans.count) : 0,
            acceptedLogs: observability.enabled ? UInt32(batch.logs.count) : 0,
            dropped: observability.enabled ? 0 : UInt32(batch.spans.count + batch.logs.count)
        )
    }

    // MARK: - Hardware Controls

    func updateControls(_ req: ControlsUpdateRequest) throws -> ControlsState {
        if let timing = req.timing, !timing.isValid {
            throw Self.apiError(
                400, "bad_request",
                "Timing values out of range (hold 500..2500, double-tap 180..600, chord 80..450, power-off 3000..6000 ms)."
            )
        }
        if let preset = req.preset, preset != .custom, req.bindings == nil {
            controls.bindings = ControlBindings.forPreset(preset)
            controls.interceptPowerButton = req.interceptPowerButton ?? preset.defaultInterceptPowerButton
        } else {
            if let bindings = req.bindings { controls.bindings = bindings }
            if let intercept = req.interceptPowerButton { controls.interceptPowerButton = intercept }
        }
        if let timing = req.timing { controls.timing = timing }
        controls.preset = controls.bindings.inferPreset(interceptPowerButton: controls.interceptPowerButton)
        controls.runtime.grabActive = controls.runtime.evdevAvailable && controls.interceptPowerButton
        controls.runtime.lastFeedback = "PRESET: \(controls.preset.displayName.uppercased())"
        controls.runtime.lastEventAt = Date()
        return controls
    }

    func simulateControl(_ req: ControlSimulateRequest) -> ControlSimulateResponse {
        if req.trigger.requiresPowerIntercept && !controls.interceptPowerButton {
            let feedback = "POWER PASSTHROUGH"
            controls.runtime.lastTrigger = req.trigger
            controls.runtime.lastAction = ControlAction.none
            controls.runtime.lastFeedback = feedback
            controls.runtime.lastEventAt = Date()
            return ControlSimulateResponse(ok: true, trigger: req.trigger, action: .none, executed: false, feedback: feedback, lcdCommand: nil)
        }
        let action = controls.bindings.action(for: req.trigger)
        let executed = !req.dryRun && action != .none
        let feedback: String
        if action == .none {
            feedback = "UNBOUND"
        } else if req.dryRun {
            feedback = "PREVIEW: \(action.shortLabel)"
        } else {
            feedback = applyDemoControlAction(action)
        }
        controls.runtime.lastTrigger = req.trigger
        controls.runtime.lastAction = action
        controls.runtime.lastFeedback = feedback
        controls.runtime.lastEventAt = Date()
        return ControlSimulateResponse(ok: true, trigger: req.trigger, action: action, executed: executed, feedback: feedback, lcdCommand: action.lcdCommand)
    }

    private func applyDemoControlAction(_ action: ControlAction) -> String {
        switch action {
        case .toggleTailscale:
            let next = !tailscale.running; _ = setTailscaleRunning(next)
            return next ? "TAILSCALE ON" : "TAILSCALE OFF"
        case .toggleDoh:
            doh.enabled.toggle(); return doh.enabled ? "DOH ON" : "DOH OFF"
        case .toggleWifiAp:
            softAp.enabled.toggle(); return softAp.enabled ? "WIFI AP ON" : "WIFI AP OFF"
        case .switchSimSlot:
            let nextSlot = simSlot.slot == 1 ? 0 : 1; _ = setSimSlot(nextSlot)
            return nextSlot == 1 ? "ESIM SLOT 1" : "SIM SLOT 0"
        case .clearRfLocks:
            _ = clearCellLock(); return "RF AUTO"
        case .toggleLcdStealth:
            lcd.stealth.toggle(); return lcd.stealth ? "LCD STEALTH ON" : "LCD STEALTH OFF"
        default:
            return action.shortLabel
        }
    }

    // MARK: - RF Engine & Signal Finder

    func fetchRfDiagnostics() -> RfDiagnosticsResponse {
        var snapshot = rfDiagnostics
        snapshot.timestamp = Date()
        return snapshot
    }

    func updateRfAuto(_ req: RfAutoConfig) -> RfAutoResponse {
        var next = req
        next.deadManRollbackS = min(300, max(30, req.deadManRollbackS))
        next.idleThresholdKbps = min(5000, max(10, req.idleThresholdKbps))
        rfAuto.config = next
        rfAuto.status.activePreset = next.mode
        rfAuto.status.state = next.enabled ? (rfAuto.status.rollbackArmed ? .rollbackPending : .monitoring) : .disabled
        rfAuto.status.lastAction = next.enabled ? "Signal optimization updated" : "Signal optimization turned off"
        status.rfAutoState = rfAuto.status.state
        appendRfEvent(kind: "config", detail: next.enabled ? "Signal optimization enabled (\(next.mode.displayLabel))" : "Signal optimization turned off")
        return rfAuto
    }

    func applyRfPreset(_ preset: RfPreset) -> RfAutoResponse {
        rfAuto.config.mode = preset
        rfAuto.status.activePreset = preset
        rfAuto.status.rollbackArmed = preset != .auto
        rfAuto.status.rollbackDeadlineS = preset != .auto ? rfAuto.config.deadManRollbackS : nil
        rfAuto.status.state = preset != .auto ? .rollbackPending : (rfAuto.config.enabled ? .monitoring : .disabled)
        rfAuto.status.lastAction = "Signal priority set to \(preset.displayLabel)"
        status.rfAutoState = rfAuto.status.state
        rfDiagnostics.endcDeactivated = (preset == .coolLte)
        status.endcDeactivated = (preset == .coolLte)
        appendRfEvent(kind: "preset", detail: "Signal priority set to \(preset.displayLabel)")
        return rfAuto
    }

    func triggerRfSweep() -> RfSweepResponse {
        rfAuto.status.lastAction = "Signal optimization complete (\(rfDiagnostics.caSummary))"
        appendRfEvent(kind: "sweep", detail: "Signal check confirmed \(rfDiagnostics.primaryBand) (score \(rfDiagnostics.rfScore))")
        return RfSweepResponse(ok: true, message: "Signal optimization complete (score \(rfDiagnostics.rfScore)).", status: rfAuto.status)
    }

    func clearRfMap() -> RfAutoResponse {
        rfAuto.status.rfMapEntries = 0
        rfAuto.status.lastAction = "Learned tower list cleared"
        appendRfEvent(kind: "rf_map", detail: "Cleared all saved tower profiles")
        return rfAuto
    }

    func setSignalFinder(_ req: SignalFinderRequest) -> SignalFinderResponse {
        let duration = req.enabled ? min(120, max(10, req.durationS ?? 120)) : 0
        rfAuto.status.signalFinderActive = req.enabled
        rfAuto.status.signalFinderExpiresS = req.enabled ? duration : nil
        return SignalFinderResponse(active: req.enabled, expiresS: duration, cadenceHz: req.enabled ? 2 : 1)
    }

    private func appendRfEvent(kind: String, detail: String) {
        rfAuto.status.recentEvents.insert(RfAutoEvent(timestamp: Date(), kind: kind, detail: detail), at: 0)
        if rfAuto.status.recentEvents.count > 20 {
            rfAuto.status.recentEvents = Array(rfAuto.status.recentEvents.prefix(20))
        }
    }
}
