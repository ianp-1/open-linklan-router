# Host CLI (`linklan`)

Cross-platform host CLI (`apps/cli`, package `linklan-cli`, zero Unix-only deps) operating an `open-linklan` LA7-5G (`:9090`) or local `tools/sim-la7`. Shares wire types/redaction with `crates/linklan-types` and embeds an offline OpenAPI index from `contracts/openapi.json` (`135` paths / `173` operations; run `linklan api --list` for the current catalog).

## 1. Install & Completions

- **Prebuilt releases:** Download `linklan-<tag>-{x86_64-unknown-linux-musl,aarch64-unknown-linux-musl,aarch64-apple-darwin}.tar.gz` or `x86_64-pc-windows-msvc.zip` + `.sha256` from [GitHub Releases](https://github.com/ianp-1/open-linklan-router/releases), verify with `sha256sum -c`, and install to `~/.local/bin/linklan`.
- **Source:** `cargo build --release -p linklan-cli` or `cargo install --path apps/cli`.
- **Completions:** `linklan completion {bash|zsh|fish|powershell}`.

## 2. Multi-Transport Profiles & Host Allowlist

One `llk_...` Bearer token works across all transports on the same router; profiles in `~/.config/linklan/config.toml` store one credential plus an ordered transport list:
- `usb`: `http://192.168.42.1:9090` (USB-C RNDIS)
- `wifi`: `http://192.168.43.1:9090` (SoftAP `ap0`)
- `tailscale`: configurable MagicDNS / `100.64.x.y:9090` / HTTPS
- `sim`: `http://127.0.0.1:<port>` (reads `LINKLAN_URL` or `.linklan-sim.json`; isolated from hardware profiles)

- **Racing & precedence:** `auto` races LAN (`usb`/`wifi`, `300 ms` budget) before falling back to `tailscale` (`1.5 s`), caching the winner for `60 s`. Resolution order: `--url`/`LINKLAN_URL` > `-p`/`LINKLAN_PROFILE` > active default profile (`linklan profile {list,use,add,rm,discover}`).
- **`421 Misdirected Request`:** `apps/api` allows `localhost`/`127.0.0.1`/`::1`, `192.168.42..=49.1`, `100.64.0.0/10`, `fd7a:115c:a1e0::/48`, `*.ts.net`, and `config.tailscale_magic_dns_suffix`. For custom Headscale suffixes, configure `tailscale_magic_dns_suffix` in `config.toml`, use `100.64.x.y:9090`, or start `apps/api --allow-lan-hosts`.

## 3. Auth, Scopes & Secret Hygiene

`linklan` sends `Authorization: Bearer llk_...` on all REST/SSE calls (avoiding browser cookie CSRF):
- `linklan pair`: ingests `openlinklan://pair?token=llk_...` or raw `llk_...` via TTY prompt or `--token-stdin` (never argv), verifies `GET /api/health`, stores locally.
- `linklan login`: prompts (or `--password-stdin`), calls `POST /api/auth/login`, uses the transient cookie with `Origin: <base_url>` to mint a Bearer token (`--expires-days`, `--scope read_only|admin`), logs out the cookie session, and stores **only** the `llk_...` token.
- `linklan auth setup`: wraps `POST /api/auth/setup` and mints an initial token.
- **Scopes:** `admin` (default) vs `read_only` (server-enforced `GET`/`HEAD` only; `403` on mutations and token endpoints).
- **Token lifecycle:** `linklan auth tokens {list,create,revoke <id>}` and `linklan auth logout`. Revocation deletes from `state/tokens.json` and invalidates the server cache immediately.
- **Hygiene:** Stored in `0600` credentials file (or `LINKLAN_TOKEN`/`LINKLAN_TOKEN_FILE` without disk writes). Logs strip `Authorization`/`Cookie`/`Set-Cookie` and mask `llk_*`. Output masks `eid`, `iccid`, `passphrase`, and SMS bodies unless `--reveal` is passed. TLS bypass (`danger_accept_invalid_certs`) is forbidden.

## 4. Output Modes, Exit Codes & `linklan api`

Run `linklan --help` for porcelain command groups (`status`, `watch`, `otp`, `sms`, `modem`, `esim`, `clients`, `wifi`, `wan`, `vpn`, `net`, `power`, `controls`, `plugins`, `ota`, `diag`, `system`, `auth`, `profile`, `api`, `completion`, `mcp`).

- **Output:** TTY tables (`NO_COLOR`-compliant), `--json` (raw OpenAPI JSON / NDJSON for `watch`), `--plain` (headerless TSV/`k=v`), `--fields a,b.c`, `-q/--quiet`, `--reveal`.
- **Exit codes:** `0` ok, `1` unexpected/`5xx`, `2` usage/`400`/`422`, `3` auth `401`/`403`, `4` unreachable/timeout/`421`, `5` conflict `409`, `6` refused by safety guard, `130` `SIGINT`.
- **Raw escape hatch (`linklan api`):** Reaches every OpenAPI operation (`--list`, `--tag`, `--describe`, `-f k=v`, `-F k=json`, `--input`, `-Q k=v`, `-H k:v`, `--idempotency-key`, `--sse`). Auto-injects UUIDv4 idempotency headers: `X-Idempotency-Key` on `POST /api/sms`; `Idempotency-Key` on `POST /api/esim/download`, `DELETE /api/esim/profiles/{iccid}`, and `POST /api/ota/apply`. Never auto-retries non-GET mutations.

## 5. Bounded SSE (`watch`/`otp`), Safety Guards & `linklan mcp`

- **`watch` & `otp`:** `watch` supports `Last-Event-ID`, `: ping` / `: lagged`, 15s watchdog, `--type`, `--once`, `--limit N`, `--timeout`. Always bound automated watches so the router returns to `0%` idle polling on socket close. `otp [--wait 60s]` extracts the latest OTP or disconnects immediately on `SseEvent::SmsReceived`.
- **Safety guards:** `--dry-run` previews target, method/path, redacted payload, and lockout warning. Destructive/lockout mutations (`vpn tailscale down`, `wifi set`, `wan eth role quiet_ap`, `clients block`, `modem {airplane,reset,sim-slot,bands,cell-lock,at,ussd}`, `esim {enable,disable,download,delete}`, `system {reboot,debloat}`, `ota {apply,rollback}`, `sms {send,delete}`, `plugins {install,rm}`) require TTY confirmation or `--yes` (failing with exit `6` in non-interactive shells). Always test eSIM/OTA against `--profile sim`.
- **Thin MCP (`linklan mcp [--profile <name>] [--allow-writes]`):** Stdio JSON-RPC 2.0 (diagnostics on stderr, zero idle SSE). Default read-only (10 tools: `router_status`, `modem_info`, `esim_list`, `sms_list`, `sms_wait_otp`, `clients_list`, `wan_status`, `vpn_status`, `power_thermals`, `diagnostics_snapshot`); `--allow-writes` adds 4 reversible tools (`power_set_charging`, `wan_set_policy`, `plugin_control`, `dns_or_lcd_update`). Raw AT, eSIM mutations, SMS send/delete, reboot, OTA, plugin install/rm, `tailscale down`, debloat, SoftAP edits, and token management are permanently excluded from MCP. Pair read-only MCP with a `read_only` Bearer token.
