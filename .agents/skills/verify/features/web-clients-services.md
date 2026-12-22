# Web Network & Services Verification

Verifies `/network/{clients,wifi,topology,traffic}` and `/services/{vpn,dns,automation,plugins}` plus legacy redirects.

## Sub-features

- `network-clients-detail` (`/network/clients`): `Filter connected clients`, `ClientDeviceIcon`, nullable `--` metrics for `usb-rndis`, `Client Detail` (`?client=<id>`), inline name/icon edit (`PATCH /api/clients/{id}`), Pause/Block.
- `network-wifi-ap` (`/network/wifi`): `Wi-Fi Access Point (ap0)` SSID, `Reveal passphrase`, Band/Channel, `Hidden SSID`, `AlertDialog` apply guard, `Join via QR Code` `uqr` SVG.
- `network-topology` (`/network/topology`): `End-to-End Link Topology`, `ap0`, and `rndis0`.
- `network-traffic-qos` (`/network/traffic`): `Cellular Data Quotas`, `Network Interface Counters`, data-plane/SQM shaping (no L7 DPI).
- `services-vpn` (`/services/vpn`): Tailscale (`Connect Tailscale`, Tailnet IP/MagicDNS copy, `Exit Node`, `Network Devices`, `Control Server`, `Auto-Start`, `Advertise LAN Subnet`, `IPv6 Leak Protection`) + compact `WireGuard Tunnel` card (config disclosures collapsed when stopped/empty).
- `services-dns-firewall` (`/services/dns`): DoH (`:5353`, NextDNS/custom URL, cache counters), Adblock, IPv6/Custom DNS, Firewall & Port Forwarding.
- `services-automation` (`/services/automation`): Scheduler (Nightly Maintenance Reboot `HH:MM` + IANA TZ + day-of-week rules -> `/api/services/scheduler`), Router Alerts (Apple Notifications-style layout). Backup & Restore Profiles live under `/settings/general` (`/api/config/profiles`).
- `services-plugins` (`/services/plugins`): installed/available plugins and lifecycle controls.

## How to get to it (user POV)

- Click `Network` (default `/network/clients`) or `Services` (default `/services/vpn`) in the sidebar, or jump via Dashboard shortcuts (`Wi-Fi`, `Topology`, `VPN`, `Connected Clients -> See All`).

## Driving it with Playwright (`verify-web-e2e.mjs`)

- Visit all 8 routes at `1280x800` & `390x844` (light/dark) with zero console/page/HTTP/CDN errors or horizontal overflow.
- On `/network/wifi`, toggle `Reveal passphrase` and verify QR SVG; on `/network/clients`, open `Client Detail` and confirm `usb-rndis` shows `--`.
- Confirm legacy `/clients/{connected,wifi,topology}`, `/services/{tailscale,traffic,alerts,scenes}`, and `/settings/scheduler` redirect to canonical paths.

## Gotchas

- Multi-WAN moved to `/internet/wan`, Traffic & QoS to `/network/traffic`, and Nightly Maintenance Reboot to `/services/automation` (legacy paths redirect).
- On a live `:9090` router, applying `ap0` settings cycles `TetheringManager` and briefly disconnects Wi-Fi clients (`AlertDialog` guarded).
