use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct SignalState {
    pub connected: bool,
    pub rsrp: f64,
    pub sinr: f64,
    pub rat: String,
    #[serde(skip)]
    pub customized: bool,
}

impl Default for SignalState {
    fn default() -> Self {
        Self {
            connected: true,
            rsrp: -99.5,
            sinr: 3.25,
            rat: "5G NSA".to_string(),
            customized: false,
        }
    }
}

pub fn lookup_command<'a>(commands: &'a BTreeMap<String, String>, cmd: &str) -> Option<&'a str> {
    commands
        .get(cmd)
        .or_else(|| {
            commands
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(cmd))
                .map(|(_, v)| v)
        })
        .map(String::as_str)
}

pub fn extract_at_value(
    commands: &BTreeMap<String, String>,
    cmd: &str,
    prefix: &str,
) -> Option<String> {
    let resp = lookup_command(commands, cmd)?;
    let prefix_upper = prefix.to_ascii_uppercase();
    for line in resp.lines() {
        let trimmed = line.trim();
        if trimmed.len() >= prefix_upper.len()
            && trimmed[..prefix_upper.len()].eq_ignore_ascii_case(&prefix_upper)
        {
            return Some(trimmed[prefix_upper.len()..].trim().to_string());
        }
    }
    None
}

pub fn extract_at_csv<const N: usize>(
    commands: &BTreeMap<String, String>,
    cmd: &str,
    prefix: &str,
) -> Option<[String; N]> {
    let raw = extract_at_value(commands, cmd, prefix)?;
    let parts: Vec<String> = raw.split(',').map(|s| s.trim().to_string()).collect();
    parts.try_into().ok()
}

pub fn disconnected_at_reply(upper: &str) -> Option<&'static str> {
    match upper {
        "AT+CREG?" => Some("\r\n+CREG: 0,0\r\n\r\nOK\r\n"),
        "AT+EGREG?" => Some("\r\n+EGREG: 3,0\r\n\r\nOK\r\n"),
        "AT+C5GREG?" => Some("\r\n+C5GREG: 0\r\n\r\nOK\r\n"),
        "AT+ECSQ" => Some("\r\n+ECSQ: 0,0,0,0,0,0,0,0,0,0\r\n\r\nOK\r\n"),
        "AT+ECELL" => Some("\r\n+ECELL: 0\r\n\r\nOK\r\n"),
        "AT+CSQ" => Some("\r\n+CSQ: 99,99\r\n\r\nOK\r\n"),
        "AT+CESQ" => Some("\r\n+CESQ: 99,99,255,255,255,255\r\n\r\nOK\r\n"),
        "AT+ECAINFO?" => Some("\r\n+ECAINFO: 0,0,0,0,0,0\r\n\r\nOK\r\n"),
        _ => None,
    }
}

pub const EACT_UMTS: u32 = 256;
pub const EACT_LTE_PRIMARY: u32 = 4096;
pub const EACT_LTE_CA: u32 = 8192;
pub const EACT_NR_NSA: u32 = 16384;
pub const EACT_NR_SA: u32 = 32768;

pub const E5GOPT_MODE_LTE_ONLY: u8 = 1;
pub const E5GOPT_MODE_SA_ONLY: u8 = 3;
pub const E5GOPT_MODE_NSA_ONLY: u8 = 5;
pub const E5GOPT_MODE_SA_NSA: u8 = 7;

pub fn format_cme_error(code: u32) -> String {
    format!("\r\n+CME ERROR: {code}\r\n")
}

pub fn format_generic_error() -> &'static str {
    "\r\nERROR\r\n"
}

/// Decodes LA7-5G OEM `AT+E5GOPT` mode bitmask verified from `Mifi_lianla.apk`:
/// bit 0 (`1`) = NR config flag, bit 1 (`2`) = `sa_switch`, bit 2 (`4`) = `nsa_switch`.
pub fn decode_e5gopt_mode(val: u8) -> Option<(&'static str, bool, bool)> {
    match val {
        E5GOPT_MODE_LTE_ONLY => Some(("LTE_ONLY", false, false)),
        E5GOPT_MODE_SA_ONLY => Some(("SA_ONLY", true, false)),
        E5GOPT_MODE_NSA_ONLY => Some(("NSA_ONLY", false, true)),
        E5GOPT_MODE_SA_NSA => Some(("SA_NSA", true, true)),
        _ => None,
    }
}

pub fn validate_quoted_hex_mask(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix('"')?.strip_suffix('"')?;
    if inner.is_empty() || !inner.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed)
}

pub fn format_custom_ecsq(signal: &SignalState) -> String {
    let rsrp_q = (signal.rsrp * 4.0).round() as i64;
    let sinr_q = (signal.sinr * 4.0).round() as i64;
    let rsrq_q = -48i64;
    let rssi_q = rsrp_q + 60;
    let rat_upper = signal.rat.to_ascii_uppercase();
    if rat_upper.contains("SA") && !rat_upper.contains("NSA") {
        format!(
            "\r\n+ECSQ: 58,57,{rssi_q},1,1,{rsrq_q},{rsrp_q},{EACT_NR_SA},{sinr_q},78,32767,32767,32767\r\n\r\nOK\r\n"
        )
    } else if rat_upper.contains("LTE") || rat_upper.contains("4G") {
        format!("\r\n+ECSQ: 19,55,{rssi_q},1,1,{rsrq_q},{rsrp_q},{EACT_LTE_PRIMARY},{sinr_q},28\r\n\r\nOK\r\n")
    } else {
        format!(
            "\r\n+ECSQ: 19,55,-302,1,1,-42,-344,{EACT_LTE_PRIMARY},23,28\r\n+ECSQ: 58,57,{rssi_q},1,1,{rsrq_q},{rsrp_q},{EACT_NR_SA},{sinr_q},78,32767,32767,32767\r\n\r\nOK\r\n"
        )
    }
}

pub fn format_custom_egreg(signal: &SignalState) -> String {
    let rat_upper = signal.rat.to_ascii_uppercase();
    let eact = if rat_upper.contains("SA") && !rat_upper.contains("NSA") {
        EACT_NR_SA
    } else if rat_upper.contains("LTE") || rat_upper.contains("4G") {
        EACT_LTE_CA
    } else {
        EACT_NR_NSA
    };
    format!("\r\n+EGREG: 3,1,\"0001\",\"00000101\",{eact},0,0,0,0,0\r\n\r\nOK\r\n")
}

pub fn format_custom_c5greg(signal: &SignalState) -> String {
    let rat_upper = signal.rat.to_ascii_uppercase();
    if rat_upper.contains("SA") && !rat_upper.contains("NSA") {
        "\r\n+C5GREG: 2,1,\"0001\",\"00000101\",11\r\n\r\nOK\r\n".to_string()
    } else {
        "\r\n+C5GREG: 0\r\n\r\nOK\r\n".to_string()
    }
}
