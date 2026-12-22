# Web Internet (Cellular, Multi-WAN & SMS) Verification

Verifies all five `/internet/:sub?` tabs (`/internet/{esim,radio,wan,sms,at}`) and legacy redirects from `/cellular/*` and `/services/wan`.

## Sub-features

- `internet-cellular-sim` (`/internet/esim`): `Slot 1 · eUICC` default, `Slot 0` switch, profile nickname/enable/disable/delete (`AlertDialog`), `Carrier Sync Receipts (Auto)` disclosure, ES10b download (`Confirmation code`, auto-accepted PPR, `postponed` cancel, EID-bound `LPA:1$` paste).
- `internet-bands-rf` (`/internet/radio`): `Cellular Signal` card (gauge, `Signal Finder`, conditional thermal/rollback banners, `Network Mode`, `Mobile Data`, `Data Roaming`, `Airplane Mode`, `Reset Radio Defaults`) + `Advanced Radio Tools` collapsed `TechnicalDisclosure` panels (optimization, live signal details, neighbors, LTE/5G band chips, APNs, `AlertDialog`-guarded cell lock & `aria-label="USSD code"`, PLMN scan).
- `internet-multi-wan` (`/internet/wan`): active WAN hero (`DBDC`/`SCC`/`MCC` + `ap0` CSA drift notice), conditional `Captive Portal Assist`, `Failover Policy` (mode + priority reorder in `auto_failover`, `Auto-join saved Wi-Fi`), `Wi-Fi Repeater` (`Scan Networks`, write-only PSK dialog, Forget `AlertDialog`), `Ethernet & USB Tethering` (`ufp`/`dfp`/`none`, `eth0` carrier/speed, `rndis0`, `WAN In`/`LAN Out` `409` guard, `Quiet AP` `AlertDialog`).
- `internet-sms-forwarding` (`/internet/sms`): `Inbox Threads`, 1-tap `Copy OTP`, delete, compose (`SMS recipient`, `SMS message body`), `SMS & OTP Forwarding` (Bark/ntfy/Webhook, test-send, retry queue).
- `internet-at-console` (`/internet/at`): `aria-label="AT command"`, denylist `AlertDialog` guard, `Command Transcript`.

## How to get to it (user POV)

- Click `Internet` in the sidebar (defaults to `/internet/esim`), Dashboard active-WAN pill (`/internet/wan`), or `eSIM` shortcut, then switch via `Internet sub-sections`.

## Driving it with Playwright (`verify-web-e2e.mjs`)

- Visit all 5 `/internet/*` routes at `1280x800` & `390x844` (light/dark), asserting non-empty content and `scrollWidth <= innerWidth + 1`.
- Exercise `Slot 1 · eUICC` default, Multi-WAN `Scan Networks`, priority reorder, `Ethernet Role` toggle (`LAN Out` -> `WAN In`), `Quiet AP` `AlertDialog` cancel, AT submit + denylisted command `AlertDialog` cancel, `Copy OTP`, and SMS forwarding switches.
- Verify legacy `/cellular/{esim,radio,sms,at}` and `/services/wan` redirect to canonical `/internet/*`.

## Gotchas

- Route slug is `/internet/radio` (not `/internet/bands`); `/internet` and unknown slugs fall back to `/internet/esim`.
- Camera `getUserMedia` QR scan requires `window.isSecureContext` (`https:` or `localhost`); over plain HTTP (`192.168.43.1:9090`), test file upload, clipboard `onPaste`, or `LPA:1$` text paste instead.
