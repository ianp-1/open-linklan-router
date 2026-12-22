---
name: verify
description: "Drive and verify open-linklan user surfaces end-to-end: apps/web via headless Playwright (1280x800 & 390x844, light/dark, zero console/HTTP/CDN errors) and apps/ios via Xcode Simulator tests on macOS. Use when verifying UI changes or reproducing UI bugs."
---

# Verify `open-linklan` UI Surfaces

Read [features/README.md](features/README.md) first, then follow the matching feature recipe.

## Doctor (Preflight)

- **Web:** `bun run --cwd apps/web verify:doctor` (requires `ok: true`, `packageJson`, `viteBin`, `playwrightCore`, non-null `chromiumPath`).
- **iOS (macOS host with Xcode):**
  - `xcodebuild -version && xcrun simctl list devices available`

## Launch & Drive Commands

```sh
# 1. Default full-stack simulator gate (Linux/WSL2: API + Web + LCD + netns)
bash tools/sim-la7/verify-all.sh [--skip-web-build --out <out_dir>]

# 2. Web Console (apps/web) — builds dist unless --no-build
bun run --cwd apps/web verify:ui                                    # fast 1280x800 & 390x844 light/dark smoke
bun run --cwd apps/web verify:e2e -- --demo --no-build              # full functional + visual suite (vite preview)
node .agents/skills/verify/scripts/verify-web-e2e.mjs --url http://127.0.0.1:9090 --control-url http://127.0.0.1:<ctrl_port> --data-dir <data_dir> --out <out_dir>

# 3. On-Device LCD (apps/lcd)
bash apps/lcd/scripts/test-jvm.sh                                   # offline 240x320 PNG goldens + zxing QR
bash apps/lcd/scripts/test-live-sim.sh --url http://127.0.0.1:9090 --control-url http://127.0.0.1:<ctrl_port> --data-dir <data_dir> --out <out_dir>

# 4. Live HIL (scripts/hil-tailscale.mjs — opt-in router ADB host)
bun run --cwd apps/web verify:hil -- --dry-run                      # zero-hardware ban-list + 27 curated GET schema check
node scripts/hil-tailscale.mjs [--url http://<router-host>:9090] [--read-only] [--skip-web] [--suite preflight,security,readonly,sse,mutate,web,drift]
node scripts/hil-tailscale.mjs --mode usb-full [--skip-interactive] [--with-tier3]  # refuses Stage 5 uninstall on host:port serials unless --allow-remote-uninstall
```

- **Ready condition (Web):** `GET /` returns `200` with `<div id="root">` and Chromium renders `#root *`. Prefer ARIA roles, accessible names, and `data-testid`/`accessibilityIdentifier` handles over CSS paths or coordinates.
- **HIL ephemeral auth:** Backs up `<data-dir>/state/tokens.json`, registers only the SHA-256 hash of a short-lived `llk_hil_*` token, and restores/removes it in `finally` and on exit.
- **iOS (macOS host):**
  1. Run `python3 apps/ios/scripts/gen_xcodeproj.py --check`.
  2. Pick an available iOS Simulator UDID (`xcrun simctl list devices available`) and execute `bash apps/ios/scripts/verify-ios-sim.sh --udid <SIMULATOR_UDID> [--sim-url http://127.0.0.1:<port>]`, or run `xcodebuild test -project apps/ios/OpenLinklan.xcodeproj -scheme OpenLinklan -destination 'platform=iOS Simulator,id=<SIMULATOR_UDID>' -parallel-testing-enabled NO CODE_SIGNING_ALLOWED=NO`.
  3. Capture light/dark PNGs via `xcrun simctl ui <SIMULATOR_UDID> appearance light|dark` + `xcrun simctl io <SIMULATOR_UDID> screenshot`. Never drive the same Simulator UDID concurrently.

## Evidence & Cleanup

Default script output goes to a gitignored directory (such as `.audit/verify/` or any `--out <dir>` path):
- **Full-Stack:** `<out>/summary.json` (`"ok": true`), `web-e2e/`, `lcd-live/`, `netns/netns.json`.
- **Web:** `<out>/report.json` + `{desktop,mobile}-{light,dark}.png`.
- **HIL:** `<out>/report.json` (redacted, with zero-drift diff) + `screenshots/`.
- **iOS:** `<out>/` (`xcresult` summary + light/dark PNGs).

**Proof gates:**
1. Drive the real user path (no store-setter shortcuts).
2. Fail on any `console.error`, `pageerror`, `requestfailed`, HTTP `>= 400`, horizontal overflow (`scrollWidth > innerWidth + 1`), or non-origin HTTP(S) request.
3. Visually inspect every captured PNG before reporting pass.
4. Report unreachable surfaces as skipped with exact unmet precondition; never extrapolate pass.

**Cleanup:** `verify-web-e2e.mjs` kills only its own spawned `vite preview` PID (`SIGTERM` -> `SIGKILL` after 2s) in `finally`. Never run `pkill`/`taskkill /IM node.exe`. For iOS, shut down only the Simulator started for the run and remove temporary scratch directories.
