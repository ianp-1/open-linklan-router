# Modem, AT, Wi-Fi SoftAP & Networking Internals

## 1. MediaTek Modem & `/dev/socket/rild-atci` Protocol

- **Never open `/dev/pts/*` directly:** `gsm0710muxd` multiplexes `/dev/ttyC0` into 24 PTYs under `/dev/radio/`; `mtkfusionrild` holds all 24 open.
- **Verified socket framing (`libmtk-ril.so` `RilAtciClient`):** `AF_UNIX`, `SOCK_STREAM` at `/dev/socket/rild-atci` (`0660 root:radio`).
  - Request: `[4-byte big-endian u32 len (1..=8192)] + [AT...\r]`.
  - Response & URCs: unframed `sendto()` ASCII (`\r\n...\r\nOK\r\n`; `AT+INVALID?` returns `+CME ERROR: 100`). **Drop and reconnect** on any timeout or parse error so stale bytes never corrupt the next caller.
- **Verified MT6877 wire tables (`EngineerMode.apk`, `Mifi_lianla.apk`, `libmtk-ril.so`):**
  - `AT+E5GOPT` bitmask: bit 0 (`1`)=option flag, bit 1 (`2`)=SA, bit 2 (`4`)=NSA (`7`=SA+NSA, `3`=SA-only, `5`=NSA-only, `1`=LTE-only).
  - `AT+ERAT`: `0`=GSM, `1`=UMTS, `3`=LTE, `5`=LTE+UMTS, `15`=NR-only, `19`=NR+LTE, `21`=NR+LTE+UMTS, `22`=NR+LTE+GSM+UMTS.
  - `AT+EMMCHLCK` RAT codes: `0`=GSM, `2`=UMTS, `7`=LTE, `11`=5G NR (`AT+EMMCHLCK=1,<rat>,<gsm1900>,<arfcn>,<pci>,<0|3>` or `=0`).
  - `AT+EGREG` `eAct` bitmask: `4096`=LTE, `8192`=LTE_CA, `16384`=EN-DC 5G NSA active NR SCG, `32768`=5G SA. Because `AT+ECSQ` caches stale NR (`32768`) rows while `nrState=RESTRICTED`, `poll_fast` gates `+ECSQ` against `+EGREG?` (and `+C5GREG?`).
  - `AT+CGCONTRDP` CID `1` IPv6 uses MediaTek's **16-octet dotted decimal format** (`tools/sim-la7/fixtures/rild-atci.json`).
  - `AT+EPBSEH`: 4-arg set vs 5-arg read.
- **AT Denylist:** Hard denylist blocks NVRAM/IMEI/factory-RF writes (`+EGMR=1,...`, `+EMACW`, `+EIMEI`, `+EUSBMODE=1`, `WIFIPA=`, `+ERFTX=`, `+ETXANT=`, `+EGMC=1,"NrForceTxRx"`/`"NrForcedTx"`). User `/api/modem/at` additionally blocks UICC/SIM bypass (`+ECGLA=`, `+ECRLA=`, `+ECLCK=`, `+EAPVSIM=`, `+ESIMPOWER=`, `+EBTSAP=`, `+CGLA=`, `+CSIM=`, `+CRSM=`, `+CLCK`).
- **SIM slot routing & contention:** `RilAtciClient` reads `persist.vendor.service.atci.sim` (`0..3`, active eUICC is slot `1`; minimize writes, reset to `"0"` in `uninstall.sh`). Firewall `:8882` on `ap0`/`rndis0` if `cn.kte.mifi` stays enabled, and stop/lock `LinksField` during eUICC sessions to prevent races.
- **SMS & APN via `boot-stub`:** `mtkfusionrild` consumes SMS into `TelephonyProvider` and `DcTracker` overwrites `AT+CGDCONT` on reconnect. Route SMS/APN/data/roaming via `boot-stub` (`SmsManager`/`ContentProvider`/`TelephonyManager`). `boot-stub` catches `SMS_RECEIVED`/`DATA_SMS_RECEIVED` (including Class-0 Flash SMS dropped by `mmssms.db`), reassembles multipart GSM-7/UCS-2 with `subscriptionId`, pushes over loopback to `apps/api`, and reports `SENT`/`DELIVERED` receipts. Telephony DBs are DE-only (`/data/user_de/0/com.android.providers.telephony/databases/`).
- **Native Rust SGP.22 eSIM + ES10b Phone-Proxy:** Priority lanes prevent `AT+COPS=?` from starving 1 Hz telemetry or eSIM. Verified slot `1` quirks: bare `AT+CCHO` integer (no `+CCHO:` prefix), `80 E2 11/91` 255B APDU chaining, `SW=61XX` (`00 C0` succeeds `9000`; `80 C0` fails `6982`), `SW=6CXX`, `SW=9300` `catBusy` bounded retries, startup `AT+CCHC=1..4` sweep, `segmentBoundProfilePackage`, `refreshFlag` recovery, `BF2B`/`BF30` (`removeNotification` strictly after SM-DP+ `2xx/204`), `hashCc`/PPR, GSMA CI DER roots, and stateless ES10b endpoints for zero-WAN phone-proxy bootstrap.

## 2. Wi-Fi SoftAP, MT6635 TX Power & Clients

- **Clients:** Merge `ip neigh show` (`REACHABLE`/`DELAY` on `ap0`/`rndis0`) with `hostapd` (`/data/vendor/wifi/hostapd/ctrl` `ALL_STA`) + `dnsmasq.leases`.
- **SoftAP ownership:** Android `SoftApManager` (`/data/misc/apexdata/com.android.wifi/WifiConfigStoreSoftAp.xml`), driven via on-demand `boot-stub` `WifiManager.setSoftApConfiguration()` + `TetheringManager.stopTethering`/`startTethering` *after* flushing HTTP responses.
- **RAM-only MT6635 TX Power (`/proc/net/wlan/driver`):** `iw dev ap0 set txpower` returns `EPERM`, and `ktecmdexec -wifipa=` writes NVRAM (strictly forbidden). RE of `wlan_drv_gen4m.ko` (`txPwrCtrlStringToStruct`, comma bitmask `0x40202` allowing `{1, 9, 18}` commas) verified live RAM-only control with zero `/mnt/vendor/nvdata` writes:
  - `SET_PWR_CTRL _G_Scenario 1 [ALL,30]` (`low`, 15.0 dBm)
  - `SET_PWR_CTRL _G_Scenario 1 [ALL,36]` (`normal`, 18.0 dBm)
  - `SET_PWR_CTRL _G_Scenario 0` (`max`, uncapped)
  Serialize `/proc/net/wlan/driver` access with `ClientsManager`'s `GET_STA_STATISTICS` mutex; re-apply on boot/SoftAP start without bouncing `ap0`.
- **RAM-only driver config & one-shot `kte.softap.*` props:** `/proc/net/wlan/cfg` exposes `Ap2gBw`/`Ap5gBw`/`ApHT`/`ApVHT`/`ApHE`. `vendor/bin/hw/hostapd` (`IHostapd::addAccessPoint`) reads and immediately clears five one-shot props before beacon frame 0: `kte.softap.ap_isolate` (`0|1`), `kte.softap.force_band` (`1`=2.4G, `2`=5G), `kte.softap.hw_mode` (2.4G: `2`b/`3`g/`8`n/`9`ac/`10`ax; 5G: `1`a/`11`n/`12`ac/`13`ax), `kte.softap.channel_width` (2.4G: `1`=20/`2`=40/`4`=auto; 5G: `1`=20/`2`=40/`3`=80), `kte.softap.macaddr_acl` (`1`=accept, `2`=deny). Set immediately before `ACTION_SET_SOFTAP` alongside `LINKLAN_AP_ISOLATE` + `hostapd_cli` belt-and-suspenders.

## 3. Static `musl` DNS/TLS, Kernel Caps & Android `netd` Routing

- **Static `musl` DNS/TLS:** `aarch64-musl` ignores Bionic `/dev/socket/dnsproxyd` (missing `/etc/resolv.conf`) and `rustls-native-certs` misses `/system/etc/security/cacerts/*.0`. Always use active default-network DNS / `net.dns1`/`net.dns2` + bootstrap IPs (`1.1.1.1`/`9.9.9.9`) with bundled `webpki-roots` + GSMA CI DERs.
- **Kernel `4.14.186` caps (`/proc/config.gz`):** `CONFIG_TUN=y`, `CONFIG_IP_NF_IPTABLES=y`, `CONFIG_IPV6=y`, `CONFIG_NETFILTER_XT_MATCH_MARK=y`, `CONFIG_IP6_NF_{IPTABLES,FILTER,MANGLE}=y`. **`CONFIG_IP6_NF_NAT` and `CONFIG_NF_TABLES` are unset** (`ip6tables -t nat` fails) — use `ip6tables` `filter`/`mangle` + `ip -6 rule`.
- **Topology & DNS/DHCP:** `ap0` (`192.168.43.1/24`), `rndis0` (`192.168.42.1/24`), `ccmni1`/`ccmni0` cellular. `dnsmasq` owns `:53`; `com.android.networkstack.process` owns DHCPv4 `:67`.
- **Android `netd` & BPF Tethering Offload (Critical):**
  - `main` has no WAN default route; `netd` uses `ip -4/-6 rule` `10000–22000` (`18000` `iif ap0/rndis0`, `22000` `iif lo`).
  - `tether_offload_disabled` defaults to `null` (`enableBpfOffload: true`), pinning `tc clsact` BPF offload on `ccmni1` **before `ip6tables` runs**. Record baseline in `state/tether_offload_base` and set `settings put global tether_offload_disabled 1` (reverted by `uninstall.sh`) so `ip6tables`/`ip -6 rule` cannot be bypassed.
  - `ip6tables` `FORWARD` policy defaults to `ACCEPT`; add explicit `ip6tables` `FORWARD` drop rules for `ap0`/`rndis0` <-> WAN when Tailscale/IPv6 leak blocking is enabled.
  - **Tailscale:** Use bypass `fwmark` + `ip -4/-6 rule` at priority `< 10000` (`pref 5240`), `FORWARD` accept `tailscale0 <-> LAN`, `MASQUERADE` on `tailscale0`, and netlink watcher (`RTM_NEWLINK`/`RTM_NEWRULE`).
  - **DoH:** Bind `0.0.0.0:5353` (never `127.0.0.1`, avoiding `route_localnet=1`), redirect UDP+TCP `:53` (and drop IPv6 `:53`), bootstrap via hardcoded IPs, cap LRU cache (`~500` entries).

## 4. Multi-WAN HIL-1 Findings (`wlan0` STA + `ap0` AP Concurrency & Upstream Routing)

Reversible live probe on `LA7-5G` (`MT6635` `gen4m`) using a detached self-healing script (`trap cleanup EXIT INT TERM`) with an authorized 5 GHz WPA2-PSK test AP:

| Check | Result | Design Impact |
| :--- | :--- | :--- |
| **`cmd wifi set-wifi-enabled disabled`** | Pass | `wifi_on` `1 -> 0` while `hostapd`, `ap0` (ch `149`), `ip rule` `5240`/`18000`/`22000`, and `tailscaled` stayed intact. Safe on-demand `wlan0` sleep. |
| **Post-wake scan cache** | Gotcha | Disabling/enabling `wlan0` wipes scan cache (`0` APs; needed `8s` after `start-scan` for `54` APs). Always wait for fresh scan after wake. |
| **5 GHz STA + 5 GHz AP** | Pass (SCC via CSA) | Associated in `5s` (`802.11ax`, `1201 Mbps`). Driver emitted `NL80211_CMD_CH_SWITCH_NOTIFY` moving `ap0` ch `149 -> 36` (`40 MHz`) with zero `hostapd` restart; stayed on ch `36` after disconnect. Prefer opposite-band (2.4 GHz STA) for DBDC. |
| **Android `Tethering`/`netd` upstream** | Auto-switched | `Active default network` moved `ccmni0` (score `50`, 2 DNS, `HttpProxy`) -> `wlan0` (score `60`, 1 DNS, no proxy); `18000`/`22000` (v4+v6), `tetherctrl_nat_POSTROUTING`, and `tetherctrl_FORWARD` auto-switched while keeping `tailscale0` rules. No `pref 17500` override needed. |
| **Tailscale `pref 5240`** | Pass | Netlink watchdog moved IPv4+IPv6 `pref 5240` to `lookup wlan0` and back to `lookup ccmni0`; `tailscaled` stayed online with unchanged PID. |
| **`set-connected-score 40` vs `reset`** | Demote instant; reset stuck | `set-connected-score 40` demoted `wlan0` below `ccmni0` (`50`) in `< 5s`; `reset-connected-score` stayed cached at `40`. Always promote with `set-connected-score 60`. |
| **Zero-drift restore** | Pass | All PIDs, rules, iptables, and `wifi_on` matched baseline (only non-stateful delta: `ap0` remained on CSA ch `36`). |

Remaining open hardware checks: cross-band DBDC (`2.4 GHz` STA + `5 GHz` AP), HIL-2 (`eth0` USB-C Ethernet WAN/LAN), and HIL-3 (upstream travel-router USB `rndis0` + Quiet AP).
