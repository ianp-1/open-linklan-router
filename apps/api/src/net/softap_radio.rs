use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use crate::error::{AppError, AppResult};
use crate::redact::LogRedactor;
use crate::shim_exec::BinRunner;
use crate::types::{
    SoftApBand, SoftApChannelWidth, SoftApConfig, SoftApHwMode, SoftApSecurityType, SoftApTxPower,
    SoftApUpdateRequest,
};

use super::firewall;
use super::util::read_trimmed;

pub const AP_ISOLATE_CHAIN: &str = "LINKLAN_AP_ISOLATE";
pub const BOOTSTUB_SOFTAP_ACTION: &str = "com.openlinklan.bootstub.ACTION_SET_SOFTAP";
pub const BOOTSTUB_RECEIVER: &str = "com.openlinklan.bootstub/.ControlReceiver";
pub const ALLOWED_AUTO_SHUTDOWN_MINUTES: &[u16] = &[0, 10, 20, 30, 60, 120];
const ALLOWED_5GHZ_CHANNELS: &[u16] = &[36, 40, 44, 48, 149, 153, 157, 161];

pub fn default_softap_config() -> SoftApConfig {
    SoftApConfig {
        enabled: false,
        ssid: String::new(),
        passphrase_masked: String::new(),
        passphrase: String::new(),
        band: SoftApBand::FiveGhz,
        channel: 149,
        hidden: false,
        max_clients: 16,
        security_type: SoftApSecurityType::Wpa2,
        ap_isolate: false,
        auto_shutdown_minutes: 0,
        tx_power: SoftApTxPower::Normal,
        tx_power_supported: false,
        tx_power_dbm: None,
        channel_width: SoftApChannelWidth::Auto,
        hw_mode: SoftApHwMode::Auto,
        country_code: None,
        bandwidth_80mhz: Some(true),
        auto_country: Some(true),
    }
}

pub fn mask_softap_passphrase(pass: &str) -> String {
    if pass.is_empty() {
        String::new()
    } else {
        LogRedactor::mask_passphrase(pass)
    }
}

pub fn band_str(band: SoftApBand) -> &'static str {
    match band {
        SoftApBand::FiveGhz => "5ghz",
        SoftApBand::TwoFourGhz => "2.4ghz",
        SoftApBand::Dual => "dual",
    }
}

pub fn security_type_str(sec: SoftApSecurityType) -> &'static str {
    match sec {
        SoftApSecurityType::Open => "open",
        SoftApSecurityType::Wpa2 => "wpa2",
        SoftApSecurityType::Wpa3 => "wpa3",
        SoftApSecurityType::Wpa2Wpa3 => "wpa2_wpa3",
    }
}

fn is_valid_passphrase(s: &str) -> bool {
    (8..=63).contains(&s.len()) && s.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

fn is_valid_channel_for_band(band: SoftApBand, channel: u16) -> bool {
    channel == 0
        || match band {
            SoftApBand::TwoFourGhz => (1..=13).contains(&channel),
            SoftApBand::FiveGhz => ALLOWED_5GHZ_CHANNELS.contains(&channel),
            SoftApBand::Dual => {
                (1..=13).contains(&channel) || ALLOWED_5GHZ_CHANNELS.contains(&channel)
            }
        }
}

pub fn validate_softap_update(
    req: &SoftApUpdateRequest,
    existing: &SoftApConfig,
    tx_power_supported: bool,
) -> AppResult<SoftApConfig> {
    let ssid = req.ssid.trim().to_string();
    if ssid.is_empty() || ssid.len() > 32 {
        return Err(AppError::bad_request("ssid must be 1..=32 bytes"));
    }

    let security_type = req.security_type.unwrap_or(existing.security_type);
    let passphrase = if security_type == SoftApSecurityType::Open {
        String::new()
    } else {
        match req.passphrase.as_deref() {
            None | Some("") => {
                if !is_valid_passphrase(&existing.passphrase) {
                    return Err(AppError::bad_request(
                        "passphrase required (8..=63 printable ASCII chars) for non-open security",
                    ));
                }
                existing.passphrase.clone()
            }
            Some(p) => {
                if !is_valid_passphrase(p) {
                    return Err(AppError::bad_request(
                        "passphrase must be 8..=63 printable ASCII chars",
                    ));
                }
                p.to_string()
            }
        }
    };

    if !is_valid_channel_for_band(req.band, req.channel) {
        return Err(AppError::bad_request(format!(
            "channel {} is not valid for band {}",
            req.channel,
            band_str(req.band)
        )));
    }
    if req.max_clients == 0 || req.max_clients > 32 {
        return Err(AppError::bad_request("max_clients must be 1..=32"));
    }

    let auto_shutdown_minutes = req
        .auto_shutdown_minutes
        .unwrap_or(existing.auto_shutdown_minutes);
    if !ALLOWED_AUTO_SHUTDOWN_MINUTES.contains(&auto_shutdown_minutes) {
        return Err(AppError::bad_request(
            "auto_shutdown_minutes must be one of 0, 10, 20, 30, 60, 120",
        ));
    }

    let channel_width = match (req.channel_width, req.bandwidth_80mhz) {
        (Some(w), _) => w,
        (None, Some(true)) => SoftApChannelWidth::Mhz80,
        (None, Some(false)) => SoftApChannelWidth::Mhz40,
        (None, None) => existing.channel_width,
    };
    if req.band == SoftApBand::TwoFourGhz && channel_width == SoftApChannelWidth::Mhz80 {
        return Err(AppError::bad_request(
            "80mhz channel_width is not supported on 2.4ghz",
        ));
    }

    let hw_mode = req.hw_mode.unwrap_or(existing.hw_mode);
    if req.band == SoftApBand::TwoFourGhz && hw_mode == SoftApHwMode::Mode11ac {
        return Err(AppError::bad_request(
            "11ac hw_mode is not supported on 2.4ghz",
        ));
    }

    let country_code = match req.country_code.as_deref() {
        None => existing.country_code.clone(),
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_uppercase()) {
                Some(trimmed.to_string())
            } else {
                return Err(AppError::bad_request(
                    "country_code must be 2 uppercase ASCII letters (ISO 3166-1 alpha-2)",
                ));
            }
        }
    };

    // Runtime TX power uses MT6635 RAM-only `/proc/net/wlan/driver` (`SET_PWR_CTRL _G_Scenario`),
    // never touching `/mnt/vendor/nvdata`.
    let tx_power = if tx_power_supported {
        req.tx_power.unwrap_or(existing.tx_power)
    } else {
        existing.tx_power
    };
    let tx_power_dbm = effective_tx_power_dbm(tx_power, tx_power_supported, existing.tx_power_dbm);

    Ok(SoftApConfig {
        enabled: req.enabled.unwrap_or(true),
        ssid,
        passphrase_masked: mask_softap_passphrase(&passphrase),
        passphrase,
        band: req.band,
        channel: req.channel,
        hidden: req.hidden,
        max_clients: req.max_clients,
        security_type,
        ap_isolate: req.ap_isolate.unwrap_or(existing.ap_isolate),
        auto_shutdown_minutes,
        tx_power,
        tx_power_supported,
        tx_power_dbm,
        channel_width,
        hw_mode,
        country_code,
        bandwidth_80mhz: Some(
            matches!(req.band, SoftApBand::FiveGhz | SoftApBand::Dual)
                && matches!(
                    channel_width,
                    SoftApChannelWidth::Mhz80 | SoftApChannelWidth::Auto
                ),
        ),
        auto_country: req.auto_country.or(existing.auto_country).or(Some(true)),
    })
}

pub fn apply_softap_xml(cfg: &mut SoftApConfig, xml: &str) {
    if let Some(ssid) = extract_xml_string(xml, "SSID") {
        cfg.ssid = ssid;
    }
    let xml_pass = extract_xml_string(xml, "Passphrase");
    if let Some(pass) = xml_pass.as_deref() {
        cfg.passphrase_masked = mask_softap_passphrase(pass);
        cfg.passphrase = pass.to_string();
    }
    if let Some(sec) = extract_xml_i64(xml, "SecurityType") {
        cfg.security_type = match sec {
            0 => SoftApSecurityType::Open,
            1 => SoftApSecurityType::Wpa2,
            2 => SoftApSecurityType::Wpa2Wpa3,
            3 => SoftApSecurityType::Wpa3,
            _ => cfg.security_type,
        };
        if sec == 0 && xml_pass.is_none() {
            cfg.passphrase.clear();
            cfg.passphrase_masked.clear();
        }
    }
    if let Some(ch) = extract_xml_i64(xml, "Channel") {
        cfg.channel = ch.clamp(0, u16::MAX as i64) as u16;
    }
    if let Some(max) = extract_xml_i64(xml, "MaxNumberOfClients") {
        cfg.max_clients = max.clamp(1, 32) as u8;
    }
    if let Some(hidden) =
        extract_xml_attr(xml, "boolean", "HiddenSSID").and_then(|v| v.parse().ok())
    {
        cfg.hidden = hidden;
    }
    if let Some(band) = extract_xml_i64(xml, "ApBand") {
        cfg.band = match band {
            1 => SoftApBand::TwoFourGhz,
            2 => SoftApBand::FiveGhz,
            _ => SoftApBand::Dual,
        };
    }
    let auto_enabled =
        extract_xml_attr(xml, "boolean", "AutoShutdownEnabled").and_then(|v| v.parse().ok());
    let timeout_ms = extract_xml_i64(xml, "ShutdownTimeoutMillis");
    match (auto_enabled, timeout_ms) {
        (Some(false), _) => cfg.auto_shutdown_minutes = 0,
        (Some(true) | None, Some(ms)) if ms > 0 => {
            cfg.auto_shutdown_minutes = (ms / 60_000).clamp(0, u16::MAX as i64) as u16;
        }
        _ => {}
    }
}

pub fn apply_hostapd_status(cfg: &mut SoftApConfig, status: &str) -> bool {
    let mut saw_state = false;
    for (k, v) in status.lines().filter_map(|l| l.split_once('=')) {
        let val = v.trim();
        match k.trim() {
            "state" => {
                cfg.enabled = val.eq_ignore_ascii_case("ENABLED");
                saw_state = true;
            }
            "ssid[0]" if !val.is_empty() => cfg.ssid = val.to_string(),
            "channel" => {
                if let Ok(ch) = val.parse::<u16>() {
                    cfg.channel = ch;
                    cfg.band = if ch > 14 {
                        SoftApBand::FiveGhz
                    } else {
                        SoftApBand::TwoFourGhz
                    };
                }
            }
            "max_txpower" => {
                if let Ok(dbm) = val.parse::<i32>() {
                    cfg.tx_power_dbm = Some(dbm);
                }
            }
            _ => {}
        }
    }
    saw_state
}

fn extract_xml_string(xml: &str, name: &str) -> Option<String> {
    let needle = format!("<string name=\"{name}\">");
    let start = xml.find(&needle)? + needle.len();
    Some(xml[start..start + xml[start..].find("</string>")?].to_string())
}

fn extract_xml_attr<'a>(xml: &'a str, tag: &str, name: &str) -> Option<&'a str> {
    let needle = format!("<{tag} name=\"{name}\" value=\"");
    let start = xml.find(&needle)? + needle.len();
    Some(&xml[start..start + xml[start..].find('"')?])
}

fn extract_xml_i64(xml: &str, name: &str) -> Option<i64> {
    ["int", "long"]
        .into_iter()
        .find_map(|tag| extract_xml_attr(xml, tag, name)?.parse().ok())
}

pub fn mt6635_wlan_cfg_entries(
    band: SoftApBand,
    width: SoftApChannelWidth,
    hw_mode: SoftApHwMode,
) -> Vec<(&'static str, &'static str)> {
    let mut entries = Vec::with_capacity(5);
    if matches!(band, SoftApBand::TwoFourGhz | SoftApBand::Dual) {
        let bw2g = if width == SoftApChannelWidth::Mhz20 {
            "0"
        } else {
            "1"
        };
        entries.push(("Ap2gBw", bw2g));
    }
    if matches!(band, SoftApBand::FiveGhz | SoftApBand::Dual) {
        let bw5g = match width {
            SoftApChannelWidth::Mhz20 => "0",
            SoftApChannelWidth::Mhz40 => "1",
            SoftApChannelWidth::Mhz80 | SoftApChannelWidth::Auto => "2",
        };
        entries.push(("Ap5gBw", bw5g));
    }
    let (ht, vht, he) = match hw_mode {
        SoftApHwMode::Mode11n => ("1", "0", "0"),
        SoftApHwMode::Mode11ac => ("1", "1", "0"),
        SoftApHwMode::Mode11ax | SoftApHwMode::Auto => ("1", "1", "1"),
    };
    entries.extend([("ApHT", ht), ("ApVHT", vht), ("ApHE", he)]);
    entries
}

pub fn read_mt6635_wlan_cfg(wlan_proc_dir: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(raw) = std::fs::read_to_string(wlan_proc_dir.join("cfg")) else {
        return map;
    };
    for trimmed in raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if let Some((k, v)) = trimmed
            .split_once('=')
            .or_else(|| trimmed.split_once(char::is_whitespace))
        {
            let key = k.trim();
            if !key.is_empty() {
                map.insert(key.to_string(), v.trim().to_string());
            }
        }
    }
    map
}

fn open_writable_or_skip(
    path: &Path,
    truncate_non_proc: bool,
) -> Result<Option<std::fs::File>, String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true);
    if truncate_non_proc && !path.starts_with("/proc") {
        opts.truncate(true);
    }
    match opts.open(path) {
        Ok(f) => Ok(Some(f)),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(format!("open {} failed: {e}", path.display())),
    }
}

pub fn apply_mt6635_wlan_cfg(
    wlan_proc_dir: &Path,
    band: SoftApBand,
    width: SoftApChannelWidth,
    hw_mode: SoftApHwMode,
) -> Result<Vec<(String, String)>, String> {
    let cfg_path = wlan_proc_dir.join("cfg");
    if !cfg_path.exists() {
        return Ok(Vec::new());
    }
    let entries = mt6635_wlan_cfg_entries(band, width, hw_mode);
    if cfg_path.starts_with("/proc") {
        let mut applied = Vec::with_capacity(entries.len());
        for (k, v) in entries {
            let Some(mut file) = open_writable_or_skip(&cfg_path, false)? else {
                return Ok(applied);
            };
            file.write_all(format!("{k} {v}\n").as_bytes())
                .map_err(|e| format!("write {k}={v} to {} failed: {e}", cfg_path.display()))?;
            applied.push((k.to_string(), v.to_string()));
        }
        return Ok(applied);
    }

    if open_writable_or_skip(&cfg_path, false)?.is_none() {
        return Ok(Vec::new());
    }
    let mut map = read_mt6635_wlan_cfg(wlan_proc_dir);
    let applied: Vec<(String, String)> = entries
        .into_iter()
        .map(|(k, v)| {
            map.insert(k.to_string(), v.to_string());
            (k.to_string(), v.to_string())
        })
        .collect();
    let out: String = map.iter().map(|(k, v)| format!("{k} {v}\n")).collect();
    std::fs::write(&cfg_path, out)
        .map_err(|e| format!("write {} failed: {e}", cfg_path.display()))?;
    Ok(applied)
}

/// MT6635 `wlan_drv_gen4m.ko` RAM-only TX power cap command via `/proc/net/wlan/driver`.
/// Units are 0.5 dBm (`30` = 15.0 dBm, `36` = 18.0 dBm); index `0` removes the dynamic cap.
/// Never touches `/mnt/vendor/nvdata`.
pub fn mt6635_tx_power_command(level: SoftApTxPower) -> &'static str {
    match level {
        SoftApTxPower::Low => "SET_PWR_CTRL _G_Scenario 1 [ALL,30]",
        SoftApTxPower::Normal => "SET_PWR_CTRL _G_Scenario 1 [ALL,36]",
        SoftApTxPower::Max => "SET_PWR_CTRL _G_Scenario 0",
    }
}

pub fn tx_power_cap_dbm(level: SoftApTxPower) -> Option<i32> {
    match level {
        SoftApTxPower::Low => Some(15),
        SoftApTxPower::Normal => Some(18),
        SoftApTxPower::Max => None,
    }
}

pub fn effective_tx_power_dbm(
    level: SoftApTxPower,
    supported: bool,
    hostapd_max_dbm: Option<i32>,
) -> Option<i32> {
    if !supported {
        return hostapd_max_dbm;
    }
    match (tx_power_cap_dbm(level), hostapd_max_dbm) {
        (Some(cap), Some(hw)) => Some(hw.min(cap)),
        (Some(cap), None) => Some(cap),
        (None, hw) => hw,
    }
}

pub fn is_wlan_driver_proc_writable(driver_proc: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .open(driver_proc)
        .is_ok()
}

pub fn apply_mt6635_tx_power(
    driver_proc: &Path,
    lock: &std::sync::Mutex<()>,
    level: SoftApTxPower,
) -> Result<bool, String> {
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut file) = open_writable_or_skip(driver_proc, true)? else {
        return Ok(false);
    };
    let cmd = mt6635_tx_power_command(level);
    // Write without trailing newline: `priv_driver_set_power_control` splits on ASCII space.
    file.write_all(cmd.as_bytes())
        .map_err(|e| format!("write '{cmd}' to {} failed: {e}", driver_proc.display()))?;
    file.flush()
        .map_err(|e| format!("flush {} failed: {e}", driver_proc.display()))?;
    Ok(true)
}

/// Parses MT6635 `/proc/net/wlan/country` output (`Current Country Code: 12336` -> `"00"`,
/// `18507` -> `"HK"`) or a raw 2-letter country code into ASCII uppercase ISO alpha-2.
pub fn parse_mt6635_country_proc(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Some(trimmed.to_ascii_uppercase());
    }
    let val = trimmed
        .lines()
        .find_map(|line| line.split_once(':').map(|(_, rhs)| rhs.trim()))?;
    let code = val.parse::<u16>().ok()?;
    let hi = (code >> 8) as u8;
    let lo = (code & 0xFF) as u8;
    if hi.is_ascii_alphanumeric() && lo.is_ascii_alphanumeric() {
        Some(format!(
            "{}{}",
            (hi as char).to_ascii_uppercase(),
            (lo as char).to_ascii_uppercase()
        ))
    } else {
        None
    }
}

pub fn read_mt6635_country(proc_wlan_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(proc_wlan_dir.join("country")).ok()?;
    parse_mt6635_country_proc(&raw)
}

/// Applies RAM-only regulatory country to MT6635 `wlan_drv_gen4m.ko` via `/proc/net/wlan/country`
/// (`procCountryWrite`) and serialized `/proc/net/wlan/driver` (`COUNTRY <CC>`, handled by
/// `priv_driver_set_country`). Never touches `/mnt/vendor/nvdata`.
pub fn apply_mt6635_country(
    proc_wlan_dir: &Path,
    driver_proc: &Path,
    lock: &std::sync::Mutex<()>,
    country_code: &str,
) -> Result<bool, String> {
    let cc = country_code.trim().to_ascii_uppercase();
    if cc.len() != 2 || !cc.bytes().all(|b| b.is_ascii_uppercase()) || cc == "00" {
        return Err(format!("invalid MT6635 country code: '{country_code}'"));
    }
    let mut applied = false;
    let mut errs = Vec::new();
    let country_path = proc_wlan_dir.join("country");
    match open_writable_or_skip(&country_path, true) {
        Ok(Some(mut file)) => match file
            .write_all(format!("{cc}\n").as_bytes())
            .and_then(|()| file.flush())
        {
            Ok(()) => applied = true,
            Err(e) => errs.push(format!(
                "write '{cc}' to {} failed: {e}",
                country_path.display()
            )),
        },
        Ok(None) => {}
        Err(e) => errs.push(e),
    }
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    match open_writable_or_skip(driver_proc, true) {
        Ok(Some(mut file)) => {
            let cmd = format!("COUNTRY {cc}");
            match file.write_all(cmd.as_bytes()).and_then(|()| file.flush()) {
                Ok(()) => applied = true,
                Err(e) => errs.push(format!(
                    "write '{cmd}' to {} failed: {e}",
                    driver_proc.display()
                )),
            }
        }
        Ok(None) => {}
        Err(e) => errs.push(e),
    }
    if applied {
        Ok(true)
    } else if !errs.is_empty() {
        Err(errs.join("; "))
    } else {
        Ok(false)
    }
}

/// MT6635 `wlan_drv_gen4m.ko` RAM-only performance monitor toggle via `/proc/net/wlan/autoPerfCfg`
/// (`kalPerMonSetForceEnableFlag`). Writes `ForceEnable:1\n` on external AC power and
/// `ForceEnable:0\n` (default strategy) on battery. Zero NVRAM writes.
pub fn apply_mt6635_perf_mode(
    proc_wlan_dir: &Path,
    on_external_power: bool,
) -> Result<bool, String> {
    let path = proc_wlan_dir.join("autoPerfCfg");
    let Some(mut file) = open_writable_or_skip(&path, true)? else {
        return Ok(false);
    };
    let payload = if on_external_power {
        "ForceEnable:1\n"
    } else {
        "ForceEnable:0\n"
    };
    file.write_all(payload.as_bytes()).map_err(|e| {
        format!(
            "write '{}' to {} failed: {e}",
            payload.trim(),
            path.display()
        )
    })?;
    file.flush()
        .map_err(|e| format!("flush {} failed: {e}", path.display()))?;
    Ok(true)
}

/// Builds `hostapd_cli` arguments for hitless `chan_switch` while preserving 5 GHz HT/VHT/80MHz
/// operation. LA7-5G `vendor/bin/hw/hostapd` sets `CH_SWITCH_VHT_DISABLED` whenever `chan_switch`
/// omits `vht`, wiping `ieee80211ac=0` while leaving `ieee80211ax=1`.
pub fn build_chan_switch_args(
    hostapd_ctrl_dir: &str,
    beacon_count: &str,
    channel: u16,
    freq_mhz: u32,
    width: SoftApChannelWidth,
    hw_mode: SoftApHwMode,
) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        hostapd_ctrl_dir.to_string(),
        "-i".to_string(),
        "ap0".to_string(),
        "chan_switch".to_string(),
        beacon_count.to_string(),
        freq_mhz.to_string(),
    ];
    if channel > 14 {
        let allow_vht = hw_mode != SoftApHwMode::Mode11n;
        let sec_offset: i32 = if matches!(channel, 36 | 44 | 149 | 157) {
            1
        } else {
            -1
        };
        match width {
            SoftApChannelWidth::Mhz20 => {
                args.push("bandwidth=20".to_string());
                args.push("ht".to_string());
                if allow_vht {
                    args.push("vht".to_string());
                }
            }
            SoftApChannelWidth::Mhz40 => {
                let cf1 = (freq_mhz as i32 + sec_offset * 10) as u32;
                args.push(format!("center_freq1={cf1}"));
                args.push("bandwidth=40".to_string());
                args.push(format!("sec_channel_offset={sec_offset}"));
                args.push("ht".to_string());
                if allow_vht {
                    args.push("vht".to_string());
                }
            }
            SoftApChannelWidth::Mhz80 | SoftApChannelWidth::Auto => {
                let cf1_80 = if allow_vht && (36..=48).contains(&channel) {
                    Some(5210u32)
                } else if allow_vht && (149..=161).contains(&channel) {
                    Some(5775u32)
                } else {
                    None
                };
                if let Some(cf1) = cf1_80 {
                    args.push(format!("center_freq1={cf1}"));
                    args.push("bandwidth=80".to_string());
                    args.push(format!("sec_channel_offset={sec_offset}"));
                    args.push("ht".to_string());
                    args.push("vht".to_string());
                } else {
                    let cf1 = (freq_mhz as i32 + sec_offset * 10) as u32;
                    args.push(format!("center_freq1={cf1}"));
                    args.push("bandwidth=40".to_string());
                    args.push(format!("sec_channel_offset={sec_offset}"));
                    args.push("ht".to_string());
                    if allow_vht {
                        args.push("vht".to_string());
                    }
                }
            }
        }
    } else {
        if width == SoftApChannelWidth::Mhz20 {
            args.push("bandwidth=20".to_string());
        }
        args.push("ht".to_string());
    }
    args
}

/// Detects a live 5 GHz SoftAP where `hostapd_cli status` reports `ieee80211ac=0` despite a
/// VHT-capable configuration (`Auto`, `11ax`, or `11ac`), returning `(channel, freq_mhz)` for
/// hitless VHT recovery via `chan_switch ... vht`.
pub fn hostapd_5ghz_vht_recovery_target(status: &str, cfg: &SoftApConfig) -> Option<(u16, u32)> {
    if !cfg.enabled || cfg.band == SoftApBand::TwoFourGhz || cfg.hw_mode == SoftApHwMode::Mode11n {
        return None;
    }
    let mut enabled = false;
    let mut channel: Option<u16> = None;
    let mut freq_mhz: Option<u32> = None;
    let mut ieee80211ac: Option<u8> = None;
    for (k, v) in status.lines().filter_map(|l| l.split_once('=')) {
        let val = v.trim();
        match k.trim() {
            "state" => enabled = val.eq_ignore_ascii_case("ENABLED"),
            "channel" => channel = val.parse().ok(),
            "freq" => freq_mhz = val.parse().ok(),
            "ieee80211ac" => ieee80211ac = val.parse().ok(),
            _ => {}
        }
    }
    let ch = channel?;
    if !enabled || ch <= 14 || ieee80211ac != Some(0) {
        return None;
    }
    let freq = freq_mhz.or_else(|| super::wifi_acs::freq_for_channel(ch))?;
    Some((ch, freq))
}

pub fn build_softap_broadcast_args(cfg: &SoftApConfig) -> Vec<String> {
    let mut args: Vec<String> = [
        "broadcast",
        "-a",
        BOOTSTUB_SOFTAP_ACTION,
        "-n",
        BOOTSTUB_RECEIVER,
        "--ez",
        "enabled",
        "true",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    for (flag, key, val) in [
        ("--es", "ssid", cfg.ssid.clone()),
        ("--es", "passphrase", cfg.passphrase.clone()),
        (
            "--es",
            "security_type",
            security_type_str(cfg.security_type).to_string(),
        ),
        ("--es", "band", band_str(cfg.band).to_string()),
        ("--ei", "channel", cfg.channel.to_string()),
        ("--ez", "hidden", cfg.hidden.to_string()),
        ("--ez", "ap_isolate", cfg.ap_isolate.to_string()),
        ("--ei", "max_clients", cfg.max_clients.to_string()),
        (
            "--ei",
            "auto_shutdown_minutes",
            cfg.auto_shutdown_minutes.to_string(),
        ),
    ] {
        args.extend([flag.to_string(), key.to_string(), val]);
    }
    if let Some(ref cc) = cfg.country_code {
        args.extend(["--es".into(), "country_code".into(), cc.clone()]);
    }
    args
}

pub fn ap_sysfs_link_state(sysfs_root: &Path) -> Option<bool> {
    let ap_dir = sysfs_root.join("class/net/ap0");
    if let Some(s) = read_trimmed(&ap_dir.join("flags")) {
        let hex = s
            .strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(&s);
        if u32::from_str_radix(hex, 16).is_ok_and(|f| (f & 0x1) == 0) {
            return Some(false);
        }
    }
    let state = read_trimmed(&ap_dir.join("operstate"))?;
    if state.eq_ignore_ascii_case("down") {
        Some(false)
    } else if state.eq_ignore_ascii_case("up")
        || (state.eq_ignore_ascii_case("unknown")
            && read_trimmed(&ap_dir.join("carrier")).as_deref() == Some("1"))
    {
        Some(true)
    } else {
        None
    }
}

pub async fn apply_ap_isolation(
    runner: &BinRunner,
    hostapd_ctrl_dir: &str,
    enabled: bool,
) -> AppResult<()> {
    let rule = &[AP_ISOLATE_CHAIN, "-i", "ap0", "-o", "ap0", "-j", "DROP"];
    for tool in ["iptables", "ip6tables"] {
        if enabled {
            firewall::ensure_chain_jump_for(runner, tool, None, "FORWARD", AP_ISOLATE_CHAIN)
                .await?;
            firewall::ensure_rule(runner, tool, None, rule, false).await?;
        } else {
            firewall::remove_rule(runner, tool, None, rule).await;
            firewall::remove_chain_if_empty_for(runner, tool, None, "FORWARD", AP_ISOLATE_CHAIN)
                .await;
        }
    }
    let val = if enabled { "1" } else { "0" };
    let _ = runner
        .run(
            "hostapd_cli",
            [
                "-p",
                hostapd_ctrl_dir,
                "-i",
                "ap0",
                "set",
                "ap_isolate",
                val,
            ],
        )
        .await;
    Ok(())
}

/// Kingtop patched `vendor/bin/hw/hostapd` reads and immediately clears (`property_set(k, NULL)`)
/// these one-shot `kte.softap.*` properties inside `IHostapd::addAccessPoint`, emitting native
/// `hostapd.conf` directives before beacon frame 0.
pub fn kte_softap_hostapd_props(cfg: &SoftApConfig) -> Vec<(&'static str, &'static str)> {
    let mut props = vec![(
        "kte.softap.ap_isolate",
        if cfg.ap_isolate { "1" } else { "0" },
    )];
    let band_props = match cfg.band {
        SoftApBand::TwoFourGhz => Some((
            "1",
            match cfg.hw_mode {
                SoftApHwMode::Mode11n => "8",
                SoftApHwMode::Mode11ac => "9",
                SoftApHwMode::Mode11ax | SoftApHwMode::Auto => "10",
            },
            match cfg.channel_width {
                SoftApChannelWidth::Mhz20 => "1",
                SoftApChannelWidth::Mhz40 => "2",
                SoftApChannelWidth::Auto | SoftApChannelWidth::Mhz80 => "4",
            },
        )),
        SoftApBand::FiveGhz => Some((
            "2",
            match cfg.hw_mode {
                SoftApHwMode::Mode11n => "11",
                SoftApHwMode::Mode11ac => "12",
                SoftApHwMode::Mode11ax | SoftApHwMode::Auto => "13",
            },
            match cfg.channel_width {
                SoftApChannelWidth::Mhz20 => "1",
                SoftApChannelWidth::Mhz40 => "2",
                SoftApChannelWidth::Mhz80 | SoftApChannelWidth::Auto => "3",
            },
        )),
        SoftApBand::Dual => None,
    };
    if let Some((fb, hw, bw)) = band_props {
        props.extend([
            ("kte.softap.force_band", fb),
            ("kte.softap.hw_mode", hw),
            ("kte.softap.channel_width", bw),
        ]);
    }
    props
}

pub async fn apply_kte_softap_hostapd_props(runner: &BinRunner, cfg: &SoftApConfig) {
    for (key, val) in kte_softap_hostapd_props(cfg) {
        let _ = runner.setprop(key, val).await;
    }
}

#[cfg(test)]
#[path = "softap_radio_tests.rs"]
mod tests;
