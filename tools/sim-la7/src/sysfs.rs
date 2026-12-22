use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::fixtures::Fixtures;
use crate::shims::SimWanState;
use crate::{Result, SimError};

const ALL_INTERFACES: &[&str] = &["ccmni0", "ccmni1", "ap0", "rndis0", "tailscale0"];
const MINIMAL_NET_STATS: &[&str] = &["rx_bytes", "tx_bytes", "rx_packets", "tx_packets"];

#[derive(Debug, Clone, Serialize)]
pub struct NetIfaceStatsSnapshot {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SysfsSnapshot {
    pub capacity: u8,
    pub status: String,
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub thermals: BTreeMap<String, i64>,
    pub net_stats: BTreeMap<String, NetIfaceStatsSnapshot>,
}

pub struct FakeSysfs;

impl FakeSysfs {
    pub fn populate(root: &Path, fixtures: &Fixtures) -> Result<()> {
        let s = &fixtures.sysfs;

        let bat_dir = root.join("class/power_supply/battery");
        fs::create_dir_all(&bat_dir)?;
        for (name, entry) in &s.power_supply_battery.entries {
            write_sysfs_file(&bat_dir.join(name), &entry.sample)?;
        }

        let chg_dir = root.join("devices/platform/charger");
        fs::create_dir_all(&chg_dir)?;
        for (name, entry) in &s.platform_charger.entries {
            write_sysfs_file(&chg_dir.join(name), &entry.sample)?;
        }

        let pbat_dir = root.join("devices/platform/battery");
        fs::create_dir_all(&pbat_dir)?;
        for (name, sample) in &s.platform_battery.entries {
            write_sysfs_file(&pbat_dir.join(name), sample)?;
        }

        for tz in &s.thermal_zones {
            let tz_dir = root.join(format!("class/thermal/thermal_zone{}", tz.zone));
            fs::create_dir_all(&tz_dir)?;
            write_sysfs_file(&tz_dir.join("type"), &tz.zone_type)?;
            write_sysfs_file(&tz_dir.join("temp"), &tz.temp_millic.to_string())?;
        }

        let mut ifaces: Vec<String> = s.net_statistics_interfaces.clone();
        for required in ALL_INTERFACES {
            if !ifaces.iter().any(|i| i == required) {
                ifaces.push((*required).to_string());
            }
        }
        for iface in ifaces {
            let stat_dir = root.join(format!("class/net/{iface}/statistics"));
            fs::create_dir_all(&stat_dir)?;
            for stat in &s.net_statistics_files {
                let init_val = match (iface.as_str(), stat.as_str()) {
                    ("ccmni1", "rx_bytes") => "1048576",
                    ("ccmni1", "tx_bytes") => "262144",
                    ("ccmni1", "rx_packets") => "1024",
                    ("ccmni1", "tx_packets") => "512",
                    _ => "0",
                };
                write_sysfs_file(&stat_dir.join(stat), init_val)?;
            }
        }

        let clmutt_dir = root.join("proc_thermal");
        fs::create_dir_all(&clmutt_dir)?;
        let proc_thermal_dir = root.join("proc/driver/thermal");
        fs::create_dir_all(&proc_thermal_dir)?;
        for (name, init_val) in [
            (
                "clmutt_cooler_lv",
                "cooler lv setting:\n[MUTT_LTE] = -1\n[MUTT_NR] = -1",
            ),
            ("clmutt_scg_off", "scg off: 0"),
            ("clmutt_ca_ctrl", "CA ctrl: 0"),
            (
                "clmutt_tx_pwr",
                "Reduce tx power: (unit: db)\n[MUTT_LTE] = 0\n[MUTT_NR] = 0",
            ),
            ("clmutt_pa_ctrl", "PA ctrl: 0"),
        ] {
            write_sysfs_file(&clmutt_dir.join(name), init_val)?;
            write_sysfs_file(&proc_thermal_dir.join(name), init_val)?;
        }

        let ppm_dir = root.join("proc/ppm");
        fs::create_dir_all(ppm_dir.join("policy"))?;
        write_sysfs_file(&ppm_dir.join("thermal_cur_power"), "3450")?;
        write_sysfs_file(&ppm_dir.join("policy/userlimit_max_cpu_freq"), "0 -1\n1 -1")?;

        let wlan_proc_dir = root.join("proc/net/wlan");
        fs::create_dir_all(&wlan_proc_dir)?;
        write_sysfs_file(&wlan_proc_dir.join("driver"), "")?;
        write_sysfs_file(&wlan_proc_dir.join("cfg"), "Ap2gBw 1\nAp5gBw 2")?;

        let iio_dir = root.join("bus/iio/devices/iio:device2");
        fs::create_dir_all(&iio_dir)?;
        for (k, v) in [
            ("in_voltage1_input", "5050000"),
            ("in_voltage3_input", "4200000"),
            ("in_voltage4_input", "4185000"),
            ("in_current5_input", "720000"),
            ("in_current6_input", "0"),
            ("in_temp8_input", "36200"),
        ] {
            write_sysfs_file(&iio_dir.join(k), v)?;
        }

        let tcpc_dir = root.join("class/tcpc/type_c_port0");
        let tcpc_dr = tcpc_dir.join("dual-role-type_c_port0");
        fs::create_dir_all(&tcpc_dr)?;
        write_sysfs_file(&tcpc_dir.join("pe_ready"), "1")?;
        write_sysfs_file(
            &tcpc_dir.join("caps_info"),
            "Remote Cap:\n0: 5000mV 3000mA\n1: 9000mV 2000mA\nLocal Cap:\n0: 5000mV 3000mA",
        )?;
        write_sysfs_file(&tcpc_dr.join("power_role"), "sink")?;
        write_sysfs_file(&tcpc_dr.join("data_role"), "device")?;
        write_sysfs_file(&tcpc_dr.join("mode"), "ufp")?;

        let usb_root = root.join("bus/usb/devices/usb1");
        let usb_root_if = root.join("bus/usb/devices/usb1:1.0");
        fs::create_dir_all(&usb_root)?;
        fs::create_dir_all(&usb_root_if)?;
        write_sysfs_file(&usb_root.join("idVendor"), "1d6b")?;
        write_sysfs_file(&usb_root.join("idProduct"), "0002")?;
        write_sysfs_file(&usb_root.join("product"), "xHCI Host Controller")?;
        write_sysfs_file(&usb_root.join("manufacturer"), "Linux")?;
        write_sysfs_file(&usb_root.join("speed"), "480")?;
        write_sysfs_file(&usb_root.join("bDeviceClass"), "09")?;
        write_sysfs_file(&usb_root.join("driver"), "usb")?;
        write_sysfs_file(&usb_root_if.join("driver"), "hub")?;

        for (led, val) in [
            ("mled", "12"),
            ("mt6360_5G", "12"),
            ("mt6360_green", "30"),
            ("mt6360_red", "12"),
            ("lcd-backlight", "102"),
        ] {
            let led_dir = root.join(format!("class/leds/{led}"));
            fs::create_dir_all(&led_dir)?;
            write_sysfs_file(&led_dir.join("brightness"), val)?;
        }

        for (policy, cur, max, avail) in [
            (0, "1200000", "2000000", "800000 1310000 1500000 2000000"),
            (6, "1800000", "2400000", "1140000 1540000 1800000 2400000"),
        ] {
            let pdir = root.join(format!("devices/system/cpu/cpufreq/policy{policy}"));
            fs::create_dir_all(&pdir)?;
            write_sysfs_file(&pdir.join("scaling_cur_freq"), cur)?;
            write_sysfs_file(&pdir.join("scaling_max_freq"), max)?;
            write_sysfs_file(&pdir.join("cpuinfo_max_freq"), max)?;
            write_sysfs_file(&pdir.join("scaling_available_frequencies"), avail)?;
        }

        Self::sync_wan_minimal(root, &SimWanState::default(), true)?;
        Ok(())
    }

    pub fn sync_wan_minimal(root: &Path, wan: &SimWanState, softap_enabled: bool) -> Result<()> {
        let usb_dir = root.join("class/dual_role_usb/dual-role-type_c_port0");
        fs::create_dir_all(&usb_dir)?;
        write_sysfs_file(&usb_dir.join("mode"), &wan.usb_role)?;

        write_link_state(root, "ap0", softap_enabled)?;
        write_link_state(root, "rndis0", wan.rndis_up)?;
        write_link_state(root, "wlan0", wan.wifi_wan_eligible())?;
        write_sysfs_file(&root.join("class/net/wlan0/address"), &wan.wifi_mac)?;
        ensure_stat_files(&root.join("class/net/wlan0/statistics"), MINIMAL_NET_STATS)?;

        let eth_dir = root.join("class/net/eth0");
        if wan.eth_plugged {
            ensure_stat_files(&eth_dir.join("statistics"), MINIMAL_NET_STATS)?;
            write_link_state(root, "eth0", wan.eth_carrier)?;
            write_sysfs_file(&eth_dir.join("address"), &wan.eth_mac)?;
            write_sysfs_file(&eth_dir.join("speed"), &wan.eth_speed_mbps.to_string())?;
            write_sysfs_file(&eth_dir.join("duplex"), &wan.eth_duplex)?;
        } else if eth_dir.exists() {
            fs::remove_dir_all(&eth_dir)?;
        }

        Ok(())
    }

    pub fn set_battery_capacity(root: &Path, capacity: u8) -> Result<()> {
        let bat_dir = root.join("class/power_supply/battery");
        write_sysfs_file(&bat_dir.join("capacity"), &capacity.min(100).to_string())?;
        let enable_sc = read_u64(&root.join("devices/platform/charger/enable_sc")).unwrap_or(0);
        let sc_tuisoc = read_u64(&root.join("devices/platform/charger/sc_tuisoc")).unwrap_or(80);
        if enable_sc == 1 && u64::from(capacity.min(100)) >= sc_tuisoc {
            write_sysfs_file(&bat_dir.join("status"), "Not charging")?;
        }
        refresh_uevent(root)
    }

    pub fn set_thermal_zones(
        root: &Path,
        fixtures: &Fixtures,
        zone_names: &[String],
        temp_millic: i64,
    ) -> Result<()> {
        for tz in &fixtures.sysfs.thermal_zones {
            if zone_names.iter().any(|z| z == &tz.zone_type) {
                let p = root.join(format!("class/thermal/thermal_zone{}/temp", tz.zone));
                write_sysfs_file(&p, &temp_millic.to_string())?;
            }
        }
        Ok(())
    }

    pub fn restore_thermals(root: &Path, fixtures: &Fixtures) -> Result<()> {
        for tz in &fixtures.sysfs.thermal_zones {
            let p = root.join(format!("class/thermal/thermal_zone{}/temp", tz.zone));
            write_sysfs_file(&p, &tz.temp_millic.to_string())?;
        }
        Ok(())
    }

    pub fn read_snapshot(root: &Path, fixtures: &Fixtures) -> SysfsSnapshot {
        let bat_dir = root.join("class/power_supply/battery");
        let chg_dir = root.join("devices/platform/charger");
        let capacity = read_u64(&bat_dir.join("capacity")).unwrap_or(100).min(100) as u8;
        let status = read_trimmed(&bat_dir.join("status")).unwrap_or_else(|| "Unknown".to_string());
        let enable_sc = read_u64(&chg_dir.join("enable_sc")).unwrap_or(0) != 0;
        let sc_tuisoc = read_u64(&chg_dir.join("sc_tuisoc"))
            .unwrap_or(80)
            .clamp(50, 100) as u8;

        let thermals = fixtures
            .sysfs
            .thermal_zones
            .iter()
            .map(|tz| {
                let p = root.join(format!("class/thermal/thermal_zone{}/temp", tz.zone));
                let temp = read_trimmed(&p)
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(tz.temp_millic);
                (tz.zone_type.clone(), temp)
            })
            .collect();

        let net_stats = ALL_INTERFACES
            .iter()
            .map(|iface| {
                let dir = root.join(format!("class/net/{iface}/statistics"));
                (
                    (*iface).to_string(),
                    NetIfaceStatsSnapshot {
                        rx_bytes: read_u64(&dir.join("rx_bytes")).unwrap_or(0),
                        tx_bytes: read_u64(&dir.join("tx_bytes")).unwrap_or(0),
                        rx_packets: read_u64(&dir.join("rx_packets")).unwrap_or(0),
                        tx_packets: read_u64(&dir.join("tx_packets")).unwrap_or(0),
                    },
                )
            })
            .collect();

        SysfsSnapshot {
            capacity,
            status,
            enable_sc,
            sc_tuisoc,
            thermals,
            net_stats,
        }
    }

    pub fn tick_once(root: &Path, net_delta_bytes: u64) -> Result<()> {
        Self::tick_once_with_cellular(root, net_delta_bytes, true)
    }

    pub fn tick_once_with_cellular(
        root: &Path,
        net_delta_bytes: u64,
        cellular_active: bool,
    ) -> Result<()> {
        for (idx, iface) in ALL_INTERFACES.iter().enumerate() {
            if !cellular_active && (*iface == "ccmni0" || *iface == "ccmni1") {
                continue;
            }
            let stat_dir = root.join(format!("class/net/{iface}/statistics"));
            if !stat_dir.exists() {
                continue;
            }
            let mult = (idx as u64) + 1;
            bump_counter(&stat_dir.join("rx_bytes"), net_delta_bytes * mult)?;
            bump_counter(&stat_dir.join("tx_bytes"), (net_delta_bytes / 2) * mult)?;
            bump_counter(&stat_dir.join("rx_packets"), 10 * mult)?;
            bump_counter(&stat_dir.join("tx_packets"), 6 * mult)?;
        }
        for (idx, iface) in ["wlan0", "eth0"].iter().enumerate() {
            let iface_dir = root.join(format!("class/net/{iface}"));
            let up = read_trimmed(&iface_dir.join("operstate")).is_some_and(|s| s == "up");
            let stat_dir = iface_dir.join("statistics");
            if up && stat_dir.exists() {
                let mult = (idx as u64) + 2;
                bump_counter(&stat_dir.join("rx_bytes"), net_delta_bytes * mult)?;
                bump_counter(&stat_dir.join("tx_bytes"), (net_delta_bytes / 2) * mult)?;
                bump_counter(&stat_dir.join("rx_packets"), 8 * mult)?;
                bump_counter(&stat_dir.join("tx_packets"), 5 * mult)?;
            }
        }

        let enable_sc = read_u64(&root.join("devices/platform/charger/enable_sc")).unwrap_or(0);
        let sc_tuisoc = read_u64(&root.join("devices/platform/charger/sc_tuisoc")).unwrap_or(80);
        let mut capacity =
            read_u64(&root.join("class/power_supply/battery/capacity")).unwrap_or(100);

        let valid_tuisoc = (50..=100).contains(&sc_tuisoc) && sc_tuisoc.is_multiple_of(5);
        let already_cutoff = enable_sc == 1 && valid_tuisoc && capacity >= sc_tuisoc;

        let bat_dir = root.join("class/power_supply/battery");
        let chg_dir = root.join("devices/platform/charger");
        if !already_cutoff && capacity < 100 {
            capacity += 1;
            write_sysfs_file(&bat_dir.join("capacity"), &capacity.to_string())?;
        }

        let cutoff_reached = enable_sc == 1 && valid_tuisoc && capacity >= sc_tuisoc;
        let (status, cur_now, chg1, inp) = if cutoff_reached {
            ("Not charging", "0", "4294967295", "0")
        } else {
            ("Charging", "180000", "1800", "1500")
        };
        write_sysfs_file(&bat_dir.join("status"), status)?;
        write_sysfs_file(&bat_dir.join("current_now"), cur_now)?;
        write_sysfs_file(&chg_dir.join("chg1_current"), chg1)?;
        write_sysfs_file(&chg_dir.join("input_current"), inp)?;

        refresh_uevent(root)
    }
}

fn refresh_uevent(root: &Path) -> Result<()> {
    let bat_dir = root.join("class/power_supply/battery");
    let get = |name: &str, default: &str| {
        read_trimmed(&bat_dir.join(name)).unwrap_or_else(|| default.to_string())
    };
    let uevent = format!(
        "POWER_SUPPLY_NAME=battery\n\
         POWER_SUPPLY_STATUS={}\n\
         POWER_SUPPLY_HEALTH=Good\n\
         POWER_SUPPLY_PRESENT=1\n\
         POWER_SUPPLY_TECHNOLOGY=Li-ion\n\
         POWER_SUPPLY_CYCLE_COUNT=7\n\
         POWER_SUPPLY_CAPACITY={}\n\
         POWER_SUPPLY_CURRENT_NOW={}\n\
         POWER_SUPPLY_CURRENT_AVG={}\n\
         POWER_SUPPLY_VOLTAGE_NOW={}\n\
         POWER_SUPPLY_CHARGE_FULL={}\n\
         POWER_SUPPLY_CHARGE_COUNTER={}\n\
         POWER_SUPPLY_TEMP={}\n\
         POWER_SUPPLY_CAPACITY_LEVEL=Full\n\
         POWER_SUPPLY_TIME_TO_FULL_NOW=0\n\
         POWER_SUPPLY_CHARGE_FULL_DESIGN={}",
        get("status", "Charging"),
        get("capacity", "100"),
        get("current_now", "-2400"),
        get("current_avg", "-21900"),
        get("voltage_now", "4371000"),
        get("charge_full", "2946000"),
        get("charge_full", "2946000"),
        get("temp", "322"),
        get("charge_full_design", "294000"),
    );
    write_sysfs_file(&bat_dir.join("uevent"), &uevent)
}

fn write_sysfs_file(path: &Path, content: &str) -> Result<()> {
    fs::write(path, format!("{content}\n")).map_err(SimError::from)
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_u64(path: &Path) -> Option<u64> {
    read_trimmed(path).and_then(|s| s.parse::<u64>().ok())
}

fn bump_counter(path: &Path, delta: u64) -> Result<()> {
    let cur = read_u64(path).unwrap_or(0);
    write_sysfs_file(path, &(cur.saturating_add(delta)).to_string())
}

fn write_link_state(root: &Path, iface: &str, up: bool) -> Result<()> {
    let dir = root.join(format!("class/net/{iface}"));
    fs::create_dir_all(&dir)?;
    write_sysfs_file(&dir.join("operstate"), if up { "up" } else { "down" })?;
    write_sysfs_file(&dir.join("carrier"), if up { "1" } else { "0" })?;
    write_sysfs_file(&dir.join("flags"), if up { "0x1003" } else { "0x1002" })
}

fn ensure_stat_files(dir: &Path, names: &[&str]) -> Result<()> {
    fs::create_dir_all(dir)?;
    for name in names {
        let path = dir.join(name);
        if !path.exists() {
            write_sysfs_file(&path, "0")?;
        }
    }
    Ok(())
}
