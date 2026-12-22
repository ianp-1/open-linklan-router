# On-Device `240x320` LCD UI (`apps/lcd/`)

`/data`-only replacement (`com.openlinklan.lcd`, `open-linklan-lcd.apk`) for stock `cn.kte.mifi` on the LA7-5G `240x320` @ `60 fps` (`density 120`, `-touch`) screen. Replaces `cn.kte.mifi` (`67.0 MB` PSS) + `launcher3` (`59.0 MB` PSS) while staying `<= 512 KiB` APK / `<= 32 MiB` private / `<= 48 MiB` PSS (target `<= 25 MB` PSS interactive), removing `rild-atci` contention and `:8882` exposure.

## 1. Architecture & Runtime Rules

- **Isolated pure `View`/`Canvas` APK:** Separate from `boot-stub` so UI bugs never affect boot persistence or SMS/SoftAP bridges. Zero `WebView`, Jetpack Compose, AndroidX, or Material libraries.
- **Platform signing & Direct Boot:** Signed with the SHA-256-verified public AOSP `platform` test key (`sharedUserId="android.uid.system"`, `directBootAware="true"`, `defaultToDeviceProtectedStorage="true"`, `showWhenLocked="true"`, `allowBackup="false"`, `exported="false"` on non-launcher components). Set as `HOME` via `cmd package set-home-activity com.openlinklan.lcd/.LcdActivity`.
- **Full-screen window:** Set `LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES` + immersive flags (`0x1706`) to draw full `[0,0][240,320]` over Android's `20 px` top `StatusBar`/`DisplayCutout` ([hardware-probe.md §2](hardware-probe.md#2-sysfs-hardware-telemetry-display-keypad--leds)).
- **Loopback-only `:9090` client & `0%` idle sleep:** Authenticates to `http://127.0.0.1:9090` via `0640 root:system` `/data/local/linklan-agent/lcd.token` (never touches `rild-atci` or sysfs directly). Connects `/api/events` SSE **only** in `onResume()` while `PowerManager.isInteractive == true` and disconnects immediately on `onPause()` / `ACTION_SCREEN_OFF` to preserve `sse_subscribers == 0` idle sleep.
- **Offline / OTA fail-safe:** Renders `Agent Restarting` or `Offline — USB ADB Ready` with read-only `last_rollback_reason`/`last_panic.txt` from `/api/health`. Relies on foreground `HOME` priority under LMKD.

## 2. Hardware Input (`mtk-kpd` & `ControlsRemap`)

Because `PhoneWindowManager.interceptKeyBeforeQueueing` swallows `KEYCODE_VOLUME_UP` (`24`) and `KEYCODE_VOLUME_DOWN` (`25`), `apps/lcd` registers a dynamic `BroadcastReceiver` for **`cn.kte.mifi.CUSTOM_KEY_PRESS`** (extras: `"status"` `"down"|"up"`, `"ktecode"` `24|25|26`, `"interactive"` `bool`).

| Key | `ktecode` | Behavior |
| :--- | :--- | :--- |
| **Power** | `26` (`KEY_POWER`) | `stock` mode (`intercept_power_button=false`): Android handles sleep/wake & power-off. Remap modes (`two_button_nav`, `field_shortcuts`, `custom`): `apps/api` holds Linux `EVIOCGRAB` on `mtk-kpd` (after `EVIOCGKEY` idle-check; kernel auto-releases on crash) while preserving a non-remappable `4.0s` hardware power-off escape hatch and wake-from-sleep safety (`formal/ControlsRemap.tla`). |
| **Side (`VOL_DN`/`VOL_UP`)** | `25`/`24` | If `!interactive`: wakes display without blind action. `stock`: short cycles pages, double-tap back, `1.5s` hold runs page action. Two-button remap: Power = Up (`nav_prev`), Side = Down (`nav_next`), Chord = OK (`confirm`), with dynamic footer hints and `SseEvent::ControlsEvent` dispatch (`/api/controls`). |

## 3. `240x320` 5-Page Deck & OTP Overlay

Dark high-contrast surface (`#090D14` bg, `#F8FAFC` text, tabular monospace numerals): `28 px` persistent header (signal/RAT, SIM, Wi-Fi clients, battery/`80%` cap) + `16 px` footer (page pips + contextual hold hint).

1. **Signal (Home):** RAT/bands, carrier, live `↓ / ↑ Mbps`, RSRP/SINR bar, `TS`/`DoH`/`80% CAP`/`LIVE|STALE` pills, right-aligned Multi-WAN badges (`5G`/`WiFi`/`ETH`/`NO WAN`, amber `FB` failover, `CP` captive portal) driven by `SseEvent::WanState`.
2. **Wi-Fi QR:** Integer-scaled `160x160 px` QR with white quiet zone, SSID, `5 GHz`/clients, `192.168.43.1:9090` *(hold cycles Wi-Fi QR -> Web Console QR -> 15s PSK reveal)*.
3. **Power & Thermals:** Battery `%`, charge/discharge watts, `80%` Smart Charging state, top 3 thermal zones (`NR PA`, `CPU`, `BAT`) *(hold toggles `enable_sc`)*.
4. **Network & Mesh:** LAN (`ap0`, `ap0+eth0`, or `Quiet`/`AP Off`), USB (`192.168.42.1`), active WAN, Tailscale IP/exit node, DoH *(hold toggles Tailscale)*.
5. **System & Quick Ops:** Active A/B slot, version, OTA trial countdown, uptime, free RAM, hold-to-confirm **Reboot** / **Modem Reset** (plus `Clear RF Locks`/`Switch SIM` in two-button modes; destructive eSIM/band/AT actions stay on Web/iOS only).
- **15s OTP Overlay:** Triggered by `SseEvent::SmsReceived` with `otp_code` (unless stealth/suppressed); toggle persisted via `GET/PUT /api/lcd/settings` with local offline fallback.

## 4. Verification & Reversibility

- **Reversible live `cn.kte.mifi` probe passed:** Disabling `cn.kte.mifi` left cellular data, `rild-atci`, `hostapd`, `rndis0`, `dnsmasq`, and charging intact (`HOME` fell back to `QuickstepLauncher`, not `com.android.provision`); `pm enable` + `MifiServer` restored cleanly.
- **Open HIL gate:** Physical side-button `24`/`25` `CUSTOM_KEY_PRESS` reception (`adb input keyevent` bypasses `PhoneWindowManager`).
- **Off-device CI:** `bash apps/lcd/scripts/test-jvm.sh` renders all pages against `contracts/fixtures/` into golden `240x320` PNGs and verifies QR scannability with `zxing`; `bash apps/lcd/scripts/test-live-sim.sh` tests live SSE/OTP/buttons against `sim-la7`.
- **Reversibility:** `uninstall.sh` restores `QuickstepLauncher` as `HOME`, runs `pm uninstall com.openlinklan.lcd`, removes `lcd.token`, and `pm enable`s `cn.kte.mifi` + `launcher3`.
