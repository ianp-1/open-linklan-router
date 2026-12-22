# Product

## Platform

adaptive

## Stack

- `apps/web`: `bun` + Vite + React 19 + TypeScript + Tailwind CSS v4 + `shadcn/ui` + `lucide-react` (offline-first embedded SPA served from `:9090`)
- `apps/ios`: Swift 6 + SwiftUI iOS 27+ (Liquid Glass) + WidgetKit + local `pushType: nil` Live Activity (zero SPM deps)
- `apps/api`: static `aarch64-unknown-linux-musl` Rust daemon (`:9090` REST + SSE, native SGP.22 eSIM, `rild-atci`, Multi-WAN, Tailscale, DoH, Ed25519 A/B OTA)
- `apps/lcd`: `240x320` Java/Kotlin `Canvas` APK (`com.openlinklan.lcd`) replacing `cn.kte.mifi` (button-only deck, loopback `:9090` SSE, 15s OTP overlay)

## Users

Power-users and travelers tethering laptops, phones, or field gear to a Linklan `LA7-5G` over USB RNDIS (`192.168.42.1`) or 5 GHz Wi-Fi SoftAP (`192.168.43.1`), managing 5G bands, eSIM profiles, Multi-WAN failover, Smart Charging thermals, and Tailscale on the move.

## Product Purpose

Deliver a fast, local-first control plane and telemetry interface for the Linklan `LA7-5G` (`mt6877` / Android 11) that removes vendor firmware bloat and LinksField cloud dependencies while staying 100% `/data`-only and reversible.

## Positioning

- **100% `/data`-only reversible operation:** Zero writes to locked system/vendor/boot/NVRAM flash partitions; clean rollback and `uninstall.sh` restore.
- **Direct modem & eUICC control:** Native `/dev/socket/rild-atci` RF/band/PCI controls and clean-room Rust SGP.22 eSIM without vendor cloud hops.
- **Thermal & battery care:** Live Smart Charging caps (`enable_sc` / `sc_tuisoc`) and 8 active thermal zones highlighting `mtktsbtsnrpa` (5G NR PA).
- **Resilient OTA & mesh networking:** Tailscale exit-node routing, Multi-WAN failover, and Ed25519-signed A/B OTA with a 60s health-trial rollback gate.

## Operating Context

Used over local LAN/USB in bright daylight travel scenes and dim rooms. Web and iOS surfaces communicate SSE freshness (`Live`, `Stale`, `Restarting`, `Offline`) immediately and gate destructive hardware actions behind explicit confirmation dialogs.

## Capabilities and Constraints

- **Unified 5-section packet-flow IA across Web and iOS (`Power` lives under `Settings`, never a 6th tab):**
  - `Dashboard` (`/`): health overview, active WAN pill, dual-color throughput/RF chart, signal spectrum gauge, shortcuts, top clients.
  - `Internet` (`/internet/:sub?`): `Cellular & SIM` (`esim`), `Bands & RF` (`radio`), `Multi-WAN` (`wan`), `SMS` (`sms`, with OTP forwarding), `AT Console` (`at`).
  - `Network` (`/network/:sub?`): `Clients` (`clients`), `Wi-Fi AP` (`wifi`), `Topology` (`topology`), `Traffic & QoS` (`traffic`, cellular quotas & SQM, no L7 DPI).
  - `Services` (`/services/:sub?`): `VPN` (`vpn`, Tailscale & WireGuard), `DNS & Firewall` (`dns`), `Automation` (`automation`, Scheduler, Alerts), `Plugins` (`plugins`).
  - `Settings` (`/settings/:sec?`): 3 labeled groups — `Device` (`general`, `battery`, `hardware`; iOS splits `Front Display` and `Hardware Buttons`), `Access` (`security`; iOS splits `Router Connection & Auth` and `Admin Password`), `System` (`updates`, `cleanup`, `tools`, `logs`). Legacy Web routes redirect cleanly to canonical paths.
- **Zero external network dependencies in UI:** No CDN fonts, icons, or external telemetry scripts; runs offline over `192.168.43.1:9090`.
- **Safety & redaction:** Non-idempotent mutations (`reboot`, APN, SMS send, raw AT, eSIM) never auto-retry; reversible debloat discloses hardware side effects (BLE, `cn.kte.mifi`). Real IMEI, SN, EID, ICCID, MAC, and credentials never appear in logs, fixtures, or mockups.

## Brand Commitments

- **Product name:** `open-linklan`
- **Reference craft bar:** GL.iNet, Ubiquiti UniFi Network, Starlink, Tailscale.
- **Committed design world:** Unified GL.iNet + UniFi calm hardware-console language across Web `shadcn/ui` (porcelain daylight + slate dark, 1px-bordered cards, cobalt accents, sky-blue Download + violet Upload) and SwiftUI iOS 27 Liquid Glass.

## Evidence on Hand

- Verified hardware/protocol specs in `docs/` (`hardware-probe.md`, `modem-and-network.md`, `multi-wan-architecture.md`, `persistence-and-safety.md`, `architecture.md`, `ios-architecture.md`, `lcd-ui.md`, `cicd-and-testing.md`).
- Fixture/mockup values (e.g., `-84 dBm`, `148.4 Mbps`, `53.6°C`, `100.64.0.42`, `89049032000000000000000000009012`) are synthetic placeholders.

## Product Principles

1. **Local-first, zero-cloud:** Core actions execute over LAN/USB without phone-home calls.
2. **Hardware truth over chrome:** Surface real RF, thermal, and eSIM states plainly.
3. **Reversible, guard-railed mutations:** Warn honestly before suspending BLE, LCD, or WAN.
4. **Native platform fidelity:** Idiomatic `shadcn/ui` + Tailwind v4 on Web and SwiftUI iOS 27 Liquid Glass on Apple devices.

## Accessibility & Inclusion

- WCAG AA contrast (`>= 4.5:1` body/labels, `>= 3:1` large numerals), `>= 13px` type floor.
- Minimum `44x44pt` touch targets on mobile/iOS, keyboard navigation, `tabular-nums` on dynamic metrics, and `prefers-reduced-motion` + `prefers-reduced-transparency` fallbacks.
