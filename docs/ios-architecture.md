# `apps/ios` SwiftUI Architecture

## 1. Core Stack, Build & Packaging
- **Stack:** Pure Swift 6 (`strict concurrency`), SwiftUI (`iOS 27+`), `@Observable`, zero third-party SPM dependencies (`SwiftUI`, `Observation`, `Charts`, `Security`, `AVFoundation`, `PhotosUI`, `Network`, `WidgetKit`). Layout: `App/`, `Core/{Networking,Security,Models,Design,Demo}`, `Features/{Dashboard,Internet,Network,Services,Settings}`, `Shared/AppGroupSnapshot`, `Widgets/`, `Tests/`. Keep source files within `.ci/guard.json` line limits (`warn 900`, `max 1200`).
- **Build & Verification:** Deterministic `apps/ios/scripts/gen_xcodeproj.py` (`objectVersion = 77`). Build and test on macOS with Xcode using `xcodebuild test -project apps/ios/OpenLinklan.xcodeproj -scheme OpenLinklan -destination 'platform=iOS Simulator,id=<SIMULATOR_UDID>' -parallel-testing-enabled NO CODE_SIGNING_ALLOWED=NO` (or via `bash apps/ios/scripts/verify-ios-sim.sh --udid <SIMULATOR_UDID>`). Packaged as an **ad-hoc signed `arm64` IPA** for AltStore or other sideloading workflows.

## 2. Ad-Hoc IPA Baseline & Live Activities (`ActivityKit`)
- **`pushType: nil` v1.0 baseline (AltStore / FlareStore):** Ad-hoc/free-account and third-party UDID signing services lack explicit `aps-environment` + team `.p8` APNs keys and rewrite `CFBundleIdentifier`, so foreground SSE + `AppGroupSnapshot` (`pushType: nil`) is the guaranteed v1.0 Live Activity baseline.
- **Lock-screen SMS push without APNs:** Pair `apps/api`'s **Bark** (AES-GCM E2E, `copy=<otp>`, Time Sensitive, `url=openlinklan://sms/<threadId>`) or **ntfy** sink with foreground `SseEvent::SmsReceived` local `UNUserNotificationCenter` banners. Register `openlinklan://sms/<threadId>` deep links and iOS **App Intents** (*"Copy Latest Router OTP"*, *"Send SMS via Router"*).
- **Optional paid-team APNs (`pushType: .token`):** Explicit opt-in only; derive `apns-topic` from `Bundle.main.bundleIdentifier`, observe `pushTokenUpdates`, and fall back silently to `pushType: nil` if rejected.
- **WidgetKit & Stale Budgets:**
  - `SignalLiveActivity` renders explicit `context.isStale` UI after `updatedAt + 60s`.
  - Keep Apple `Charts` and telemetry ring buffers strictly out of `Widgets/` and `Shared/` (`< ~30 MB` WidgetKit ceiling).
  - Debounce `WidgetCenter.shared.reloadTimelines` (`>= 30–60s` or discrete band/quality changes — never on 1 Hz SSE ticks).

## 3. SSE Client, ATS, Auth & Offline Testing
- **Byte-Chunk SSE Parser (`URLSession.bytes`):** Never use `AsyncBytes.lines` (strips empty lines required as `\n\n` SSE delimiters). Parse raw UTF-8 byte chunks with `Last-Event-ID` on a dedicated `URLSessionConfiguration.ephemeral` (`timeoutIntervalForResource = .infinity`) separate from 15s REST calls. Enforce heartbeat watchdog against `: ping\n\n`, tear down via `NWPathMonitor` + `scenePhase` (pause in `.background`, stop retry on `401`).
- **ATS & Endpoint Failover:** `App-Info.plist` sets `NSAllowsLocalNetworking` plus explicit exceptions **only** for `192.168.42..=49.1` (matching `apps/api`'s `Host` allowlist for `rndis0`, `ap0`, and Android `PrivateAddressCoordinator` relocations). Remote endpoints (such as Tailscale MagicDNS hosts) are user-configured and should use HTTPS. `NSAllowsArbitraryLoads` is forbidden (`repo-guard.py` hard-fail). Never send cleartext HTTP over `100.64.0.0/10` or public hosts. Auto-failover: `NWPathMonitor`/mDNS (`_linklan._tcp`) -> active `192.168.42..=49.1:9090` -> configured remote HTTPS endpoint.
- **Auth & Mutation Safety:** Store Bearer tokens only in Keychain (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`). Never auto-retry non-idempotent mutations (`x-idempotent: false`: reboot, eSIM, SMS send/delete, raw AT, OTA).
- **ES10b Phone-Proxy:** For zero-WAN first-eSIM bootstrap, call `apps/api`'s stateless `/api/esim/es10b/*` endpoints while running SM-DP+ HTTPS (`URLSession` + bundled GSMA CI roots) over iPhone cellular.
- **IA & Offline Tests:** Mirrors the 5-tab IA in `PRODUCT.md` and `contracts/openapi.json` (`DemoFixtures`, `-demo`, `#if DEBUG` `-sim-url`, and `isRunningUnderXCTest` guards).

## 4. Cross-Stack Contract Alignment
- `JSONDecoder` uses a custom RFC3339 date strategy supporting `.withFractionalSeconds` (with non-fractional fallback), `unknown(String)` enum fallbacks, and canonical `SignalQuality` thresholds verified against `contracts/fixtures/*.json` and `contracts/fixtures/sse/*.txt`.
