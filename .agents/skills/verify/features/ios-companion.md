# iOS Companion (`apps/ios`)

Verifies Swift 6 / SwiftUI builds, contract decoding, `-sim-url` unit tests, and 5-tab Simulator UI flows (light/dark) on a macOS host with Xcode in `-demo` and `#if DEBUG` `-sim-url` live `sim-la7` modes.

## Sub-features

- `ios-xcodeproj-check` — `python3 apps/ios/scripts/gen_xcodeproj.py --check` + zero secrets/ATS weakening.
- `ios-unit-contract-tests` — `xcodebuild test` (`CODE_SIGNING_ALLOWED=NO -parallel-testing-enabled NO`) on an available iOS Simulator: contract decoding, SSE framing, Keychain/`EndpointPolicy`, `-sim-url`/`LINKLAN_SIM_URL`.
- `ios-simulator-demo` — `-demo` launch across all 5 tabs (`Dashboard`, `Internet`, `Network`, `Services`, `Settings` 3-group list) in light/dark.
- `ios-simulator-live-sim` — Debug launch with `-sim-url http://127.0.0.1:<port>` (or `LINKLAN_SIM_URL`) against live `sim-la7` + `apps/api` preserving ATS.

## How to get to it (user POV)

- Launch `OpenLinklan` on iOS Simulator with `-demo` or `-sim-url http://127.0.0.1:<port>`.
- Traverse `tab.dashboard`, `tab.internet`, `tab.network`, `tab.services`, `tab.settings` in Light and Dark appearances.

## Driving it with Xcode & `simctl` (macOS host)

Preconditions: macOS host with Xcode installed and an available iOS Simulator (`xcrun simctl list devices available`).

1. Run `python3 apps/ios/scripts/gen_xcodeproj.py --check`.
2. Run `bash apps/ios/scripts/verify-ios-sim.sh --udid <SIMULATOR_UDID> [--sim-url http://127.0.0.1:9090]`, or manually run:
   `xcodebuild test -project apps/ios/OpenLinklan.xcodeproj -scheme OpenLinklan -destination 'platform=iOS Simulator,id=<SIMULATOR_UDID>' -parallel-testing-enabled NO CODE_SIGNING_ALLOWED=NO`.
3. Launch with `-demo` or `-sim-url`, traverse the 5 tabs and `openlinklan://sms/thr_001`, capture light/dark PNGs (`xcrun simctl ui <SIMULATOR_UDID> appearance light|dark` + `xcrun simctl io <SIMULATOR_UDID> screenshot <path>`), and visually inspect the screenshots.

## Gotchas

- Never drive the same Simulator UDID concurrently; pass `-parallel-testing-enabled NO` on memory-constrained CI runners.
- `-sim-url`/`LINKLAN_SIM_URL` is `#if DEBUG` only and enforces `EndpointPolicy.validate(url:)` + ATS (`http://127.0.0.1`, `localhost`, `192.168.42..49.1`, or `https://...`); cleartext `100.64.x.x` or public HTTP is rejected.
