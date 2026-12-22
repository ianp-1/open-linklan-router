# Persistence, Reversibility & Safety Rules

## 1. `/data`-Only Root Boot Persistence (Locked Bootloader)

LA7-5G runs Android 11 with `ro.boot.flash.locked=1`, `verifiedbootstate=green` (AVB 1.1), and `dm-verity` on `/`, `/vendor`, `/product`. Zero bootloader unlock and zero partition writes are required:

1. **Public AOSP `platform` test key:** `cn.kte.mifi` (`sharedUserId=android.uid.system`, `uid=1000`) uses the public AOSP `platform` test key (`SHA-256: C8:A2:E9:BC:CF:59:7C:2F:B6:DC:66:BE:E2:93:FC:13:F2:FC:47:EC:77:BC:6B:2B:0D:52:C1:1F:51:19:2A:B8`). Fetch and verify SHA-256 at CI build time — never commit `.pem`/`.pk8`.
2. **Stock root exec hooks (binary-verified):**
   - `/system/etc/init/ktecmdexec.rc` runs `/system/bin/ktecmdexec ${sys.kte.exec.su}` (`su1`) as `root` on property transitions (`PROP_VALUE_MAX = 91` bytes, blocking `system()`). Accepts two flags: `-shcmd=<cmd1>;<cmd2>...` and **`-wifipa=<level>` (STRICTLY FORBIDDEN: writes 18 raw calibration bytes into `/mnt/vendor/nvdata/APCFG/APRDEB/WIFI` via `fwrite_unlocked` without `fclose()` and sets `persist.sys.wifipa.level`)**.
   - `/system/bin/kted` (`kte.nativeserver` binder + `/data/skte` socket `0664`, `root`) enforces `callingUid == 1000` on `execShell`/`execShellReturnRaw`. **Never invoke `allowModifyRoPro(bool)`** (reads `/proc/1/maps` and `ptrace`-patches PID 1 `/init` in RAM). Keep `kted`, `kteexeccmd`, `kteexeccmd1`, `nvram_daemon` protected. `/system/bin` has `toybox` `nc -U` and `flock` (no `curl`, `wget`, `busybox`, `python3`).
3. **`boot-stub` (`apps/api/boot-stub/`):** Tiny `/data/app` APK (`sharedUserId="android.uid.system"`, `directBootAware="true"`, `defaultToDeviceProtectedStorage="true"`, `allowBackup="false"`, `exported="false"` on internal components, v2/v3 `apksigner`). Verified on LA7-5G: `ro.crypto.state=unencrypted`, telephony DBs are DE-only (`/data/user_de/0/com.android.providers.telephony/databases/`), `privapp-permissions` skips `/data/app/`, and `android.uid.system` already holds `TETHER_PRIVILEGED`, `WRITE_APN_SETTINGS`, `MODIFY_PHONE_STATE`, `NETWORK_SETTINGS`, `WRITE_SECURE_SETTINGS`, `CONTROL_VPN`, `REBOOT`, `SHUTDOWN`, and runtime SMS permissions. Listen for `LOCKED_BOOT_COMPLETED` (+ `BOOT_COMPLETED` fallback), double-fork `start.sh` (`setsid`, closed stdio, `flock` supervisor), and wake `boot-stub` on demand for SoftAP/SMS/WAN bridges (LMKD kills idle `/data/app` listeners since `android:persistent` is ignored there).

### `/data/local/linklan-agent/` A/B Layout & Atomicity

```text
/data/local/linklan-agent/
├── start.sh                    # flock supervisor + CLOCK_BOOTTIME fuse + 60s A/B trial/rollback
├── config.toml [.bak]          # Agent config + pre-OTA snapshot (backward-compatible serde defaults)
├── lcd.token / stub.token      # 0640 root:system loopback tokens for apps/lcd & boot-stub
├── slots/{a,b}/linklan-agent   # Static aarch64-musl A/B binaries
├── state/                      # 0700 root:root (active_slot, trial_slot, trial_attempts,
│                               #   disabled_packages.list, tether_offload_base, wifi_on_base,
│                               #   last_rollback_reason, last_panic.txt, sms_forward_queue.json,
│                               #   rf_rollback.json, tokens.json)
└── tailscale/                  # tailscaled binary, socket & state (0700)
```

- **`f2fs` atomicity:** Every write to `slots/{a,b}`, `active_slot`, `trial_slot`, `trial_attempts`, and `rf_rollback.json` uses `write tmp -> fsync(file) -> rename -> fsync(dir)`.
- **Trial & clock rules:** Persist `trial_attempts` *before* launching `trial_slot` so mid-trial power loss cannot boot-loop. Compute boot-loop fuses and rate-limit/session TTLs with `CLOCK_BOOTTIME` / `/proc/uptime` (never wall clock or `CLOCK_MONOTONIC`, which pauses during SoC suspend). Probe trial health externally without assuming `curl`/`wget`, and tolerate early-boot `rild-atci` absence. Formally verified by `formal/AgentUpdater.tla`.

## 2. Auth, Security Boundaries & OEM Surface

- **Auth & CSRF:** First-boot admin password hashed with Argon2id (`16 MiB`, guarded by `Semaphore(2)` to prevent OOM DoS). Web uses `HttpOnly; SameSite=Strict` cookies (`Origin` + `Host` allowlist `421 Misdirected Request`); iOS/CLI use SHA-256-hashed 256-bit Bearer tokens (`subtle::ConstantTimeEq`). Loopback `apps/lcd` and `boot-stub` use `0640 root:system` token files isolated from `state/` (`0700 root:root`).
- **Mutation & debloat safety:** Zero auto-retries on non-idempotent writes (`x-idempotent: false`); `Idempotency-Key` + `409` single-flight locks on eSIM/SMS/OTA; AT denylist + `usb_mode=1` block; firewall `:8882` on `ap0`/`rndis0` whenever `cn.kte.mifi` stays enabled. Debloat targets are strictly allowlisted (`pm disable-user` recorded in `state/disabled_packages.list`; RAM-only `ctl.stop` for non-`critical`, non-`onrestart` daemons — see [hardware-probe.md](hardware-probe.md) & [oem-parity-audit.md](oem-parity-audit.md)).
- **OEM Tier 2 attack-surface rationale (clean-room RE):** `LinksField.apk` (`sharedUserId=android.uid.phone`) registers `FakeEuiccService` (priority `200`) and exposes a protobuf/gRPC eUICC bridge over BLE and Wi-Fi/mDNS (`NsdManager`). `Mifi_lianla.apk` (`cn.kte.mifi`) embeds a CTWing MQTT remote-control client (`sys.kte.mqtt_enable`) and Skyroam vSIM alongside `:8882`. Keep `/sys/devices/platform/odm/odm:hub_host/hub_host` untouched.
- **Physical USB threat model:** No-pairing root `adbd` (`Permissive`) means physical USB possession grants root; keep `{state,certs,tailscale}` `0700`/`0600` root-only.
- **Diagnostics & telemetry:** Custom panic hook writes sanitized `state/last_panic.txt` before abort; `GET /api/diagnostics/bundle` runs through `LogRedactor`. Optional OpenTelemetry (OTLP/HTTP) export is **disabled by default** (`enabled: false`, empty endpoint; `--mock`, `SIM_LA7_STATE_FILE`, and `LINKLAN_OTLP_ENDPOINT=off` keep runs strictly offline; see [observability.md](observability.md)).

## 3. Reversibility & Idempotent `uninstall.sh` Checklist

Everything lives in `/data` + kernel RAM; nothing survives a factory reset. `adbd` starts before `BOOT_COMPLETED` (`persist.sys.usb.config=adb`), guaranteeing USB `adb shell` + `/system/xbin/su` recovery as long as `persist.sys.usb.config` is untouched.

`apps/api/scripts/uninstall.sh` runs every step idempotently (`|| true`):
1. Stop `start.sh` supervisor *before* stopping `linklan-agent` and `tailscaled`.
2. Flush custom `iptables`/`ip6tables` chains (`ap0`/`rndis0`/`eth0` x `ccmni*`/`wlan0`/`eth0`) and `ip -4/-6 rule` (including any `5240`/fallback `17500` rules); stop Ethernet tethering.
3. Reset `/sys/devices/platform/charger/enable_sc` to `0`; restore `tether_offload_disabled` from `state/tether_offload_base` (`settings delete` if `null`, else `put`) and `wifi_on` from `state/wifi_on_base`.
4. Reset `persist.vendor.service.atci.sim` to `"0"` and clear `sys.kte.exec.su`.
5. Restore default `HOME` (`com.android.launcher3/.uioverrides.QuickstepLauncher`), `pm uninstall com.openlinklan.lcd`, and `pm enable` every package in `state/disabled_packages.list` (`cn.kte.mifi`, `launcher3`, `LinksField`).
6. `pm uninstall` `boot-stub`, remove `lcd.token`/`stub.token`, and `rm -rf /data/local/linklan-agent`.

## 4. Strict "Never Touch" Rules

1. **Never write flash/calibration partitions or unlock bootloader:** `/dev/block/by-name/{nvram,nvdata,nvcfg,protect1,protect2,proinfo,boot_*,vendor_boot_*,vbmeta*,super,preloader_*,seccfg,otp}`.
2. **Never invoke `ktecmdexec -wifipa=...`** (corrupts `/mnt/vendor/nvdata/APCFG/APRDEB/WIFI`) or `kted` `allowModifyRoPro`.
3. **Never alter `persist.sys.usb.config`** (`adb` must remain active at boot).
4. **Keep `cn.kte.mifi` and `com.linksfield.android.euicc` toggleable/restorable** on `/system/app/`.
5. **Redact secrets & PII everywhere:** never commit credentials, `.p8`/`.pk8`/`.pem`/`.key`, Bark/webhook/SMTP secrets, SMS bodies, phone numbers, IMEI, SN, EID, ICCID, or MACs.
