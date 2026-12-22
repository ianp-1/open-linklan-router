# Contributing to open-linklan

Thank you for your interest in contributing to `open-linklan`! You do not need physical LA7-5G hardware to contribute; the deterministic simulator (`tools/sim-la7`) runs the unmodified Rust agent, Web Console, CLI, and LCD app locally on Linux or WSL2.

## Getting Started

1. Fork the repository on GitHub and clone your fork.
2. Enable the repository git hooks once after cloning:

   ```sh
   git config core.hooksPath .githooks
   ```

3. Create a topic branch from `main` (do not commit directly to `main`):

   ```sh
   git switch -c feat/my-change
   ```

4. Start the local simulated stack (requires Linux or Ubuntu WSL2):

   ```sh
   just dev
   # or: bash scripts/dev-stack.sh
   ```

## Verification

Run the cheapest relevant scope for the area you change before opening a pull request. The `api`, `lcd`, `sim`, and `formal` scopes require Linux or Ubuntu WSL2 (Unix domain sockets and POSIX tooling).

| Scope | Command |
| :--- | :--- |
| Guardrails & contracts | `just guard` (or `python3 .ci/repo-guard.py && node contracts/scripts/validate-contracts.mjs`) |
| Rust workspace | `just api` (or `cargo fmt --all -- --check && cargo clippy --workspace -- -D warnings && cargo test --workspace`) |
| Host CLI | `bash .ci/run-ci.sh --scope cli` |
| Web Console | `just web` (uses `bun`, never `npm`/`yarn`) |
| On-device LCD | `bash apps/lcd/build.sh && bash apps/lcd/scripts/test-jvm.sh` |
| Full-stack simulator | `just sim` (or `bash tools/sim-la7/verify-all.sh`) |
| iOS companion (macOS) | `python3 apps/ios/scripts/gen_xcodeproj.py --check && xcodebuild test -project apps/ios/OpenLinklan.xcodeproj -scheme OpenLinklan -destination 'platform=iOS Simulator,name=<Simulator Name>' CODE_SIGNING_ALLOWED=NO` |
| Formal models | `bash .ci/run-ci.sh --scope formal` |

## Pull Requests & Commit Messages

- Use [Conventional Commits](https://www.conventionalcommits.org/) for commit messages and PR titles (for example, `feat(web): add signal history tooltip` or `fix(api): guard empty OTLP endpoint`).
- Keep pull requests focused and concise.
- Wait for required CI checks to pass before requesting review or merging.

## Generated Files & Tooling

Do **not** hand-edit generated files:

- `apps/web/src/api/schema.d.ts` — regenerate with `bun run --cwd apps/web gen:api`
- `apps/ios/OpenLinklan.xcodeproj/` — regenerate with `python3 apps/ios/scripts/gen_xcodeproj.py`
- Use `bun` (not `npm` or `yarn`) for `apps/web`.
- Keep all web, LCD, and iOS clients strictly offline-first with zero external CDN requests or remote fonts.

## Hard Safety Boundaries (LA7-5G)

- **Strict `/data`-only design:** Never unlock the bootloader, write flash or calibration partitions (`nvram`, `nvdata`, `nvcfg`, `protect1`/`2`, `proinfo`, `boot_*`, `vendor_boot_*`, `vbmeta*`, `super`, `preloader_*`, `seccfg`, `otp`), run `ktecmdexec -wifipa=`, invoke `kted`'s `allowModifyRoPro`, or modify `persist.sys.usb.config`.
- Keep all runtime state under `/data/local/linklan-agent/`.
- Never test destructive eSIM mutations on live hardware; use `tools/sim-la7`.

## Secrets, PII, and Licensing

- Never commit private keys, certificates with private keys, tokens, credentials, or real subscriber/hardware PII (IMEI, serial number, EID, ICCID, real MAC addresses, cell IDs, phone numbers, or SMS bodies). Use synthetic placeholders and RFC 5737 / RFC 3849 documentation IP ranges in tests and fixtures.
- Do not commit proprietary OEM binaries, APKs, `.so` libraries, or raw firmware dumps. Keep reverse-engineering reference notes strictly clean-room.
- By contributing, you agree that your contributions will be licensed under the project's [MIT License](LICENSE).

## Reporting Security Issues

Do not open public issues for security vulnerabilities. Follow [SECURITY.md](SECURITY.md) instead.
