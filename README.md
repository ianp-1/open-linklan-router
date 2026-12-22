<!-- prettier-ignore -->
<div align="center">

<img src="./apps/web/public/favicon.svg" alt="open-linklan-router logo" width="84" />

# open-linklan-router

*Local-first, 100% `/data`-only open-source firmware overlay for the Linklan LA7-5G (MediaTek MT6877) 5G mobile router*

[![CI](https://img.shields.io/github/actions/workflow/status/ianp-1/open-linklan-router/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/ianp-1/open-linklan-router/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/ianp-1/open-linklan-router?style=flat-square&label=Stars)](https://github.com/ianp-1/open-linklan-router/stargazers)
[![Release](https://img.shields.io/github/v/release/ianp-1/open-linklan-router?style=flat-square)](https://github.com/ianp-1/open-linklan-router/releases)
![Target](https://img.shields.io/badge/Target-LA7--5G_(MT6877)-0a7cff?style=flat-square)
![Rust](https://img.shields.io/badge/Agent-Rust_aarch64--musl-dea584?style=flat-square&logo=rust&logoColor=white)
![React](https://img.shields.io/badge/Web-React_19-149eca?style=flat-square&logo=react&logoColor=white)
![Swift](https://img.shields.io/badge/iOS-Swift_6-f05138?style=flat-square&logo=swift&logoColor=white)
![License](https://img.shields.io/badge/License-MIT-blue?style=flat-square)

[Overview](#overview) • [Why open-linklan-router?](#why-open-linklan-router) • [Screenshots](#screenshots) • [Features](#features) • [Architecture](#architecture) • [Quick start](#quick-start) • [Host CLI and MCP](#host-cli-and-mcp) • [FAQ](#faq) • [Safety](#safety-and-reversibility) • [Docs](#documentation)

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/images/web-dashboard-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="./docs/images/web-dashboard-light.png" />
  <img src="./docs/images/web-dashboard-dark.png" alt="open-linklan-router Web Console dashboard showing 5G NR SA signal, battery smart charging cap, thermals, and multi-WAN failover on Linklan LA7-5G" width="820" />
</picture>

</div>

`open-linklan-router` is an open-source, self-hosted control stack for the **Linklan `LA7-5G` 5G mobile hotspot / MiFi router** (MediaTek `MT6877` / `aarch64`, Android 11). It replaces vendor cloud-dependent eSIM services and stock control daemons with a single static Rust binary, an embedded React 19 Web Console, a native SwiftUI iOS companion app, a `240x320` on-device LCD interface, and a cross-platform CLI + MCP server — **without unlocking the bootloader or modifying system partitions**.

> [!IMPORTANT]
> Every installed binary, APK, and state file stays under `/data/`. The locked bootloader, `dm-verity` system partitions, and modem calibration partitions stay untouched. Running `uninstall.sh` or performing a factory reset restores the router to stock.

## Overview

Stock firmware on the Linklan `LA7-5G` bundles cloud-dependent eSIM services, an exposed local control daemon on port `8882`, and unused Android system apps that consume over 200 MB of RAM. `open-linklan` moves router control onto a local-first REST and SSE control plane (`:9090`) that operates with zero external web dependencies over USB RNDIS (`192.168.42.1`), 5 GHz Wi-Fi SoftAP (`192.168.43.1`), or Tailscale.

| Property | Specification |
| :--- | :--- |
| **Target device** | Linklan `LA7-5G` (`full_k6877v1_64_mifi_m2h_eau_txw`) |
| **SoC and OS** | MediaTek `mt6877` (`aarch64`), Linux `4.14.186`, Android 11 (`dm-verity`, locked bootloader) |
| **Install footprint** | Static `aarch64-unknown-linux-musl` binary (`<= 8 MiB` release, `<= 24 MiB` RSS) in `/data/local/linklan-agent/` |
| **API catalog** | `135` REST paths (`173` operations) and discriminated `SseEvent` stream exported in `contracts/openapi.json` |
| **Idle overhead** | Backend modem and sysfs polling drops to `0%` when no SSE clients are connected |

## Why `open-linklan-router`?

| Capability | Stock LA7-5G Firmware | `open-linklan-router` |
| :--- | :--- | :--- |
| **Bootloader / flashing** | Locked stock firmware | Still locked — 100% `/data`-only, reversible via `uninstall.sh` |
| **eSIM provisioning (SGP.22)** | Cloud-dependent vendor service | Clean-room local Rust LPA + iOS ES10b offline phone proxy |
| **Modem & 5G/LTE band locking** | Limited vendor UI | Direct `rild-atci` control, band locks, PCI view, guarded AT console |
| **Battery health** | Charges to 100% continuously | Live sysfs Smart Charging caps (`60%`–`100%`) + 8 thermal zones |
| **Networking** | Basic SoftAP | Multi-WAN failover (5G / Wi-Fi / USB Ethernet), Tailscale, DoH |
| **Remote control & automation** | Exposed port `8882` daemon | Local-first REST + SSE (`:9090`), Web Console, iOS app, CLI, MCP server |
| **Telemetry / privacy** | Vendor cloud services | Zero telemetry by default (opt-in OTLP only) |
| **Memory overhead** | Stock apps consume `200+ MB` RAM | Single static Rust agent (`<= 24 MiB` RSS) + reversible debloat |

## Screenshots

### Web Console

| eSIM and Multi-SIM (Dark) | Battery and Thermals (Light) |
| :---: | :---: |
| <img src="./docs/images/web-esim-dark.png" alt="Web Console eSIM and Multi-SIM management in dark mode" width="420" /> | <img src="./docs/images/web-battery-light.png" alt="Web Console Battery, Smart Charging, and Thermals in light mode" width="420" /> |

### iOS companion app

<p align="center">
  <img src="./docs/images/ios-dashboard-light.png" alt="iOS Dashboard in light mode" width="230" />&nbsp;&nbsp;
  <img src="./docs/images/ios-dashboard-dark.png" alt="iOS Dashboard in dark mode" width="230" />&nbsp;&nbsp;
  <img src="./docs/images/ios-battery-dark.png" alt="iOS Battery and Thermals in dark mode" width="230" />
</p>

### On-device `240x320` LCD

<p align="center">
  <img src="./apps/lcd/tests/golden/page1-signal.png" alt="On-device LCD Signal view" width="190" />&nbsp;&nbsp;
  <img src="./apps/lcd/tests/golden/page3-power.png" alt="On-device LCD Power and Thermals view" width="190" />&nbsp;&nbsp;
  <img src="./apps/lcd/tests/golden/page4-network.png" alt="On-device LCD Network and Mesh view" width="190" />
</p>

## Features

- **Direct modem and RF control.** Communicates over `/dev/socket/rild-atci` with priority lanes, reconnect-on-desync handling, 5G/LTE band locks, PCI inspection, APN management, and a denylist-guarded AT console.
- **Native SGP.22 eSIM.** Runs a clean-room Rust Local Profile Assistant for SM-DP+ downloads over router WAN, plus a stateless ES10b phone-proxy mode so the iOS app can bootstrap the first profile when the router has no internet access.
- **Multi-WAN failover.** Coordinates 5G cellular, Wi-Fi repeater, and USB Ethernet uplinks through a deterministic state machine with captive-portal detection and automatic fallback.
- **Smart Charging and thermals.** Sets live battery charge caps (`60%` to `100%` in `5%` steps) through kernel sysfs and monitors 8 active thermal zones, including `mtktsbtsnrpa` (5G NR PA).
- **Mesh VPN and encrypted DNS.** Manages a `tailscaled` sidecar with exit-node routing and policy-routing self-heal alongside a built-in DNS-over-HTTPS proxy on port `5353`.
- **SMS and OTP forwarding.** Stores threads locally, renders a 15-second OTP overlay on the router screen, and forwards codes to Bark (AES-GCM end-to-end encrypted), ntfy, HMAC webhooks, SMTP, or SMS.
- **Offline-first UI across every client.** Embeds the pre-gzipped React 19 Web Console inside the Rust binary with zero CDN requests, pairs with a zero-dependency Swift 6 iOS app, and replaces `cn.kte.mifi` on the `240x320` hardware screen with a pure Canvas APK.
- **Signed A/B OTA updates (user-managed).** Verifies detached Ed25519 signatures over `manifest.v1.json`, swaps `f2fs` slots atomically, and enforces a 60-second `CLOCK_BOOTTIME` health trial with automatic rollback. No default OTA server or signing key is bundled; supply your own via `--ota-pubkey` and `ota_base_url` in `config.toml` (or `--ota-url`).
- **Reversible debloat.** Suspends allowlisted vendor packages and non-critical services via `pm disable-user` and records every change so `uninstall.sh` restores stock behavior cleanly.

## Architecture

```mermaid
flowchart LR
    Web["Web Console (apps/web)"]
    iOS["iOS App & Widgets (apps/ios)"]
    CLI["Host CLI & MCP (apps/cli)"]
    LCD["240x320 LCD (apps/lcd)"]

    Agent["linklan-agent (:9090 REST + SSE)"]

    Modem["rild-atci & eUICC"]
    Sysfs["Battery, Smart Cap & Thermals"]
    Stub["boot-stub APK (uid=1000)"]
    Net["Multi-WAN, Tailscale & DoH"]
    OTA["A/B Slots & start.sh Supervisor"]

    Web -->|Cookie + SSE| Agent
    iOS -->|Bearer + SSE| Agent
    CLI -->|Bearer + SSE| Agent
    LCD -->|Loopback token| Agent

    Agent --> Modem
    Agent --> Sysfs
    Agent --> Stub
    Agent --> Net
    Agent --> OTA
```

### Repository layout

| Path | Role | Key stack |
| :--- | :--- | :--- |
| `apps/api` | On-device router daemon (`:9090`), `boot-stub` APK, and install/supervisor scripts | Rust (`aarch64-musl`), Axum, Tokio, Rustls |
| `apps/web` | Embedded Web Console served as pre-gzipped bytes from `apps/api` | Bun, Vite, React 19, TypeScript, Tailwind v4, shadcn/ui |
| `apps/ios` | Companion app, WidgetKit widgets, and local `pushType: nil` Live Activities | Swift 6, SwiftUI, zero external SPM deps |
| `apps/lcd` | Button-driven `240x320` on-device screen replacement (`com.openlinklan.lcd`) | Android `View`/`Canvas`, AOSP platform signing |
| `apps/cli` | Cross-platform host CLI (`linklan`) and optional stdio MCP server | Rust (`linklan-cli`), Clap, Reqwest |
| `crates/` | Shared wire types, modem protocol, networking, and embedded web asset crates | `linklan-types`, `linklan-modem`, `linklan-net`, `linklan-web-assets` |
| `contracts/` | Single-source OpenAPI spec, golden REST and SSE fixtures, and OEM init graph | `contracts/openapi.json`, schema validators |
| `formal/` | Formal TLA+ specifications for concurrency, OTA, eSIM, failover, and controls | 8 TLA+ models (10 positive + 10 buggy configs) |
| `tools/sim-la7` | Virtual LA7-5G simulator (`rild`, eUICC, SM-DP+, sysfs, OTA, Linux `netns`) | Rust simulator, QEMU `aarch64` & Android 11 AVD tests |

## Quick start

> [!TIP]
> You do not need physical LA7-5G hardware to explore or develop `open-linklan`. The virtual simulator in `tools/sim-la7` runs the unmodified Rust agent, Web Console, CLI, and LCD app locally on Linux or WSL2.

### Run locally with the simulator

Prerequisites: Linux or WSL2, Rust toolchain, `bun`, and `just` (optional).

```sh
# Start sim-la7, linklan-agent, and the Vite HMR Web Console
just dev
```

Or invoke the script directly:

```sh
bash scripts/dev-stack.sh
```

Pass `--no-web` to run only the simulator and agent, or `--skip-build` to reuse existing debug binaries.

### Deploy to a Linklan LA7-5G

Prerequisites: `adb` over USB with stock `persist.sys.usb.config` containing `adb`, `bun`, and the Rust `aarch64-unknown-linux-musl` cross-compilation toolchain.

1. Build the embedded Web Console assets:

```sh
bun install --cwd apps/web
bun run --cwd apps/web build
```

2. Cross-compile the static `aarch64` router binary:

```sh
cargo build --release --target aarch64-unknown-linux-musl -p linklan-agent
```

3. Push the binary, supervisor (`start.sh`), `uninstall.sh`, and `boot-stub` APK to `/data/local/linklan-agent/`:

```sh
sh apps/api/scripts/setup.sh
```

4. Open the Web Console and complete first-boot admin password setup:
   - Over USB RNDIS: `http://192.168.42.1:9090`
   - Over Wi-Fi SoftAP: `http://192.168.43.1:9090`

For subsequent binary updates over ADB, run `sh apps/api/scripts/deploy.sh`.

### Revert to stock

Run the idempotent uninstall script over ADB to stop the supervisor, flush custom routing and firewall rules, re-enable suspended packages, remove `boot-stub` and `apps/lcd`, and delete `/data/local/linklan-agent/`:

```sh
adb shell "su 0 sh /data/local/linklan-agent/uninstall.sh"
```

## Host CLI and MCP

`linklan` (`apps/cli`) manages hardware routers and local simulator instances over USB, Wi-Fi, or Tailscale with automatic transport racing and `0600` Bearer token storage.

Install a prebuilt binary from [GitHub Releases](https://github.com/ianp-1/open-linklan-router/releases) or build from source:

```sh
cargo install --path apps/cli
```

Common workflows:

```sh
# Authenticate and store a Bearer token (never passes secrets in argv)
linklan login

# Inspect cellular signal, battery cap, and connected client count
linklan status
linklan status --json --fields carrier_name,rsrp,battery_pct,clients_count

# Wait up to 60s for the next incoming SMS OTP code, then disconnect
linklan otp --wait 60s

# Stream bounded SSE events so the router returns to 0% idle polling
linklan watch --type telemetry,wan --once --timeout 15s --json

# Call any of the 173 OpenAPI operations directly
linklan api --list
```

`linklan` also includes a stdio JSON-RPC 2.0 MCP server for agent workflows:

```sh
# Read-only by default (10 inspection tools, zero idle SSE connections)
linklan mcp

# Opt in to 4 reversible write tools (charging cap, WAN policy, plugins, DNS/LCD)
linklan mcp --allow-writes
```

Destructive mutations (raw AT, eSIM changes, SMS send/delete, reboot, OTA, SoftAP edits, debloat, and token management) are permanently excluded from MCP and require interactive confirmation or `--yes` in the CLI. See [docs/cli.md](docs/cli.md) for full flag, scope, and exit-code details.

## Safety and reversibility

> [!WARNING]
> Never unlock the bootloader, write flash or calibration partitions (`nvram`, `nvdata`, `nvcfg`, `protect1`, `protect2`, `proinfo`, `boot_*`, `vendor_boot_*`, `vbmeta*`, `super`, `preloader_*`, `seccfg`, `otp`), run `ktecmdexec -wifipa=`, invoke `kted`'s `allowModifyRoPro`, or modify `persist.sys.usb.config`.

- **Locked-bootloader boot persistence.** `boot-stub` (`apps/api/boot-stub`) is signed with the public AOSP platform test key verified at build time and launches `start.sh` on `LOCKED_BOOT_COMPLETED` without modifying `/system` or `/vendor`.
- **Crash-safe OTA and storage.** Writes to active slot markers, trial counters, and RF rollback state use `write tmp -> fsync -> rename -> fsync(dir)`. Boot-loop fuses and trial timeouts use `CLOCK_BOOTTIME` so SoC suspend never skews timers.
- **Auth and redaction boundaries.** Admin passwords use Argon2id (`16 MiB`, concurrency-capped). Web sessions use `HttpOnly; SameSite=Strict` cookies with `Origin` and `Host` allowlists. CLI and iOS clients use SHA-256-hashed 256-bit Bearer tokens, and diagnostics bundles scrub subscriber PII and secrets before export.
- **Privacy and telemetry.** Optional OpenTelemetry (OTLP/HTTP) export is **disabled by default** (`enabled: false`, empty endpoint). No telemetry leaves the router unless explicitly configured.

## Development

Enable the repository git hooks once after cloning:

```sh
git config core.hooksPath .githooks
```

Run the relevant verification scope for the part of the stack you change:

| Scope | Command | Notes |
| :--- | :--- | :--- |
| Guardrails and contracts | `just guard` | Runs `.ci/repo-guard.py` and `contracts/scripts/validate-contracts.mjs` |
| Rust workspace | `just api` | Format check, `clippy -D warnings`, and workspace tests (Linux/WSL2) |
| Host CLI | `bash .ci/run-ci.sh --scope cli` | Clippy, tests, and `cargo-deny` audit for `linklan-cli` |
| Web Console | `just web` | Biome lint, TypeScript check, Bun tests, and Vite production build |
| On-device LCD | `bash apps/lcd/build.sh && bash apps/lcd/scripts/test-jvm.sh` | Builds APK and renders `240x320` golden PNGs with QR validation (Linux/WSL2) |
| Virtual simulator | `just sim` | Full-stack `sim-la7` + API + Web + LCD + Linux `netns` verification |
| iOS companion | `python3 apps/ios/scripts/gen_xcodeproj.py --check` | Validates deterministic Xcode project generation (macOS runs `xcodebuild test`) |
| Formal verification | `bash .ci/run-ci.sh --scope formal` | Runs TLC on all 8 TLA+ models in `formal/` (10 positive + 10 buggy configs) |

> [!NOTE]
> The `apps/api`, `apps/lcd`, `tools/sim-la7`, and `formal` test suites require Linux or Ubuntu WSL2 because they exercise Unix domain sockets, Linux network namespaces, or POSIX tooling.

## Documentation

Browse [docs/README.md](docs/README.md) for the full documentation index, or jump straight to a subsystem guide:

| Guide | Covers |
| :--- | :--- |
| [docs/architecture.md](docs/architecture.md) | Monorepo boundaries, memory budgets, cross-stack contracts, and architectural decisions |
| [docs/hardware-probe.md](docs/hardware-probe.md) | Verified LA7-5G hardware, USB/ADB, sysfs sensors, display/keypad, and RAM debloat audit |
| [docs/modem-and-network.md](docs/modem-and-network.md) | `rild-atci` framing, MT6877 AT commands, SGP.22 eSIM, SoftAP, and `netd`/IPv6 rules |
| [docs/multi-wan-architecture.md](docs/multi-wan-architecture.md) | `WanManager` actor, pure policy reducer invariants, and failover gates |
| [docs/persistence-and-safety.md](docs/persistence-and-safety.md) | `/data`-only persistence, A/B OTA atomicity, auth boundaries, and `uninstall.sh` |
| [docs/ios-architecture.md](docs/ios-architecture.md) | Swift 6 app structure, ad-hoc IPA baseline, byte-chunk SSE, ATS, and ES10b proxy |
| [docs/lcd-ui.md](docs/lcd-ui.md) | `240x320` Canvas architecture, hardware button remapping (`ControlsRemap`), and 5-page deck |
| [docs/cli.md](docs/cli.md) | Host CLI profiles, transport racing, Bearer scopes, `linklan api`, and `linklan mcp` |
| [docs/observability.md](docs/observability.md) | Optional OpenTelemetry (OTLP/HTTP) telemetry (off by default), log sources, loop prevention, and redaction |
| [docs/oem-parity-audit.md](docs/oem-parity-audit.md) | Clean-room OEM init/`onrestart` graph, `kted`/`ktecmdexec` contracts, and SELinux notes |
| [docs/cicd-and-testing.md](docs/cicd-and-testing.md) | CI pipeline, Ed25519 OTA signing, virtual ceiling test tiers, and Minimal-HIL policy |

## FAQ

**Does `open-linklan-router` unlock the bootloader or flash partitions?**
No. Every binary, APK, and state file stays under `/data/`. The locked bootloader, `dm-verity` system partitions, and modem calibration partitions (`nvram`, `nvdata`, `nvcfg`, `proinfo`, `boot`, `vbmeta`, etc.) are never modified.

**How do I revert to stock firmware?**
Run `adb shell "su 0 sh /data/local/linklan-agent/uninstall.sh"` (or perform a factory reset). It stops the supervisor, flushes custom routing/firewall rules, re-enables suspended vendor packages, removes `boot-stub` and `apps/lcd`, and deletes `/data/local/linklan-agent/`.

**What hardware is supported?**
This project specifically targets the **Linklan `LA7-5G`** (`full_k6877v1_64_mifi_m2h_eau_txw`, MediaTek `mt6877`, Linux `4.14.186`, Android 11). It is not a generic OpenWrt image.

**Can I try or develop it without buying a LA7-5G?**
Yes. Run `just dev` (or `bash scripts/dev-stack.sh`) on Linux or WSL2 to start `tools/sim-la7`, the virtual router simulator covering `rild-atci`, eUICC/SM-DP+, sysfs battery/thermals, and multi-WAN failover.

**Does it phone home, send telemetry, or push vendor OTA updates?**
No. OpenTelemetry (OTLP/HTTP) export is disabled by default (`enabled: false`, empty endpoint), and signed A/B OTA ships with no default server or signing keys — users supply their own via `--ota-pubkey` and `ota_base_url` if they want self-managed updates.

**How does eSIM download work when the router has no internet?**
Through a stateless ES10b phone-proxy mode: the native iOS companion app reaches the carrier's SM-DP+ server over your phone's internet connection while the router's eUICC handles local cryptographic challenges over USB or SoftAP.

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for local simulator setup, verification commands, and pull request guidelines, and [SECURITY.md](SECURITY.md) for private vulnerability reporting. This project is licensed under the [MIT License](LICENSE); see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for third-party attributions.

If `open-linklan-router` helped free your LA7-5G from vendor cloud lock-in, consider starring the repository to help others discover it.

## Disclaimer and Trademarks

`open-linklan` is an independent, community-maintained open-source project and is **not affiliated with, endorsed by, or sponsored by** Linklan, MediaTek, Google/Android, Apple, Tailscale, GSMA, or LinksField. All product names, logos, and brands are the property of their respective owners and are used solely for identification and interoperability. Running modified control software on router hardware is at your own risk; always keep USB ADB recovery intact and follow the `/data`-only safety boundaries in [docs/persistence-and-safety.md](docs/persistence-and-safety.md).
