---
name: linklan-cli
description: "Operate an open-linklan LA7-5G router or local sim-la7 simulator via the host linklan CLI using token-efficient --json/--fields queries, bounded SSE watches, travel OTP retrieval, offline linklan api discovery, and strict safety gates before destructive or radio-severing mutations."
---

# `linklan` CLI Agent Skill

Operate an `open-linklan` LA7-5G (`:9090`) or local `tools/sim-la7` via `linklan` (`apps/cli`). Prefer read-only, bounded, machine-readable commands; never hang on interactive prompts.

## 1. Non-Interactive & Token-Efficient Queries

- Always pass `--json` for programmatic parsing and `--fields a,b.c` to shrink large payloads (`status --full`, `diag`, `sms list`) by 80–90%:
  ```bash
  linklan status --json --fields signal_quality,rsrp,sinr,active_wan,battery_pct
  linklan modem info --json --fields sim_slot.slot,sim_slot.active_slot_label,cell_lock.locked
  linklan wan status --json --fields active_wan,mode,priority,failover_active
  ```
- Use `--plain` or `-q/--quiet` for single-value checks.
- **Exit codes:** `0` ok, `1` server/5xx, `2` usage/400/422, `3` auth 401/403, `4` unreachable/timeout/421, `5` 409 conflict, `6` refused by safety guard, `130` `SIGINT`. Never auto-retry non-GET mutations.
- **PII & secret hygiene:** Output masks `eid`, `iccid`, SoftAP `passphrase`, and SMS bodies by default (`--reveal` only when explicitly requested). Never pass `llk_...` tokens or passwords on argv (use `LINKLAN_TOKEN`, `LINKLAN_TOKEN_FILE`, or `--token-stdin`).

## 2. Bounded Live Events (`watch`) & Travel OTP (`otp`)

`EventHub` runs 1 Hz modem/sysfs pollers while any SSE client is connected. **Never** run an unbounded `linklan watch`.

```bash
linklan watch --type telemetry,wan --once --timeout 15s --json
linklan watch --type ota --limit 5 --timeout 60s --json
linklan otp --json                 # recent SMS OTP
linklan otp --wait 60s --json      # brief SSE subscribe, disconnects on match
```

## 3. Target Selection, `sim` First & `linklan api`

- Check targets first: `linklan profile list --json && linklan diag health --json` (override with `-p <profile>`/`LINKLAN_PROFILE` or `--url`/`LINKLAN_URL`).
- **Never test eSIM download/delete or OTA apply/rollback on live hardware** — use `--profile sim` against `tools/sim-la7` (`bash scripts/dev-stack.sh`).
- On `421 Misdirected Request` (exit `4`) with a custom Headscale suffix, switch to the router Tailscale IP (`http://100.64.x.y:9090`) or ask before editing `tailscale_magic_dns_suffix` in `config.toml`.
- Discover long-tail endpoints from the offline OpenAPI index before guessing paths (`linklan api` auto-injects `X-Idempotency-Key` on `POST /api/sms` and `Idempotency-Key` on eSIM download/delete & OTA apply):
  ```bash
  linklan api --list
  linklan api GET /api/diagnostics/net --json
  linklan api PUT /api/power/charging -F enable_sc=true -F sc_tuisoc=80 --dry-run
  ```

## 4. Strict Approval Rules for Mutations

1. **Always preview first with `--dry-run`** to inspect target URL, method/path, redacted body, and lockout warning.
2. **Require explicit user approval before passing `--yes` on ANY destructive, billing, or transport-severing mutation:**
   - **Radio / WAN / lockout:** `modem {airplane,reset,sim-slot,bands,cell-lock,data}`, `esim {enable,disable}`, `wifi set`, `wan eth role` (`quiet_ap`), `vpn tailscale down`, `vpn wg up|down`, `clients block`.
   - **Restart / firmware:** `system reboot`, `ota {apply,rollback}`.
   - **Irreversible / external:** `esim {download,delete}`, `modem {at,ussd}`, `sms {send,delete}`, `system debloat`, `plugins {install,rm}`, `auth tokens {create,revoke}`.
3. Never bypass TLS verification, disable `adbd`, or touch flash/calibration partitions outside `/data/local/linklan-agent/`.
4. Keep `linklan mcp` in default read-only mode (paired with a `read_only`-scoped Bearer token) unless the user explicitly enables `--allow-writes`.
