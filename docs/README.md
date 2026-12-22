# Open-Linklan Documentation

100% `/data`-only, reversible control stack for the Linklan `LA7-5G` (`mt6877` / `aarch64`, Android 11): Rust agent (`apps/api`), embedded Web Console (`apps/web`), iOS 27 app (`apps/ios`), `240x320` LCD UI (`apps/lcd`), and host CLI (`apps/cli`).

## Index

- [hardware-probe.md](hardware-probe.md) — Verified LA7-5G hardware, USB/ADB, partitions, sysfs battery/charging/thermals, display/keys, and real-PSS debloat audit.
- [modem-and-network.md](modem-and-network.md) — `/dev/socket/rild-atci` wire framing, MT6877 AT tables, SGP.22 eSIM, MT6635 SoftAP/TX power, `musl` DNS/TLS, `netd`/BPF/IPv6 rules, and Multi-WAN HIL-1 findings.
- [multi-wan-architecture.md](multi-wan-architecture.md) — `WanManager` actor & pure `policy::reduce` invariants, HIL-1 consequences, and open Multi-WAN HIL gates.
- [persistence-and-safety.md](persistence-and-safety.md) — Locked-bootloader `/data`-only boot persistence (`boot-stub` + `kted`/`ktecmdexec`), A/B OTA atomicity, auth/security boundaries, `uninstall.sh` checklist, and strict never-touch rules.
- [oem-parity-audit.md](oem-parity-audit.md) — Clean-room OEM `*.rc` init/onrestart graph, `kted`/`ktecmdexec` contract, `wpa_supplicant.conf` path, and SELinux v30 policy audit.
- [architecture.md](architecture.md) — Monorepo boundaries, runtime footprints, cross-stack contracts, and resolved architectural decisions.
- [ios-architecture.md](ios-architecture.md) — Swift 6 / SwiftUI app, ad-hoc IPA (`pushType: nil`) baseline, `URLSession.bytes` SSE, ATS, WidgetKit budget, and ES10b phone-proxy.
- [lcd-ui.md](lcd-ui.md) — `240x320` on-device LCD APK (`com.openlinklan.lcd`), `CUSTOM_KEY_PRESS` + `ControlsRemap` buttons, 5-page deck, and loopback SSE idle rules.
- [cli.md](cli.md) — Cross-platform host CLI (`linklan`), multi-transport profiles, Bearer scopes/revocation, bounded `watch`/`otp`, safety guards, and thin `linklan mcp`.
- [observability.md](observability.md) — Optional OpenTelemetry (OTLP/HTTP JSON) config (disabled by default), LA7-5G log sources, loop prevention, redaction, and buffer/rate caps.
- [cicd-and-testing.md](cicd-and-testing.md) — CI DAG, Ed25519 OTA signing, `sim-la7` & ceiling suite, Minimal-HIL policy (`hil-tailscale.mjs`), and optional self-hosted runner setup.

## Non-Negotiable `/data`-Only Rules

1. **Never touch read-only or calibration partitions:** Keep `/`, `/vendor`, `/product` (`dm-verity`), `boot_*`, `vbmeta*`, `super`, `md1img_*`, `nvram`, `nvdata`, `nvcfg`, `protect1/2`, `proinfo`, `preloader_*`, `seccfg`, and `otp` untouched; never unlock the bootloader.
2. **Keep runtime state in `/data` + RAM:** Binaries, configs, and state live under `/data/local/linklan-agent/`; persistence uses an AOSP `platform`-signed `/data/app` APK.
3. **Preserve `adbd` recovery:** Never alter `persist.sys.usb.config` (`adb`) so USB `adb shell` + `/system/xbin/su` stay reachable before `BOOT_COMPLETED`.
4. **Ship idempotent `./uninstall.sh`:** Stops agent/supervisor, flushes `ip rule`/`iptables`/`ip6tables`, re-enables disabled packages, uninstalls `boot-stub`/`apps/lcd`, and deletes `/data/local/linklan-agent/`.
