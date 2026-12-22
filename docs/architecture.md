# Open-Linklan Architecture

## 1. Monorepo Layout & Ownership

```text
open-linklan/
├── DESIGN.md / PRODUCT.md     # Web + iOS design tokens, visual rules & IA spec
├── AGENTS.md                  # Validation scopes, LA7-5G safety boundaries, delivery rules
├── docs/                      # Hardware probe, modem/net, Multi-WAN, safety, iOS, LCD, CLI, CI
├── contracts/                 # Rust-exported openapi.json, SseEvent fixtures, oem-init-graph.json
├── formal/                    # 8 TLA+ models (10 positive + 10 *_Buggy.cfg checks)
├── crates/linklan-types/      # Shared wire types & redaction primitives (apps/api + apps/cli)
├── tools/sim-la7/             # Virtual LA7-5G simulator (rild, eUICC/SM-DP+, sysfs, shims, OTA)
└── apps/
    ├── api/                   # Static Rust agent (aarch64-unknown-linux-musl, :9090) + boot-stub APK + scripts/
    ├── web/                   # Embedded Web Console (bun + Vite + React 19 + Tailwind v4 + shadcn/ui)
    ├── ios/                   # Swift 6 / SwiftUI iOS 27 companion + Widgets (ad-hoc arm64 IPA)
    ├── lcd/                   # 240x320 Android Canvas APK (com.openlinklan.lcd replacing cn.kte.mifi)
    └── cli/                   # Cross-platform host Rust CLI (linklan) & thin optional linklan mcp
```

## 2. `apps/api` — On-Device Rust Agent

- **Footprint & Runtime (`4.14.186`, `~848 MB` `MemAvailable`, `945 MB` used PSS, `430 MB` ZRAM):** Static `aarch64-unknown-linux-musl` (`<= 8 MiB` `release` / `<= 10 MiB` PR `release-ci`, `<= 24 MiB` RSS; `ring`, `reqwest` `default-features = false`, `opt-level = "z"`, `lto = "fat"`, `panic = "abort"`, `strip = true`). Serves pre-gzipped `apps/web/dist` (or `--web-dir` / `LINKLAN_WEB_DIR`). Uses `current_thread` Tokio with `max_blocking_threads(4)`, zero inline blocking I/O on the executor, bounded SSE `broadcast`, and `CLOCK_BOOTTIME` for rate-limit/trial timers.
- **Process Topology & Debloat:** `linklan-agent` (`<= 24 MiB` RSS) is the sole resident Rust daemon under `start.sh`'s `flock` supervisor, paired with on-demand `boot-stub` (`<= 128 KiB` APK), runtime-enabled `tailscaled` (`<= 25 MB` binary, `<= 45 MB` RSS), and `apps/lcd` (`<= 512 KiB` APK, `<= 32 MiB` private / `<= 48 MiB` PSS replacing `cn.kte.mifi`'s `67.0 MB` PSS). See [hardware-probe.md](hardware-probe.md) and [oem-parity-audit.md](oem-parity-audit.md) for verified Tier 1–3 reversible debloat & `.rc` `onrestart` hazards.
- **Key Subsystems (see `contracts/openapi.json` for the live HTTP/SSE surface):**
  - **`modem/` & `esim/`:** Single-flight `/dev/socket/rild-atci` actor with priority lanes, reconnect-on-desync, AT NVRAM/UICC denylist, 120-sample telemetry ring (`< 8 KB` RAM), native Rust SGP.22 eSIM + stateless ES10b phone-proxy, and `boot-stub` Android provider routing for SMS/APN ([modem-and-network.md](modem-and-network.md)).
  - **`net/`:** Multi-WAN `WanManager` ([multi-wan-architecture.md](multi-wan-architecture.md)), `tailscaled` bypass rules (`< 10000`) + netlink watcher + `tether_offload_disabled=1`, `hostapd`/`ip neigh` client discovery, SoftAP via `boot-stub` + RAM-only MT6635 TX power, DoH on `0.0.0.0:5353`, and interface traffic/quotas (no L7 DPI).
  - **`services/` & `updater/`:** Event-driven SMS/OTP forwarding (Bark E2E, ntfy, HMAC webhook, SMTP, SMS-to-SMS, bounded 50-entry retry queue), scheduler, Smart Charging (`60..100` step `5`), hardware button remapper (`ControlsRemap`), reversible debloat, and Ed25519-signed A/B OTA with 60s health-trial rollback ([persistence-and-safety.md](persistence-and-safety.md)).
  - **`otel/` & Diagnostics:** Optional OpenTelemetry (OTLP/HTTP JSON) export is **disabled by default** (`enabled: false`, empty endpoint; `--mock`, `SIM_LA7_STATE_FILE`, and `LINKLAN_OTLP_ENDPOINT=off` enforce offline isolation; see [observability.md](observability.md)). A custom panic hook writes `state/last_panic.txt` and `GET /api/diagnostics/bundle` exports redacted offline diagnostics.
  - **Loopback Auth & Idle Discipline:** `0640 root:system` loopback tokens (`lcd.token`, `stub.token`) authenticate `apps/lcd` and `boot-stub` on `127.0.0.1:9090`. Backend modem/sysfs polling drops to `0%` whenever `sse_subscribers == 0`; active streams emit `: ping\n\n` every `5–15s`. `:80` (`boa`) stays untouched.

## 3. `apps/web`, `apps/ios`, `apps/lcd` & Cross-Stack Contracts

- **`apps/web`:** `bun` + Vite + React 19 + strict TS + Tailwind v4 + `shadcn/ui` + `wouter`, gzip-embedded in `apps/api`. `index.html` uses `Cache-Control: no-cache` + `ETag`; `/assets/*` are content-hashed `immutable`; missing `/assets/*` and `/api/*` return real `404`. `manifest.webmanifest` ships **without a Service Worker** so A/B OTA rollbacks never poison caches. Zero external CDNs or `.woff2` files. Uses `HttpOnly; SameSite=Strict` cookies (`Origin` + `Host` checks) and direct single-tab `EventSource` (`Live` / `Stale >5s` / `Restarting` / `Offline`).
- **`apps/ios` & `apps/lcd`:** See [ios-architecture.md](ios-architecture.md) (Swift 6 / SwiftUI, zero SPM deps, ad-hoc `arm64` IPA with `pushType: nil` Live Activities, ATS, ES10b phone-proxy) and [lcd-ui.md](lcd-ui.md) (`240x320` pure Canvas, `CUSTOM_KEY_PRESS`, 5-page deck).
- **Contract Single Source of Truth (`contracts/openapi.json`):** Rust `utoipa` exports REST + discriminated `SseEvent` schemas (canonical 4-tier `SignalQuality`: `Strong >= -85`, `Good >= -95`, `Fair >= -105`, `Weak < -105` dBm on `-120..-70` dBm). `apps/web/scripts/gen-api-types.mjs` regenerates `apps/web/src/api/schema.d.ts`; Rust, TS, and Swift tests validate golden REST + `contracts/fixtures/sse/*.txt` fixtures (RFC3339 fractional seconds + `unknown(String)` enum fallbacks).

## 4. Resolved Architecture Decisions

1. **LAN TLS & PWA:** Plain HTTP on LAN/USB (`192.168.42..=49.1:9090`) + Tailscale MagicDNS HTTPS; no Service Worker.
2. **iOS Packaging & Live Activities:** Ad-hoc signed `arm64` IPA for AltStore with foreground `pushType: nil` Live Activities as v1.0 baseline (optional paid-team `pushType: .token` opt-in).
3. **OTA Hosting & Verification:** Multi-target CI + `sim-la7` / ceiling suites + Minimal-HIL policy ([cicd-and-testing.md](cicd-and-testing.md)); signed `manifest.v1.json` releases publish to cellular-reachable GitHub Releases (`ianp-1/open-linklan-router`).
