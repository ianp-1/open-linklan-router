# Security Policy

## Reporting a Vulnerability

Please do **not** report security vulnerabilities through public GitHub issues, pull requests, or discussions.

Report vulnerabilities privately using GitHub Security Advisories:

- <https://github.com/ianp-1/open-linklan-router/security/advisories/new>

Include as much of the following as you can so maintainers can triage quickly:

- Affected component (`apps/api`, `apps/web`, `apps/ios`, `apps/lcd`, `apps/cli`, or build/release tooling) and version
- Reproduction steps or proof of concept (against `tools/sim-la7` whenever possible)
- Impact assessment (auth bypass, CSRF, privilege escalation, secret leakage, partition/modem safety, etc.)
- Any suggested fix or mitigation

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `1.x` (latest release on `main`) | Yes |
| `< 1.0` | No |

## Response Expectations

Maintainers aim to:

- Acknowledge new reports within **5 business days**.
- Share an initial triage assessment or request more detail within **10 business days**.
- Coordinate fixes and disclosure timing privately before publishing a patch release and advisory.

## Scope & Hardware Safety Boundaries

- Never unlock bootloaders, write flash/calibration partitions (`nvram`, `nvdata`, `nvcfg`, `protect1`/`2`, `proinfo`, `boot_*`, `vendor_boot_*`, `vbmeta*`, `super`, `preloader_*`, `seccfg`, `otp`), invoke `ktecmdexec -wifipa=`, or mutate live eSIM profiles when testing potential issues.
- Use `tools/sim-la7` for reproducing eSIM, OTA, RIL, and modem-related bugs.
- Do not include real subscriber PII (IMEI, IMSI, ICCID, EID, phone numbers, SMS bodies, or credentials) in vulnerability reports.
- Note on APK signing: `apps/api/boot-stub` and `apps/lcd` are signed with the publicly known AOSP `platform` test key so Android grants `android.uid.system` on locked-bootloader LA7-5G firmware. This is an explicit hardware compatibility requirement rather than a leaked project signing key.
