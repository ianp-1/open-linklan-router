import SwiftUI
import XCTest
@testable import OpenLinklan

final class ControlsRemapTests: XCTestCase {
    private let decoder = ContractDateCodec.makeDecoder()
    private let encoder = ContractDateCodec.makeEncoder()

    func testDecodeControlsFixtureAndRoundTrip() throws {
        let state = try decoder.decode(ControlsState.self, from: TestFixtures.data("controls.json"))
        XCTAssertEqual(state.preset, .twoButtonNav)
        XCTAssertTrue(state.interceptPowerButton)
        XCTAssertEqual(state.bindings.powerShort, .navPrev)
        XCTAssertEqual(state.bindings.powerDouble, .screenSleep)
        XCTAssertEqual(state.bindings.powerLong, .screenSleep)
        XCTAssertEqual(state.bindings.sideShort, .navNext)
        XCTAssertEqual(state.bindings.sideDouble, .navPrev)
        XCTAssertEqual(state.bindings.sideLong, .toggleSignalFinder)
        XCTAssertEqual(state.bindings.chordShort, .confirm)
        XCTAssertEqual(state.bindings.chordLong, .clearRfLocks)
        XCTAssertEqual(state.timing, ControlTiming(holdMs: 1200, doubleTapMs: 320, chordWindowMs: 240, poweroffHoldMs: 4000))
        XCTAssertTrue(state.runtime.evdevAvailable)
        XCTAssertTrue(state.runtime.uinputAvailable)
        XCTAssertTrue(state.runtime.grabActive)
        XCTAssertEqual(state.runtime.inputDevice, "/dev/input/event1")
        XCTAssertEqual(state.runtime.lastTrigger, .chordShort)
        XCTAssertEqual(state.runtime.lastAction, .confirm)
        XCTAssertEqual(state.runtime.lastFeedback, "OK")
        XCTAssertNotNil(state.runtime.lastEventAt)

        let reencoded = try encoder.encode(state)
        let roundTripped = try decoder.decode(ControlsState.self, from: reencoded)
        XCTAssertEqual(roundTripped, state)
    }

    func testDecodeSseControlsEvent() throws {
        let json = #"{"type":"ControlsEvent","data":{"timestamp":"2026-12-17T09:44:25.100Z","kind":"lcd_command","command":"confirm","trigger":"chord_short","action":"confirm","feedback":"OK","preset":"two_button_nav","intercept_power_button":true}}"#
        let event = try decoder.decode(SseEvent.self, from: Data(json.utf8))
        guard case let .controlsEvent(data) = event else {
            return XCTFail("Expected .controlsEvent, got \(event)")
        }
        XCTAssertEqual(data.kind, .lcdCommand)
        XCTAssertEqual(data.command, "confirm")
        XCTAssertEqual(data.trigger, .chordShort)
        XCTAssertEqual(data.action, .confirm)
        XCTAssertEqual(data.feedback, "OK")
        XCTAssertEqual(data.preset, .twoButtonNav)
        XCTAssertTrue(data.interceptPowerButton)
    }

    func testPresetsBindingsAndInference() {
        let stock = ControlBindings.forPreset(.stock)
        XCTAssertEqual(stock.sideShort, .navNext)
        XCTAssertEqual(stock.sideLong, .confirm)
        XCTAssertEqual(stock.powerShort, .none)
        XCTAssertFalse(stock.usesPowerOrChord)
        XCTAssertEqual(stock.inferPreset(interceptPowerButton: false), .stock)
        XCTAssertEqual(stock.inferPreset(interceptPowerButton: true), .custom)

        let twoBtn = ControlBindings.forPreset(.twoButtonNav)
        XCTAssertEqual(twoBtn.powerShort, .navPrev)
        XCTAssertEqual(twoBtn.sideShort, .navNext)
        XCTAssertEqual(twoBtn.chordShort, .confirm)
        XCTAssertTrue(twoBtn.usesPowerOrChord)
        XCTAssertEqual(twoBtn.inferPreset(interceptPowerButton: true), .twoButtonNav)
        XCTAssertEqual(twoBtn.inferPreset(interceptPowerButton: false), .custom)

        let field = ControlBindings.forPreset(.fieldShortcuts)
        XCTAssertEqual(field.sideDouble, .cycleChargePreset)
        XCTAssertEqual(field.sideLong, .toggleTailscale)
        XCTAssertEqual(field.chordLong, .toggleWifiAp)
        XCTAssertEqual(field.inferPreset(interceptPowerButton: true), .fieldShortcuts)

        var custom = field
        custom.setAction(.runSpeedtest, for: .sideLong)
        XCTAssertEqual(custom.action(for: .sideLong), .runSpeedtest)
        XCTAssertEqual(custom.inferPreset(interceptPowerButton: true), .custom)
    }

    func testControlActionMetadataCompleteness() {
        XCTAssertEqual(ControlAction.allCases.count, 21)
        XCTAssertEqual(ControlTrigger.allCases.count, 8)
        XCTAssertEqual(ControlHotspot.allCases, [.power, .chord, .side])

        let groupedCount = ControlActionCategory.allCases.reduce(0) { $0 + $1.actions.count }
        XCTAssertEqual(groupedCount, ControlAction.allCases.count - 1, "All actions except .none must belong to a category")

        for action in ControlAction.allCases {
            XCTAssertFalse(action.title.isEmpty, "Missing title for \(action.rawValue)")
            XCTAssertFalse(action.shortLabel.isEmpty, "Missing shortLabel for \(action.rawValue)")
            XCTAssertFalse(action.symbolName.isEmpty, "Missing symbolName for \(action.rawValue)")
            if action == .modemReset || action == .rebootRouter {
                XCTAssertTrue(action.isDestructive)
            } else {
                XCTAssertFalse(action.isDestructive)
            }
        }

        let hotspotTriggers = ControlHotspot.allCases.flatMap(\.triggers)
        XCTAssertEqual(Set(hotspotTriggers), Set(ControlTrigger.allCases))
    }

    func testDemoClientControlsUpdateAndSimulate() async throws {
        let client = AgentClient(demoMode: true)

        let initial = try await client.fetchControls()
        XCTAssertEqual(initial.preset, .twoButtonNav)
        XCTAssertTrue(initial.interceptPowerButton)

        // Dry-run simulation should preview without executing
        let drySim = try await client.simulateControl(ControlSimulateRequest(trigger: .sideLong, dryRun: true))
        XCTAssertTrue(drySim.ok)
        XCTAssertEqual(drySim.action, .toggleSignalFinder)
        XCTAssertFalse(drySim.executed)
        XCTAssertEqual(drySim.feedback, "PREVIEW: FINDER")
        XCTAssertEqual(drySim.lcdCommand, "toggle_signal_finder")

        // Switch to Field Shortcuts preset
        let updated = try await client.updateControls(ControlsUpdateRequest(preset: .fieldShortcuts))
        XCTAssertEqual(updated.preset, .fieldShortcuts)
        XCTAssertTrue(updated.interceptPowerButton)
        XCTAssertEqual(updated.bindings.sideDouble, .cycleChargePreset)
        XCTAssertEqual(updated.bindings.sideLong, .toggleTailscale)

        // Execute non-dry-run simulation on Tailscale shortcut
        let execSim = try await client.simulateControl(ControlSimulateRequest(trigger: .sideLong, dryRun: false))
        XCTAssertTrue(execSim.ok)
        XCTAssertTrue(execSim.executed)
        XCTAssertEqual(execSim.action, .toggleTailscale)

        // Stock preset disables power intercept; Power trigger reports passthrough
        let stockState = try await client.updateControls(ControlsUpdateRequest(preset: .stock))
        XCTAssertEqual(stockState.preset, .stock)
        XCTAssertFalse(stockState.interceptPowerButton)
        let passthrough = try await client.simulateControl(ControlSimulateRequest(trigger: .powerShort, dryRun: false))
        XCTAssertFalse(passthrough.executed)
        XCTAssertEqual(passthrough.feedback, "POWER PASSTHROUGH")

        // Out-of-bounds timing rejected with HTTP 400
        do {
            _ = try await client.updateControls(
                ControlsUpdateRequest(timing: ControlTiming(holdMs: 100, doubleTapMs: 320, chordWindowMs: 240, poweroffHoldMs: 4000))
            )
            XCTFail("Expected 400 bad_request for out-of-range timing")
        } catch let AgentClientError.api(statusCode, _) {
            XCTAssertEqual(statusCode, 400)
        }
    }

    @MainActor
    func testControlsNavigationAndViewSmoke() throws {
        let session = AppSession(demoMode: true)
        session.openSettings(.controls)
        XCTAssertEqual(session.selectedTab, .settings)
        XCTAssertEqual(session.settingsPath, [.controls])

        let eventJson = #"{"type":"ControlsEvent","data":{"timestamp":"2026-12-21T09:15:00.120Z","kind":"feedback","command":null,"trigger":"side_long","action":"toggle_tailscale","feedback":"TAILSCALE ON","preset":"field_shortcuts","intercept_power_button":true}}"#
        let sseEvent = try decoder.decode(SseEvent.self, from: Data(eventJson.utf8))
        session.telemetryStore.apply(event: sseEvent, servicesStore: session.servicesStore, liveActivity: session.liveActivity)
        XCTAssertEqual(session.lastControlsEvent?.feedback, "TAILSCALE ON")
        XCTAssertEqual(session.lastControlsEvent?.action, .toggleTailscale)

        _ = HardwareControlsView(session: session)
        _ = La7RouterDiagramView(
            selectedHotspot: .constant(.power),
            bindings: DemoFixtures.controls.bindings,
            interceptPowerButton: true,
            activeToast: "OK"
        )
    }
}
