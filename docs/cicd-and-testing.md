# CI/CD, OTA Signing & Testing

## 1. CI DAG & Workflow Split

PR checks run non-destructively (`.ci/run-ci.sh`); `main`/tag builds publish signed OTA and optional ad-hoc AltStore artifacts.

| Workflow | Trigger / Schedule | Runner | Scope & Gates |
| :--- | :--- | :--- | :--- |
| `.github/workflows/ci.yml` | PRs, `push` to `main`, manual | `ubuntu-latest` (or optional self-hosted Linux runner) | Scoped `.ci/run-ci.sh`: `repo-guard --ci`, `hil-tailscale --dry-run` (+ `usb-full` remote-ADB guard), `verify-rc-debloat.py` + `--self-test`, `validate-contracts.mjs` + `oasdiff`, `web` (`<= 512 KiB` gz, 0 external URLs/fonts/maps), `api` (`clippy`/`test`/`cargo-deny`, `aarch64-musl` `<= 8 MiB` release / `<= 10 MiB` PR `release-ci`, `qemu` smoke), `boot-stub` & `apps/lcd` (`<= 512 KiB`, AOSP cert SHA-256 `C8:A2:E9:BC:...19:2A:B8`, JVM `240x320` PNG + `zxing`), TLA+ TLC (8 models: 10 positive + 10 `*_Buggy.cfg`), single `soak-probe.py` pass (`SOAK_DURATION_SECS=0`). |
| `.github/workflows/ios-sim.yml` | Path-filtered PRs/`main`, `0 9 * * *` UTC, manual | `macos-latest` (or optional self-hosted Apple Silicon runner) | `gen_xcodeproj.py --check`, `xcodebuild test ... -parallel-testing-enabled NO CODE_SIGNING_ALLOWED=NO` against an available iOS Simulator. |

- **Contract `oasdiff` policy:** Downgrade additive `response-optional-property-added`, `response-body-one-of-added` (`SseEvent`), and `response-property-enum-value-added` to `info` (clients enforce unknown-variant fallbacks); removals, required additions, and type changes fail.
- **Offline CI/test isolation:** External OpenTelemetry (OTLP/HTTP) export is disabled by default (`enabled: false`, empty endpoint). `--mock`, `SIM_LA7_STATE_FILE`, and `LINKLAN_OTLP_ENDPOINT=off` enforce strict offline isolation ([observability.md](observability.md)).
- **Optional self-hosted runners:** Maintainers who want to run the full local ceiling suite (`bash tools/sim-la7/verify-ceiling.sh --tier all`, `CI_REQUIRE_CEILING=1`, `scripts/soak-sim-la7.sh --duration 600`) can attach private Linux (KVM/`NET_ADMIN`) or macOS runners via repository variables; untrusted fork PRs run on GitHub-hosted runners only.

## 2. Signed A/B OTA Pipeline (`apps/api/src/updater/` + `start.sh`)

- **Manifest-level Ed25519 signing:** Sign canonical `manifest.v1.json` bytes as detached `manifest.v1.json.sig` (never raw binary alone). Fields: `schema: 1`, `channel`, `version`, `build_seq`, `min_compatible_version`, `min_boot_stub_version`, `binary_sha256`, `binary_size`, `download_url`, `key_id`.
- **Verification rules:** Verify signature against embedded trusted `key_id` public keyset (supporting key rotation + separate `beta`/`stable` keys), match `channel`, enforce monotonic `build_seq > current_build_seq`, require `boot_stub_version >= min_boot_stub_version`, stream to temp file, verify `binary_size` + `binary_sha256` + `fsync` before atomic slot flip.
- **User-managed OTA:** Public builds ship with no default `ota_base_url` or embedded Ed25519 public key. Users who want signed A/B OTA self-host their manifests/binaries over HTTPS, configure `ota_base_url` in `config.toml` (or `--ota-url`), and pass their own public key via `--ota-pubkey`. If `min_boot_stub_version` bumps, OTA blocks auto-install and prompts for `deploy.sh` / ADB update.

## 3. Virtual LA7-5G Simulator (`tools/sim-la7/`) & Ceiling Suite

"Capture Once, Replay Forever": unmodified `apps/api`, `start.sh`, `apps/web`, `apps/lcd`, and `apps/ios` run against `tools/sim-la7/` (`fake-rild` + `virtual-euicc` + `mock-smdp` `--test-ca` + `fake-sysfs` + `android-shims` + `mock-ota-server` + `tests/wan_e2e.rs`).

`bash tools/sim-la7/verify-ceiling.sh --tier all` exercises up to the MediaTek silicon boundary (writing `feature-matrix.json` under the configured output directory, default `.audit/verify/ceiling/`):

| Tier | Script | Proves |
| :--- | :--- | :--- |
| **`netns`** | `tools/sim-la7/verify-netns.sh` | Real `ip netns` (`ap0`, `rndis0`, `ccmni1`, `wlan0`, `tailscale0`), `iptables-legacy`/`ip6tables-legacy` (`-t nat` fails rc `3`), UDP+TCP DoH `:53` NAT, IPv6 leak drop + negative control, `pref 5240` `RTM_NEWRULE` self-heal, WAN failover. |
| **`aarch64`** | `tools/sim-la7/verify-aarch64.sh` | Static `aarch64-musl` (`<= 10 MiB`, 0 `NEEDED`), `run-e2e.sh` via `qemu-aarch64` `binfmt_misc` (A/B OTA rollback & zero-diff `uninstall.sh`), soak (`VmRSS <= 24 MiB`, FD drift `<= 2`). |
| **`kernel414`** | `build-kernel-414.sh` + `verify-kernel-414.sh` | Cached real Linux `4.14.186` `arm64` kernel in QEMU (`# CONFIG_IP6_NF_NAT is not set`, `# CONFIG_NF_TABLES is not set`), real `ip6tables-legacy -t nat` failure, SSE, SGP.22 eSIM, DoH, ARM64 `VmRSS <= 24 MiB`. |
| **`avd`** | `tools/sim-la7/verify-avd.sh` | Headless Android 11 API 30 (`240x320`, `120 dpi`, `Permissive`), `boot-stub.apk` + `open-linklan-lcd.apk` (`userId=1000`), `SurfaceFlinger` PNGs, LCD PSS `<= 48 MiB`, agent `VmRSS <= 24 MiB`, `mksh` OTA rollback. |
| **`coverage`** | `tools/sim-la7/verify-coverage.sh` | `LINKLAN_COVERAGE_LOG` (`apps/api/src/coverage.rs`) asserting 100% OpenAPI ops (minus `contracts/coverage-allowlist.json`), all `SseEvent` variants, auth/redaction, and negative control failure on dropped op/event. |
| **`audit`** | `scripts/audit-dead-code.mjs` + `repo-guard.py` + `validate-contracts.mjs` | 1:1 Axum<->OpenAPI & Swift/Web route parity, zero unapproved non-test Rust `#[allow(dead_code|unused*)]`, LCD/boot-stub Java refs, coverage allowlist schema. |

**Irreducible physical-HIL boundary:** MT6877 modem DSP/band/cell locks, physical eUICC `AT+CGLA` max chunk sizes & live carrier SM-DP+ TLS, MT6635 SCC/DBDC firmware, `mt6360` PMIC `<100%` Smart Charging cutoff, `musb-hdrc` USB-C DRP/PD/`eth0`/`rndis0` throughput, and vendor ROM traps (`kted`/`ktecmdexec`, physical `mtk-kpd`).

## 4. Minimal-HIL Policy (`scripts/hil-tailscale.mjs`) & Open HIL Gates

Routine development runs 100% off-device against `tools/sim-la7/`. Run physical HIL **only** for: (1) new hardware-boundary code (`boot-stub/`, `start.sh`, `uninstall.sh`, unrecorded AT, PMIC sysfs, `4.14.186` `ip6tables`/`netd`), or (2) major/minor `stable` release sign-off.

- **Non-destructive Tailscale/remote HIL (`node scripts/hil-tailscale.mjs --url http://<router-host>:9090 --serial <host>:5555`):** Mints an ephemeral SHA-256-hashed `llk_hil_*` bearer token (backing up/restoring `state/tokens.json` in `finally`), runs 7 suites (`preflight`, `security`, `readonly` validating 27 curated GET schemas + redaction, `sse` FD/RSS leak check, `mutate` reversible round-trips, `web` 16-route Playwright matrix, `drift` zero-drift PID/rule/sysfs/config-SHA check), and writes a redacted `report.json`. Flags: `--dry-run`, `--read-only`, `--skip-web`, `--suite <list>`, `--mode usb-full`.
- **Staged USB HIL (`--mode usb-full`):** Pre-flight (`LA7-5G` + `adb` in `persist.sys.usb.config`), baseline snapshot, deploy + health/PSS check, live A/B failing-slot rollback drill (`<= 60s`), and Stage 5 `./uninstall.sh` zero-diff round-trip (**auto-refused on `host:port` TCP/Tailscale serials unless `--allow-remote-uninstall`**).
- **Automated HIL ban list (tested in CI `--dry-run`):** Never automate `ktecmdexec -wifipa=`, `AT+CFUN=1,1`, factory reset (`112`), `usb_mode=1` (`HOST`), or destructive eSIM/band writes.
- **Additional verification gates:** `proptest` on untrusted parsers (SGP.22 BER-TLV, SM-DP+ JSON/BPP, AT/UCS-2/URC, LPA QR, SSE/sysfs); nightly scoped `cargo-mutants` on `auth/CSRF`, `updater/`, AT denylist, and SGP.22 `cancelSession`; `config.toml` forward/rollback migration tests; Playwright verifies direct single-tab `EventSource` SSE.

### Open Pre-Release Physical HIL Gates (HIL-1 Complete)
1. Direct Boot `/data/app/` `boot-stub` (`LOCKED_BOOT_COMPLETED` + `SMS_RECEIVED` + SoftAP `TetheringManager`).
2. End-to-end `start.sh` (`kted`/`ktecmdexec` `/data/skte`, double-fork, `CLOCK_BOOTTIME`) & `./uninstall.sh` zero-diff baseline restore.
3. Smart Charging cutoff at `<100%` SOC (`enable_sc=1`, `sc_tuisoc=80`).
4. Live modem/SM-DP+ AT edges (`AT+CGLA` max chunk size, dynamic `atci.sim`, `AT+EPBSEH=`, `AT+EMMCHLCK=1,...`, `AT+COPS=?`, live carrier SM-DP+).
5. Physical `mtk-kpd` side-button `24`/`25` `CUSTOM_KEY_PRESS` reception in `apps/lcd` (`adb input keyevent` bypasses `PhoneWindowManager`).
6. Tier 3 debloat HIL (`media.module` FUSE, `systemui`, `ctl.stop zygote_secondary`, `mediatek.ims`, `com.android.se`).
7. Live `tailscaled` + `netd` + `tether_offload_disabled=1` dual-stack IPv6 leak test.
8. Cross-band DBDC (`2.4 GHz` STA + `5 GHz` AP), HIL-2 (`eth0` USB-C Ethernet dongle/PD hub + LAN Out), and HIL-3 (upstream travel-router USB `rndis0` + Quiet AP + live zero-data eSIM over Wi-Fi WAN).
