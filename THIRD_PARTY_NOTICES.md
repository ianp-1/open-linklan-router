# Third-Party Notices

`open-linklan` is licensed under the [MIT License](LICENSE). This file summarizes key third-party dependencies, build tools, signing keys, and public certificate authorities referenced or bundled by the repository.

## Rust Dependencies

All Rust crates in `Cargo.lock` are fetched from `crates.io` and verified in CI via `cargo-deny` using the permissive license allowlist (`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Unicode-3.0`, `CDLA-Permissive-2.0`, `Zlib`). Key runtime crates include:

- `axum`, `hyper`, `hyper-util`, `tokio`, `tokio-rustls`, `tower-service` (`MIT`)
- `rustls`, `rustls-pki-types` (`Apache-2.0 OR ISC OR MIT`)
- `ring` (`Apache-2.0 AND ISC`)
- `webpki-roots` (`CDLA-Permissive-2.0`)
- `reqwest`, `serde`, `serde_json`, `thiserror`, `clap`, `tracing`, `tracing-subscriber`, `toml`, `flate2`, `base64`, `hex`, `rand`, `argon2`, `hickory-proto`, `hickory-resolver`, `time` (`MIT` / `Apache-2.0` / `BSD-3-Clause` / `Zlib`)

## Web Console Dependencies (`apps/web`)

### Key Runtime Dependencies

- `react`, `react-dom` (`MIT`)
- `@tanstack/react-query` (`MIT`)
- `radix-ui` (`MIT`)
- `clsx`, `tailwind-merge`, `tw-animate-css` (`MIT`)
- `uqr` (`MIT`)
- `lucide-react` (`ISC`)
- `wouter` (`Unlicense`)

### Notable Build-Only Dev Dependencies

The following packages are used only at build/test time and are **not** bundled into the production Web Console output:

- `lightningcss` (transitive dependency of `@tailwindcss/node` / Tailwind CSS v4) — `MPL-2.0`
- `caniuse-lite` (transitive browser compatibility data) — `CC-BY-4.0`
- `argparse` — `Python-2.0`
- `graceful-fs` — `BlueOak-1.0.0`
- `playwright-core`, `typescript` — `Apache-2.0`
- `terser` — `BSD-2-Clause`
- `@biomejs/biome` — `MIT OR Apache-2.0`

## Android Platform Test Key (Fetched at Build Time)

`scripts/build-android-apk.sh` does **not** commit any signing keys to this repository. At build time it fetches the public AOSP `platform` test keypair (`platform.x509.pem` and `platform.pk8`) from `aosp-mirror/platform_build` (`target/product/security/`, Android Open Source Project, licensed under `Apache-2.0`) and verifies the certificate DER SHA-256 fingerprint:

`C8:A2:E9:BC:CF:59:7C:2F:B6:DC:66:BE:E2:93:FC:13:F2:FC:47:EC:77:BC:6B:2B:0D:52:C1:1F:51:19:2A:B8`

Because this test key is publicly known, APKs signed with it grant `android.uid.system` only on devices configured to trust the AOSP test platform key (such as the LA7-5G stock firmware).

## Public GSMA / eSIM CI Root Certificates (`apps/api/certs/`)

Five public X.509 Certificate Issuer (CI) root certificates (no private keys) are bundled in `apps/api/certs/` and mirrored as base64 in `apps/ios/Core/Networking/SmdpClient.swift` for GSMA SGP.22 SM-DP+ TLS verification. See [`apps/api/certs/README.md`](apps/api/certs/README.md) for SHA-256 fingerprints, subjects, and expiration dates.

Important notices:

- `entrust-esim-ca.der`: carries the subject OU `See www.entrust.net/legal-terms, OU=(c) 2016 Entrust, Inc. - for authorized use only`. Operators and downstream redistributors should review Entrust's legal terms before redistributing builds containing this certificate; custom roots can alternatively be loaded at runtime from `<data_dir>/certs/*.der`.
- `gd-subman-v4-2-ci.der`: Giesecke and Devrient `SubMan V4.2 CI Google Pixel` root certificate; expires **May 10, 2027 GMT** and should be reviewed or retired before expiration.
