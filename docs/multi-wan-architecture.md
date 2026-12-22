# Multi-WAN Architecture (`apps/api/src/net/wan/`)

Priority failover across USB-C Ethernet (`eth0`), Wi-Fi STA repeater (`wlan0`), and 5G/LTE cellular (`ccmni*`) on the Linklan LA7-5G (`mt6877` / Android 11), with on-demand `wlan0` sleep, mutually exclusive Ethernet `WAN`/`LAN` roles, USB-C RNDIS tethering + Quiet AP, and time-bounded Captive Portal Assist.

**Safety boundary:** `/data/local/linklan-agent/` runtime state only. Rely solely on hardware Type-C CC `ufp`/`dfp` negotiation; never modify `persist.sys.usb.config` or flash/calibration partitions.

## 1. Design Drivers & HIL-1 Grounding

1. **Zero-data eSIM bootstrap:** Install/switch eSIMs over Wi-Fi or Ethernet WAN when cellular has no active plan.
2. **Active internet probing:** Detect zero-data/walled-garden PDNs (link up, no internet) and keep Tailscale alive across WAN switches.
3. **Zero idle Wi-Fi overhead:** Keep `wlan0` disabled when cellular is higher priority and healthy so `ap0` keeps 100% of the 2x2 Wi-Fi 6 radio (`MT6635` / `gen4m`, `DbdcMode=0x2`).
4. **Travel modes:** Hotel Ethernet WAN, WISP Wi-Fi repeater + Captive Portal Assist, Ethernet LAN Out (`TETHERING_ETHERNET = 5`), and upstream travel-router USB tethering (`rndis0` + Quiet AP).

HIL-1 empirical probes (full redacted log in [modem-and-network.md §4](modem-and-network.md#4-multi-wan-hil-1-findings-wlan0-sta--ap0-ap-concurrency--upstream-routing)) dictate six hard architectural rules:
- **Safe `wlan0` sleep & post-wake scan wait:** `cmd wifi set-wifi-enabled disabled` leaves `ap0`/`hostapd`/`tailscaled` untouched, **but** clears the scan cache — always trigger `start-scan` and wait for fresh results after waking `wlan0`.
- **Opposite-band DBDC preference:** Same-band 5 GHz STA + 5 GHz AP enters **SCC via driver CSA** (`ap0` shifts channel and stays shifted after disconnect). Prefer opposite-band STA joins (2.4 GHz STA when `ap0` is 5 GHz) to request DBDC and report `ap0` channel drift.
- **Native Android upstream selection:** Android `Tethering` (`chooseUpstreamAutomatically: true`) + `netd` auto-switch `ip -4/-6 rule` `18000`/`22000`, `tetherctrl_nat_POSTROUTING`, and `tetherctrl_FORWARD` cleanly. Do **not** install an unconditional `pref 17500` override rule.
- **Explicit score control:** Demote `wlan0` below cellular (`50`) with `cmd wifi set-connected-score 40`; promote explicitly with `set-connected-score 60` — **never** rely on `reset-connected-score` (stays stuck at cached `40`).
- **Immediate Tailscale `pref 5240` reapply:** Wake `TailscaleManager` on every `ActiveWanSnapshot` change (via `AtomicBool` wake flag, not bare `notify_one()`).
- **Dynamic DNS & SM-DP+ pool reset:** `ccmni0` advertises carrier DNS + `HttpProxy` while `wlan0` has none; read active default-network DNS dynamically and reset pooled `SmdpClient` on every WAN switch.

## 2. Single-Owner `WanManager` Actor & Pure Reducer

`NetManager` mounts a single `WanManager` actor (`apps/api/src/net/wan/`) rather than decentralized booleans across managers, eliminating lock-ordering deadlocks and torn transitions:

```mermaid
flowchart LR
    API["REST /api/wan/* & Config"] --> WM["WanManager Actor (mod.rs)"]
    PR["probe.rs (SO_BINDTODEVICE)"] --> WM
    WS["wifi_sta.rs (wlan0/score/profiles)"] <--> WM
    ET["ethernet.rs (eth0/usb/rndis0)"] <--> WM
    CP["captive.rs (connectivity/TTL)"] <--> WM
    WM -->|"pure transition"| POL["policy.rs reduce()"]
    POL -->|"Vec<WanEffect>"| WM
    WM -->|"watch<ActiveWanSnapshot>"| TS["TailscaleManager & EsimService"]
    WM -->|"set_captive_bypass"| DOH["DohProxy"]
    WM -->|"set_enabled"| AP["SoftApManager"]
    WM -->|"SseEvent::WanState"| HUB["EventHub"]
```

### Module Invariants (`apps/api/src/net/wan/`)

- **`policy.rs`:** Pure, zero-I/O `reduce(state, event) -> (state, Vec<WanEffect>)` with caller-supplied `CLOCK_BOOTTIME`. Runtime hysteresis: `FAIL_THRESHOLD = 3`, `RECOVER_THRESHOLD = 2`, `COOLDOWN_S = 30`. Isomorphic to `formal/WanFailover.tla` (single active WAN, zero-data cellular demotion, captive non-blackhole, `EthernetRole` mutual exclusion, idle `wlan0` sleep, Tailscale `pref 5240` convergence, SM-DP+ DNS invalidation).
- **`probe.rs`:** `SO_BINDTODEVICE`-bound reachability probes; never probes disabled `wlan0` or unplugged `eth0`; cancels in-flight probes on mode/role change.
- **`wifi_sta.rs`:** `0600` `state/wifi_wan_profiles.json` (write-only PSKs, never returned by API), `state/wifi_on_base` snapshot for `uninstall.sh`, explicit `40`/`60` score control.
- **`ethernet.rs`:** Reads `/sys/class/dual_role_usb/dual-role-type_c_port0` (`ufp`/`dfp`), `eth0`, `rndis0`; toggles `EthernetRole::{Wan, LanTether}` via `boot-stub` `ACTION_SET_ETH_TETHER` (`TETHERING_ETHERNET = 5`), updating `DohProxy` and `tailscale_rules` LAN sets and Quiet AP (`SoftApManager::set_enabled`).
- **`captive.rs`:** Suspends `DohProxy` `:53` redirect only (never mutates persisted `cfg.doh_enabled`) until `VALIDATED`, WAN switch, or `CLOCK_BOOTTIME` TTL expiry (`default 180s`, `30..=600s`).
- **Contract surface:** See `contracts/openapi.json` (`/api/wan*`, additive `RouterStatus` fields, and `SseEvent::WanState`). Host allowlist accepts `192.168.42..=49.1` to survive Android `PrivateAddressCoordinator` SoftAP relocations.

## 3. Open Multi-WAN HIL Gates

- **Cross-band DBDC (`2.4 GHz` STA + `5 GHz` AP):** Confirm `wlan0` on 2.4 GHz + `ap0` on 5 GHz triggers DBDC without CSA channel drift or jitter.
- **HIL-2 (`eth0` USB-C Ethernet dongle & PD hub):** Verify automatic `dfp` negotiation, DHCP, Android `Tethering` upstream switch to `eth0`, PD passthrough charging, and `TETHERING_ETHERNET = 5` LAN Out.
- **HIL-3 (Upstream travel-router USB `rndis0` tethering + Quiet AP):** Verify `ufp` `rndis0` throughput, charging, and Quiet AP (`ap0` off) surviving agent restarts.
- **Live zero-data eSIM install over Wi-Fi WAN:** Verify zero-data PDN demotion, `wlan0` score `60` promotion, Tailscale survival, and `POST /api/esim/download` with rebuilt SM-DP+ DNS/HTTP pool.
