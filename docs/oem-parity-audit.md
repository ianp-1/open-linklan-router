# LA7-5G OEM Parity Audit (Clean-Room)

Clean-room summary from the pulled LA7-5G OEM bundle (zero raw OEM `.rc` lines, binaries, secrets, MACs, or subscriber PII committed).

- **Machine-readable init graph:** [`contracts/oem-init-graph.json`](../contracts/oem-init-graph.json) (`191` `*.rc` files, `214` services, `0` PII hits; regenerate via `scripts/verify-rc-debloat.py --generate-graph`).
- **Automated validator:** [`scripts/verify-rc-debloat.py`](../scripts/verify-rc-debloat.py) (`27` Tier 1/2 `init_service` + `8` APK targets verified `0` errors; `--self-test` rejects `4/4` simulated hazards: `zygote_secondary`, `surfaceflinger`, `kted`, `vendor.hwcomposer-2-1`).
- **Runtime baseline:** `getenforce=Permissive`, `/system/bin/sh` (`mksh`, `/system/bin/mksh` absent), `/system/bin/linker64` -> `/apex/com.android.runtime/bin/linker64`.

## 1. Critical Services & `onrestart` Hazard Matrix

All 4 `critical` services: `hwservicemanager`, `lmkd`, `servicemanager`, `ueventd`.

All 11 services with `onrestart` actions (never `kill`; only `ctl.stop` non-vital targets):

| Service | `critical` | `onrestart` Blast Radius |
| --- | :---: | --- |
| `audioserver` | No | `restart` `vendor.audio-hal*`, `audio-hal-2-0` |
| `heapprofd` | No | `exec /system/bin/heapprofd` |
| `hwservicemanager` | Yes | `setprop hwservicemanager.ready`, `class_restart main/hal/early_hal` |
| `netd` | No | `restart zygote`, `restart zygote_secondary` |
| `servicemanager` | Yes | `restart` 11 core services (incl. `zygote`, `surfaceflinger`, `media`, `drm`, `cameraserver`) |
| `surfaceflinger` | No | `restart zygote` |
| `traced_probes` | No | `exec /system/bin/traced_probes` (no vital target; property-triggered) |
| `vendor.gralloc-4-0` | No | `restart surfaceflinger` (-> `zygote` -> `netd` -> `zygote_secondary`) |
| `vendor.hwcomposer-2-1` | No | `restart surfaceflinger` (-> `zygote` -> `netd` -> `zygote_secondary`) |
| `zygote` | No | `vdc`, `write /sys/power/state`, `restart` `audioserver`, `cameraserver`, `media`, `netd`, `wificond` |
| `zygote_secondary` | No | `restart zygote` (-> `netd` -> `zygote_secondary`; protected in `is_protected_daemon()`) |

- **Debloat graph notes:** `boa` (`init.kte.rc`, `class main`) has `0` `onrestart`/`critical` flags (clean Tier 2 `ctl.stop`); `smartcharging` (`class core`) stays protected; `neuralnetworks_hal_service_mtk_neuron`, `emsvr_user`, `emdlogger1`, `traced`, `traced_probes`, `bt_dump`, and `wifi_dump` are property-triggered (`disabled` in `.rc`, so property transitions can restart them).

## 2. `kted`, `/data/skte`, `ktecmdexec` & `wpa_supplicant.conf`

- **`service kted` (`vendor/etc/init/init.kte.rc`):** `/system/bin/kted`, `class main`, `user root`, `group system` (not `critical`/`oneshot`/`disabled`); creates `/data/skte` programmatically and registers binder `kte.nativeserver` (`execShell`, `execShellReturnRaw` restricted to `uid=1000`). `init.kte.rc` also sets `arp_ignore=1`, `arp_announce=2`, and has a dangling import `/vendor/etc/init/init.ktecustom.rc`.
- **`kteexeccmd` / `kteexeccmd1` (`system/etc/init/ktecmdexec.rc`):** `disabled oneshot` services invoking `/system/bin/ktecmdexec ${sys.kte.exec.su}` / `su1` on property change. **Never invoke `-wifipa=`.**
- **`wpa_supplicant.conf`:** `/system/etc/wifi/wpa_supplicant.conf` does **not** exist; actual path is `/vendor/etc/wifi/wpa_supplicant.conf` (`318` bytes, `ctrl_interface=wlan0`, `pmf=1`, `hs20=1`, no credentials).

## 3. SELinux Policy v30 Audit (`/sys/fs/selinux/policy`)

Header: `magic=0xf97cff8c`, `version=30`, `MLS=true`, `handle_unknown=deny`, `914,371` bytes (`2,934` types, `47,177` `te_avtab` rules). Live mode is `Permissive`; only **3** compiled `permissive_map` domains exist: **`ktecmdexec`**, **`osi`**, **`su`**.

| Domain | Compiled Permissive | Direct Allow Rules | Key Targets / Implications |
| --- | :---: | ---: | --- |
| `kted` | **No** | `50` | `binder_device`, `system_server`, `su`, `property_socket`, `shell_exec`, `toolbox_exec`, `netutils_wrapper`. **No** direct `system_data_file`/`app_data_file` allow rule: `/data/skte` and `/data/local/linklan-agent` rely on live `Permissive` mode if SELinux were ever flipped `Enforcing`. |
| `ktecmdexec` | **Yes** | `38` | `app_data_file`, **`nvdata_file`**, **`protect_f_data_file`**, **`protect_s_data_file`**, **`system_block_device`**, `shell_exec`. Explains why `-wifipa=` is a hard hazard. |
| `su` | **Yes** | `269` | `app_data_file`, `hal_wifi_*`. |
| `rild` / `mtkrild` | No | `191` / `122` | `gsmrild_socket`, `mtk_radio_data_file`, `netd_socket`, `nvdata_file`. |
| `netd` / `dnsmasq` / `wpa` / `boa` / `smartcharging` | No | `146`/`49`/`68`/`28`/`43` | Standard network/socket/sysfs domains. |

OEM SELinux types: `kte_softap_prop`, `kted`, `ktecmdexec`, `ktp_mifi_data_file`, `sysfs_leds_kte`, `smartcharging`, `boa`. No `linklan` domain exists (expected for `/data`-only deployment).
