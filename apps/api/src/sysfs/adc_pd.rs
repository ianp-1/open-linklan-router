use std::path::Path;

use serde::{Deserialize, Serialize};

pub use crate::types::{Mt6360AdcTelemetry, UsbPdPdo, UsbPdPdoType, UsbPdStatus};

use super::{read_i64_stack, read_stack_trimmed, read_trimmed, read_u32_stack};

const IIO_MT6360_REL: &str = "bus/iio/devices/iio:device2";
const TCPC_PORT0_REL: &str = "class/tcpc/type_c_port0";
const UNDERPOWERED_AICR_MAX_MA: u32 = 550;
const UNDERPOWERED_IBUS_MIN_MA: i32 = 350;
const UNDERPOWERED_IBUS_MAX_MA: i32 = 550;
const REMOTE_SRC_HIGH_CURRENT_MA: u32 = 900;
const VBUS_ATTACHED_MV: u32 = 3000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PowerHardwareTelemetry {
    pub adc: Mt6360AdcTelemetry,
    pub usb_pd: UsbPdStatus,
}

pub fn read_mt6360_adc(sysfs_root: &Path) -> Mt6360AdcTelemetry {
    let mut p = sysfs_root.join(IIO_MT6360_REL);
    p.push("in_voltage1_input");
    let vbus_uv = read_i64_stack(&p);
    p.set_file_name("in_voltage3_input");
    let vsys_uv = read_i64_stack(&p);
    p.set_file_name("in_voltage4_input");
    let vbat_uv = read_i64_stack(&p);
    p.set_file_name("in_current5_input");
    let ibus_ua = read_i64_stack(&p);
    p.set_file_name("in_current6_input");
    let ibat_ua = read_i64_stack(&p);
    p.set_file_name("in_temp8_input");
    let temp_raw = read_i64_stack(&p);

    let available = vbus_uv.is_some()
        || vsys_uv.is_some()
        || vbat_uv.is_some()
        || ibus_ua.is_some()
        || ibat_ua.is_some()
        || temp_raw.is_some();

    if !available {
        return Mt6360AdcTelemetry::default();
    }

    let vbus_uv = vbus_uv.unwrap_or(0).max(0);
    let vsys_uv = vsys_uv.unwrap_or(0).max(0);
    let mut vbat_uv = vbat_uv.unwrap_or(0).max(0);
    let ibus_ua = ibus_ua.unwrap_or(0);
    let mut ibat_ua = ibat_ua.unwrap_or(0);

    // MT6360 IIO IBAT reads 0 when the charger FET is off (discharging or Smart Cap draining);
    // fall back to the battery fuel gauge so device draw stays accurate.
    if ibat_ua == 0 {
        let mut bat = sysfs_root.join("class/power_supply/battery/current_now");
        if let Some(fg_ua) = read_i64_stack(&bat).filter(|&v| v != 0) {
            ibat_ua = fg_ua;
            if vbat_uv == 0 {
                bat.set_file_name("voltage_now");
                vbat_uv = read_i64_stack(&bat).unwrap_or(0).max(0);
            }
        }
    }

    let vbus_mv = (vbus_uv / 1000) as u32;
    let vsys_mv = (vsys_uv / 1000) as u32;
    let vbat_mv = (vbat_uv / 1000) as u32;
    let ibus_ma = (ibus_ua / 1000) as i32;
    let ibat_ma = (ibat_ua / 1000) as i32;

    let vbus_attached = vbus_mv >= VBUS_ATTACHED_MV && ibus_ua > 0;
    let vbus_w = if vbus_attached {
        round3((vbus_uv as f64 / 1_000_000.0) * (ibus_ua as f64 / 1_000_000.0))
    } else {
        0.0
    };
    let battery_w = round3((vbat_uv as f64 / 1_000_000.0) * (ibat_ua as f64 / 1_000_000.0));
    let router_w = if vbus_attached {
        round3((vbus_w - battery_w).max(0.0))
    } else if battery_w < 0.0 {
        round3(-battery_w)
    } else {
        0.0
    };

    Mt6360AdcTelemetry {
        available: true,
        vbus_mv,
        vsys_mv,
        vbat_mv,
        ibus_ma,
        ibat_ma,
        vbus_watts: vbus_w,
        battery_watts: battery_w,
        router_watts: router_w,
        temp_jc_c: temp_raw.map(normalize_temp_jc_c),
    }
}

pub fn read_usb_pd(sysfs_root: &Path, adc: Option<&Mt6360AdcTelemetry>) -> UsbPdStatus {
    let mut port_p = sysfs_root.join(TCPC_PORT0_REL);
    let mut dr_p = port_p.join("dual-role-type_c_port0/power_role");

    port_p.push("pe_ready");
    let mut pe_buf = [0u8; 64];
    let pe_ready_raw = read_stack_trimmed(&port_p, &mut pe_buf);
    port_p.set_file_name("caps_info");
    let caps_raw = read_trimmed(&port_p);
    port_p.set_file_name("power_role");
    let power_role = read_trimmed(&dr_p).or_else(|| read_trimmed(&port_p));
    dr_p.set_file_name("data_role");
    port_p.set_file_name("data_role");
    let data_role = read_trimmed(&dr_p).or_else(|| read_trimmed(&port_p));
    dr_p.set_file_name("mode");
    port_p.set_file_name("mode");
    let mode = read_trimmed(&dr_p).or_else(|| read_trimmed(&port_p));

    let available = pe_ready_raw.is_some()
        || caps_raw.is_some()
        || power_role.is_some()
        || data_role.is_some()
        || mode.is_some();

    let pe_ready = pe_ready_raw.is_some_and(|s| matches!(s, "1" | "true" | "yes" | "on"));

    let (remote_src_pdos, local_pdos) =
        caps_raw.as_deref().map(parse_caps_info).unwrap_or_default();

    let max_remote_src_ma = remote_src_pdos.iter().map(|p| p.max_ma).max().unwrap_or(0);
    let max_remote_src_watts = remote_src_pdos
        .iter()
        .map(|p| p.max_watts)
        .fold(0.0_f64, f64::max);

    let aicr_ma = read_aicr_ma(sysfs_root);
    let (underpowered_hub, underpowered_hub_reason) =
        detect_underpowered_hub(adc, aicr_ma, max_remote_src_ma);

    UsbPdStatus {
        available,
        pe_ready,
        power_role: power_role.unwrap_or_else(|| "unknown".to_string()),
        data_role: data_role.unwrap_or_else(|| "unknown".to_string()),
        mode: mode.unwrap_or_else(|| "unknown".to_string()),
        aicr_ma,
        remote_src_pdos,
        local_pdos,
        max_remote_src_ma,
        max_remote_src_watts: round3(max_remote_src_watts),
        underpowered_hub,
        underpowered_hub_reason,
    }
}

pub fn read_power_hardware_telemetry(sysfs_root: &Path) -> PowerHardwareTelemetry {
    let adc = read_mt6360_adc(sysfs_root);
    let usb_pd = read_usb_pd(sysfs_root, Some(&adc));
    PowerHardwareTelemetry { adc, usb_pd }
}

#[inline]
fn find_ascii_ci(haystack: &str, needle_lower: &[u8]) -> Option<usize> {
    let hb = haystack.as_bytes();
    let nlen = needle_lower.len();
    if nlen == 0 {
        return Some(0);
    }
    if nlen > hb.len() {
        return None;
    }
    let first = needle_lower[0];
    let first_upper = first.to_ascii_uppercase();
    let end = hb.len() - nlen + 1;
    let mut i = 0usize;
    while i < end {
        let b = hb[i];
        if (b == first || b == first_upper)
            && hb[i + 1..i + nlen].eq_ignore_ascii_case(&needle_lower[1..])
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline]
fn starts_with_ascii_ci(haystack: &str, prefix: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    hb.len() >= prefix.len() && hb[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Parses MediaTek TCPC `/sys/class/tcpc/type_c_port0/caps_info` text into
/// `(remote_src_pdos, local_pdos)`.
pub fn parse_caps_info(raw: &str) -> (Vec<UsbPdPdo>, Vec<UsbPdPdo>) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Remote,
        Local,
    }

    let mut section = Section::Remote;
    let mut remote = Vec::new();
    let mut local = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if (find_ascii_ci(trimmed, b"local").is_some()
            && (find_ascii_ci(trimmed, b"cap").is_some()
                || find_ascii_ci(trimmed, b"sink").is_some()))
            || starts_with_ascii_ci(trimmed, b"local_sink")
        {
            section = Section::Local;
            if find_ascii_ci(trimmed, b"mv").is_none() {
                continue;
            }
        } else if (find_ascii_ci(trimmed, b"remote").is_some()
            && (find_ascii_ci(trimmed, b"cap").is_some()
                || find_ascii_ci(trimmed, b"src").is_some()))
            || starts_with_ascii_ci(trimmed, b"remote_src")
        {
            section = Section::Remote;
            if find_ascii_ci(trimmed, b"mv").is_none() {
                continue;
            }
        }

        if let Some(mut pdo) = parse_pdo_line(trimmed) {
            let list = match section {
                Section::Remote => &mut remote,
                Section::Local => &mut local,
            };
            if pdo.index == 0 && !list.is_empty() {
                pdo.index = list.len() as u8;
            }
            list.push(pdo);
        }
    }

    (remote, local)
}

fn parse_pdo_line(line: &str) -> Option<UsbPdPdo> {
    let mv_pos = find_ascii_ci(line, b"mv")?;
    let ma_pos = find_ascii_ci(line, b"ma")?;

    let pdo_type =
        if find_ascii_ci(line, b"apdo").is_some() || find_ascii_ci(line, b"pps").is_some() {
            UsbPdPdoType::Pps
        } else if find_ascii_ci(line, b"var").is_some() {
            UsbPdPdoType::Variable
        } else if find_ascii_ci(line, b"bat").is_some() {
            UsbPdPdoType::Battery
        } else {
            UsbPdPdoType::Fixed
        };

    let index = extract_leading_index(line).unwrap_or(0);
    let (min_mv, max_mv) = extract_mv_range(line, mv_pos)?;
    let max_ma = trailing_u32(&line[..ma_pos])?;
    if max_mv == 0 || max_ma == 0 {
        return None;
    }
    let max_watts = round3((max_mv as f64 * max_ma as f64) / 1_000_000.0);

    Some(UsbPdPdo {
        index,
        pdo_type,
        min_mv,
        max_mv,
        max_ma,
        max_watts,
    })
}

fn extract_leading_index(line: &str) -> Option<u8> {
    let s = line.trim_start();
    if let Some(rest) = s.strip_prefix('[') {
        let end = rest.find(']')?;
        return rest[..end].trim().parse::<u8>().ok();
    }
    let digit_end = s.bytes().take_while(u8::is_ascii_digit).count();
    if digit_end > 0 && s[digit_end..].trim_start().starts_with(':') {
        return s[..digit_end].parse::<u8>().ok();
    }
    None
}

fn extract_mv_range(line: &str, mv_pos: usize) -> Option<(u32, u32)> {
    // Match either "3300-11000mv" / "3300~11000mv" / "3300mv ~ 11000mv" or "5000mv".
    let before_first = &line[..mv_pos];
    let first_num = trailing_u32(before_first)?;

    // Check for range separator directly before first_num (e.g. "3300-11000mv").
    let prefix = before_first.trim_end();
    let first_digits_len = prefix.bytes().rev().take_while(u8::is_ascii_digit).count();
    let before_num = prefix[..prefix.len().saturating_sub(first_digits_len)].trim_end();
    if before_num.ends_with('-') || before_num.ends_with('~') {
        let lo_part = before_num.trim_end_matches(['-', '~', ' ']);
        if let Some(lo) = trailing_u32(lo_part) {
            return Some((lo.min(first_num), lo.max(first_num)));
        }
    }

    // Check for second "mv" after a range separator (e.g. "3300mv ~ 11000mv").
    let after_first = &line[mv_pos + 2..];
    if let Some(second_mv_pos) = find_ascii_ci(after_first, b"mv") {
        let between = &after_first[..second_mv_pos];
        if between.contains('~') || between.contains('-') {
            if let Some(second_num) = trailing_u32(between) {
                return Some((first_num.min(second_num), first_num.max(second_num)));
            }
        }
    }

    Some((first_num, first_num))
}

#[inline]
fn trailing_u32(s: &str) -> Option<u32> {
    let trimmed = s.trim_end();
    let digits_len = trimmed.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    trimmed[trimmed.len() - digits_len..].parse::<u32>().ok()
}

fn read_aicr_ma(sysfs_root: &Path) -> Option<u32> {
    // Check power_supply input_current_limit first (uA on Linux power_supply),
    // then MTK platform charger input_current (skipping u32::MAX sentinel).
    let mut p = sysfs_root.join("class/power_supply/mt6360-chg/input_current_limit");
    for (idx, rel) in [
        "",
        "class/power_supply/usb/input_current_limit",
        "devices/platform/charger/input_current",
    ]
    .into_iter()
    .enumerate()
    {
        if idx > 0 {
            p = sysfs_root.join(rel);
        }
        let Some(raw) = read_u32_stack(&p) else {
            continue;
        };
        if raw == 0 || raw == u32::MAX {
            continue;
        }
        let ma = if raw >= 100_000 { raw / 1000 } else { raw };
        if ma > 0 {
            return Some(ma);
        }
    }
    None
}

fn detect_underpowered_hub(
    adc: Option<&Mt6360AdcTelemetry>,
    aicr_ma: Option<u32>,
    max_remote_src_ma: u32,
) -> (bool, Option<String>) {
    let vbus_attached = adc.map(|a| a.vbus_mv >= VBUS_ATTACHED_MV).unwrap_or(true);
    if !vbus_attached {
        return (false, None);
    }

    if let Some(aicr) = aicr_ma {
        if aicr <= UNDERPOWERED_AICR_MAX_MA {
            return (
                true,
                Some(format!(
                    "Underpowered 500mA Hub detected (AICR={aicr} mA); use a USB-PD charger for sustained 5G load"
                )),
            );
        }
    }

    if let Some(a) = adc {
        if a.available
            && (UNDERPOWERED_IBUS_MIN_MA..=UNDERPOWERED_IBUS_MAX_MA).contains(&a.ibus_ma)
            && max_remote_src_ma >= REMOTE_SRC_HIGH_CURRENT_MA
        {
            return (
                true,
                Some(format!(
                    "Underpowered 500mA Hub detected (IBUS={} mA while remote source advertises {} mA)",
                    a.ibus_ma, max_remote_src_ma
                )),
            );
        }
    }

    (false, None)
}

fn normalize_temp_jc_c(raw: i64) -> f64 {
    if raw.abs() >= 1000 {
        round3(raw as f64 / 1000.0)
    } else if raw.abs() >= 200 {
        round3(raw as f64 / 10.0)
    } else {
        raw as f64
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    #[test]
    fn reads_mt6360_adc_and_computes_true_router_watts_when_capped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (rel, val) in [
            ("bus/iio/devices/iio:device2/in_voltage1_input", "9000000"),
            ("bus/iio/devices/iio:device2/in_voltage3_input", "4050000"),
            ("bus/iio/devices/iio:device2/in_voltage4_input", "3960000"),
            ("bus/iio/devices/iio:device2/in_current5_input", "420000"),
            ("bus/iio/devices/iio:device2/in_current6_input", "0"),
            ("bus/iio/devices/iio:device2/in_temp8_input", "38500"),
        ] {
            write_node(root, rel, val);
        }

        let adc = read_mt6360_adc(root);
        assert!(adc.available);
        assert_eq!(adc.vbus_mv, 9000);
        assert_eq!(adc.vsys_mv, 4050);
        assert_eq!(adc.vbat_mv, 3960);
        assert_eq!(adc.ibus_ma, 420);
        assert_eq!(adc.ibat_ma, 0);
        assert_eq!(adc.vbus_watts, 3.78);
        assert_eq!(adc.battery_watts, 0.0);
        assert_eq!(adc.router_watts, 3.78);
        assert_eq!(adc.temp_jc_c, Some(38.5));

        // Unplugged on battery: router_watts falls back to |VBAT * IBAT|.
        write_node(root, "bus/iio/devices/iio:device2/in_voltage1_input", "0");
        write_node(root, "bus/iio/devices/iio:device2/in_current5_input", "0");
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_current6_input",
            "-850000",
        );
        let on_bat = read_mt6360_adc(root);
        assert_eq!(on_bat.router_watts, 3.366);
        assert_eq!(on_bat.battery_watts, -3.366);
    }

    #[test]
    fn separates_device_draw_from_battery_charging_and_falls_back_to_fuel_gauge() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // 1. Actively charging on USB-C PD: 9V * 1.44A = 12.96W input, 4.0V * +2.4A = 9.6W charging -> 3.36W device draw.
        for (rel, val) in [
            ("bus/iio/devices/iio:device2/in_voltage1_input", "9000000"),
            ("bus/iio/devices/iio:device2/in_voltage3_input", "4080000"),
            ("bus/iio/devices/iio:device2/in_voltage4_input", "4000000"),
            ("bus/iio/devices/iio:device2/in_current5_input", "1440000"),
            ("bus/iio/devices/iio:device2/in_current6_input", "2400000"),
        ] {
            write_node(root, rel, val);
        }
        let charging = read_mt6360_adc(root);
        assert_eq!(charging.vbus_watts, 12.96);
        assert_eq!(charging.battery_watts, 9.6);
        assert_eq!(charging.router_watts, 3.36);

        // 2. Underpowered hub: 5V * 0.48A = 2.4W input while battery discharges -350mA @ 3.8V (-1.33W) -> 3.73W total draw.
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_voltage1_input",
            "5000000",
        );
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_voltage4_input",
            "3800000",
        );
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_current5_input",
            "480000",
        );
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_current6_input",
            "-350000",
        );
        let underpowered = read_mt6360_adc(root);
        assert_eq!(underpowered.vbus_watts, 2.4);
        assert_eq!(underpowered.battery_watts, -1.33);
        assert_eq!(underpowered.router_watts, 3.73);

        // 3. Capped / Desk mode draining down to target: VBUS=5.09V, IBUS=0, MT6360 IBAT=0,
        //    fuel gauge current_now=-720mA @ 3.85V -> 2.772W real device draw (not 0.0W).
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_voltage1_input",
            "5090000",
        );
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_voltage4_input",
            "3850000",
        );
        write_node(root, "bus/iio/devices/iio:device2/in_current5_input", "0");
        write_node(root, "bus/iio/devices/iio:device2/in_current6_input", "0");
        write_node(root, "class/power_supply/battery/voltage_now", "3850000");
        write_node(root, "class/power_supply/battery/current_now", "-720000");
        let capped_drain = read_mt6360_adc(root);
        assert_eq!(capped_drain.vbus_watts, 0.0);
        assert_eq!(capped_drain.ibat_ma, -720);
        assert_eq!(capped_drain.battery_watts, -2.772);
        assert_eq!(capped_drain.router_watts, 2.772);
    }

    #[test]
    fn parses_tcpc_pd_caps_and_detects_underpowered_500ma_hub() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let caps = "\
Local Power Capabilities:
0: 5000mV, 2000mA
Remote Power Capabilities:
0: 5000mV, 3000mA
1: 9000mV, 2000mA
2: APDO 3300-11000mV, 3000mA
";
        for (rel, val) in [
            ("bus/iio/devices/iio:device2/in_voltage1_input", "5000000"),
            ("bus/iio/devices/iio:device2/in_current5_input", "495000"),
            ("class/tcpc/type_c_port0/pe_ready", "1"),
            ("class/tcpc/type_c_port0/caps_info", caps),
            (
                "class/tcpc/type_c_port0/dual-role-type_c_port0/power_role",
                "sink",
            ),
            (
                "class/tcpc/type_c_port0/dual-role-type_c_port0/data_role",
                "device",
            ),
            ("class/tcpc/type_c_port0/dual-role-type_c_port0/mode", "ufp"),
            ("devices/platform/charger/input_current", "4294967295"),
        ] {
            write_node(root, rel, val);
        }

        let hw = read_power_hardware_telemetry(root);
        assert!(hw.usb_pd.available);
        assert!(hw.usb_pd.pe_ready);
        assert_eq!(hw.usb_pd.power_role, "sink");
        assert_eq!(hw.usb_pd.data_role, "device");
        assert_eq!(hw.usb_pd.mode, "ufp");
        assert_eq!(hw.usb_pd.local_pdos.len(), 1);
        assert_eq!(hw.usb_pd.remote_src_pdos.len(), 3);
        assert_eq!(hw.usb_pd.remote_src_pdos[2].pdo_type, UsbPdPdoType::Pps);
        assert_eq!(hw.usb_pd.remote_src_pdos[2].min_mv, 3300);
        assert_eq!(hw.usb_pd.remote_src_pdos[2].max_mv, 11000);
        assert_eq!(hw.usb_pd.max_remote_src_ma, 3000);
        assert_eq!(hw.usb_pd.max_remote_src_watts, 33.0);
        assert!(hw.usb_pd.underpowered_hub);
        assert!(hw.usb_pd.underpowered_hub_reason.is_some());

        // High IBUS + healthy PD clears the underpowered warning.
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_current5_input",
            "1500000",
        );
        let healthy = read_power_hardware_telemetry(root);
        assert!(!healthy.usb_pd.underpowered_hub);

        // Explicit AICR=500mA triggers underpowered warning even with low draw.
        write_node(root, "class/power_supply/usb/input_current_limit", "500000");
        write_node(
            root,
            "bus/iio/devices/iio:device2/in_current5_input",
            "200000",
        );
        let aicr_limited = read_power_hardware_telemetry(root);
        assert!(aicr_limited.usb_pd.underpowered_hub);
        assert_eq!(aicr_limited.usb_pd.aicr_ma, Some(500));
    }
}
