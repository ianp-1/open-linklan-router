# open-linklan

Open-source `/data`-only control stack for the Linklan LA7-5G router (`mt6877` / `aarch64`): static Rust agent (`apps/api`, `:9090` REST + SSE), embedded React Web Console (`apps/web`), SwiftUI iOS companion app (`apps/ios`), `240x320` on-device LCD UI (`apps/lcd`), and host CLI (`apps/cli`, `linklan`).

## Validation

Run the cheapest relevant scope before committing; `.ci/run-ci.sh` mirrors these checks. `api`, `lcd`, `sim`, and `formal` require Linux (or WSL2 on Windows) for Unix sockets and network namespaces.

| Scope | Command |
|---|---|
| `guard` | `python3 .ci/repo-guard.py && node contracts/scripts/validate-contracts.mjs` |
| `api` | `cargo fmt --all -- --check && cargo clippy --workspace -- -D warnings && cargo test --workspace` |
| `cli` | `bash .ci/run-ci.sh --scope cli` (or `cargo clippy -p linklan-cli --all-targets -- -D warnings && cargo test -p linklan-cli && cargo deny --manifest-path apps/cli/Cargo.toml --config apps/api/deny.toml check`) |
| `web` | `bun run --cwd apps/web lint && bun run --cwd apps/web typecheck && bun run --cwd apps/web test && bun run --cwd apps/web build` |
| `web-ui` | `bun run --cwd apps/web verify:ui && bun run --cwd apps/web verify:e2e -- --demo` |
| `lcd` | `bash apps/lcd/build.sh && bash apps/lcd/scripts/test-jvm.sh` |
| `sim` | `bash tools/sim-la7/verify-all.sh` (full-stack API + Web + LCD + `netns`) |
| `hil` | `node scripts/hil-tailscale.mjs --dry-run` |
| `ios` | `python3 apps/ios/scripts/gen_xcodeproj.py --check && xcodebuild test -project apps/ios/OpenLinklan.xcodeproj -scheme OpenLinklan -destination 'platform=iOS Simulator,name=iPhone 16 Pro' CODE_SIGNING_ALLOWED=NO` (macOS host) |
| `formal` | `tlc.sh -workers auto -config formal/<Spec>.cfg formal/<Spec>.tla` (8 models: 10 positive `.cfg` pass + 10 `*_Buggy.cfg` fail) |

## Hard Safety & Boundaries

- **LA7-5G (`/data`-only):** Never unlock the bootloader, write flash/calibration partitions (`nvram`, `nvdata`, `nvcfg`, `protect1`/`2`, `proinfo`, `boot_*`, `vendor_boot_*`, `vbmeta*`, `super`, `preloader_*`, `seccfg`, `otp`), run `ktecmdexec -wifipa=`, invoke `kted`'s `allowModifyRoPro`, or alter `persist.sys.usb.config`. Keep all on-device runtime state under `/data/local/linklan-agent/`.
- **Live LA7-5G access:** Use USB ADB (`su 0 <cmd>`, not `su -c`) or opt-in Tailscale ADB (`<router-tailscale-host>:5555`, enabled only when `/data/local/linklan-agent/state/dev_adb_tailscale` exists for `tailscale0`-only `:5555`). Keep probes reversible and restore router state afterward. Never test eSIM mutations on live hardware; use `tools/sim-la7`.
- **PII & secrets:** Never commit credentials, keys, or real hardware/subscriber PII (IMEI, SN, EID, ICCID, MAC, cell IDs, phone numbers, SMS bodies). `.ci/repo-guard.py` blocks `.p8`/`.pk8`/`.pem`/`.key`, `NSAllowsArbitraryLoads`, and `danger_accept_invalid_certs`.
- **Modularity & generated files:** Check active branch first; keep diffs scoped and source files under `.ci/guard.json` limits (warns `900`, fails `1200` non-blank lines). Never hand-edit `apps/web/src/api/schema.d.ts` (`bun run --cwd apps/web gen:api`) or `apps/ios/OpenLinklan.xcodeproj/` (`python3 apps/ios/scripts/gen_xcodeproj.py`).
- **Offline & UI:** Use `bun` (never `npm`/`yarn`) for `apps/web`. Keep `apps/web`, `apps/lcd`, and `apps/ios` strictly offline-first (zero external CDNs/fonts) and wired to `contracts/openapi.json` (`135` REST paths, `173` ops) + `:9090`. Follow `DESIGN.md`, `PRODUCT.md`, and `.agents/skills/verify/SKILL.md`. On macOS hosts, never drive the same iOS Simulator UDID concurrently.
- **Privacy & telemetry:** Optional OpenTelemetry (OTLP/HTTP) export is disabled by default (`enabled: false`, empty endpoint). Keep tests, mock runs, and simulator runs strictly offline.

## Contribution & Delivery Workflow

Follow standard fork-based GitHub PR workflow (see [CONTRIBUTING.md](CONTRIBUTING.md)):
1. Fork or branch from `main` using a descriptive branch name.
2. Run the matching scoped checks above before pushing (including macOS `xcodebuild` for `apps/ios/` changes when available).
3. Stage explicit paths (`git add <paths>`, never `git add -A`), write Conventional Commit messages, open a pull request, and wait for CI checks to pass before maintainer review and merge.

## Repo Map & Deeper Docs

| Path | Owns | Read when working here |
|---|---|---|
| `apps/api` | Rust `aarch64-musl` `:9090` agent, `boot-stub` APK | `docs/persistence-and-safety.md`, `docs/modem-and-network.md`, `docs/multi-wan-architecture.md` |
| `apps/web` | `bun` / React 19 / Tailwind v4 / `shadcn/ui` console | `DESIGN.md`, `PRODUCT.md`, `.agents/skills/verify/SKILL.md` |
| `apps/ios` | Swift 6 / SwiftUI companion app & IPA | `docs/ios-architecture.md`, `.agents/skills/verify/features/ios-companion.md` |
| `apps/lcd` | `240x320` on-device Android LCD UI | `docs/lcd-ui.md` |
| `apps/cli` | Host Rust CLI (`linklan`) & optional thin `mcp` | `docs/cli.md`, `apps/cli/SKILL.md` |
| `tools/sim-la7` | Virtual LA7-5G simulator (`rild`, `euicc`/`smdp`, `sysfs`, OTA) | `docs/cicd-and-testing.md` |
| `contracts` | `openapi.json` (`135` paths / `173` ops), REST & `SseEvent` fixtures, OEM init graph | `docs/architecture.md`, `docs/oem-parity-audit.md` |
| `formal` | 8 TLA+ models (10 positive + 10 buggy configs) | `.agents/skills/formal-verify/SKILL.md` |
| `docs` | Hardware, modem/net, safety, Multi-WAN, iOS, LCD, CLI, OTLP, CI | `docs/README.md` |
