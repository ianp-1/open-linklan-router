# Web Settings Verification

Verifies all 8 `Settings` views across `Device` (`/settings/{general,battery,hardware}`), `Access` (`/settings/security`), and `System` (`/settings/{updates,cleanup,tools,logs}`), `AlertDialog` confirmations, Bearer pairing QR, and legacy redirects.

## Sub-features

- `settings-device-general` (`/settings/general`): device identity, `LED Stealth`, guarded `Modem Reset` / `Reboot Router`.
- `settings-device-battery` (`/settings/battery`): Smart Charging switch, `60..100` step `5` slider, `charge_full_design_anomaly` guard, top 3 thermal zones + `All Thermal Sensors` disclosure (`data-testid="thermal-zone-row"`).
- `settings-device-hardware` (`/settings/hardware`): `240x320` LCD controls (`otp_overlay_enabled`, `stealth`, collapsed `Display Brightness & Timeout` -> `#lcd-brightness`, `#lcd-timeout`) + interactive LA7-5G button remap diagram (presets, `POST /api/controls/simulate`, non-remappable `4.0s Hardware Power Off` badge, `Gesture Timing & Hardware Diagnostics` disclosure).
- `settings-access-security` (`/settings/security`): admin password, active tokens, iOS 27 Bearer pairing QR (`POST /api/auth/tokens` + `uqr`).
- `settings-system-updates` (`/settings/updates`): auto-check OTA card, live install/trial progress bar, `boot_stub_update_required` guard.
- `settings-system-cleanup` (`/settings/cleanup`): Tier 1/2 PSS debloat presets with `AlertDialog` guards on Tier 2 / BLE / `cn.kte.mifi`.
- `settings-system-tools` (`/settings/tools`): network diagnostics + `NetPlaneInspectorCard` (`Inspect Routing & DNS Plane` collapsed by default unless DNS mismatch or captive bypass active).
- `settings-system-logs` (`/settings/logs`): `/api/health`, `/api/diagnostics/bundle` Refresh/Copy/Export, panic/rollback status, optional OpenTelemetry OTLP config (`/api/settings/observability`, disabled by default).

## How to get to it (user POV)

- Click `Settings` in the sidebar or use `Ctrl+K` / `Cmd+K` Command Palette; switch panes via the desktop `240px` vertical menu (`Device`/`Access`/`System`) or mobile sub-section list.

## Driving it with Playwright (`verify-web-e2e.mjs`)

- Traverse all 8 `/settings/*` routes at `1280x800` & `390x844` (light/dark): assert slider `min=60 max=100 step=5`, expand `All Thermal Sensors` and `Display Brightness & Timeout` before inspecting inner controls, confirm `Inspect Routing & DNS Plane` starts collapsed, open & cancel at least one destructive `AlertDialog`, and confirm zero console/page/HTTP/CDN errors.
- Confirm legacy `/settings/{debloat,controls,diagnostics,scheduler}` redirect to `/settings/{cleanup,hardware,logs}` and `/services/automation`.

## Gotchas

- Nightly Maintenance Reboot moved to `/services/automation`; `verify:ui` only smokes `/` (use `verify:e2e -- --demo --no-build` for interactive Settings mutations).
- Triggering `Reboot Router` switches `FreshnessBanner` to `Restarting` until `/api/health` recovers.
