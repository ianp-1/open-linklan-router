use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ledger::{write_atomic_bytes, ShimLedger, ShimOutput, SoftApClient};
use super::wan::handle_am_wan;
use crate::Result;

fn default_security_type() -> String {
    "wpa2".to_string()
}

fn default_country_code() -> Option<String> {
    Some("US".to_string())
}

fn default_tx_power() -> String {
    "normal".to_string()
}

fn default_auto() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftApLedger {
    pub enabled: bool,
    pub ssid: String,
    pub passphrase: String,
    pub band: String,
    pub channel: u16,
    pub hidden: bool,
    pub max_clients: u8,
    #[serde(default = "default_security_type")]
    pub security_type: String,
    #[serde(default)]
    pub auto_shutdown_minutes: u16,
    #[serde(default = "default_country_code")]
    pub country_code: Option<String>,
    #[serde(default)]
    pub ap_isolate: bool,
    #[serde(default = "default_tx_power")]
    pub tx_power: String,
    #[serde(default = "default_auto")]
    pub channel_width: String,
    #[serde(default = "default_auto")]
    pub hw_mode: String,
}

impl Default for SoftApLedger {
    fn default() -> Self {
        Self {
            enabled: true,
            ssid: "OpenLinklan_Test".to_string(),
            passphrase: "TestPassphrase123".to_string(),
            band: "5ghz".to_string(),
            channel: 149,
            hidden: false,
            max_clients: 16,
            security_type: default_security_type(),
            auto_shutdown_minutes: 0,
            country_code: default_country_code(),
            ap_isolate: false,
            tx_power: default_tx_power(),
            channel_width: default_auto(),
            hw_mode: default_auto(),
        }
    }
}

pub fn sync_softap_status_map(
    softap: &SoftApLedger,
    status: &mut BTreeMap<String, Value>,
    client_count: usize,
) {
    status.insert(
        "state".to_string(),
        Value::String(
            if softap.enabled {
                "ENABLED"
            } else {
                "DISABLED"
            }
            .to_string(),
        ),
    );
    status.insert("ssid[0]".to_string(), Value::String(softap.ssid.clone()));
    status.insert("channel".to_string(), Value::from(softap.channel));
    let freq: u32 = if softap.channel > 14 {
        5000 + u32::from(softap.channel) * 5
    } else {
        2407 + u32::from(softap.channel.max(1)) * 5
    };
    status.insert("freq".to_string(), Value::from(freq));
    status.insert("max_txpower".to_string(), Value::from(20));
    status.insert("num_sta[0]".to_string(), Value::from(client_count));
}

pub fn render_softap_xml(softap: &SoftApLedger) -> String {
    let ap_band = match softap.band.as_str() {
        "2.4ghz" => 1,
        "5ghz" => 2,
        _ => 3,
    };
    let security_int = match softap.security_type.as_str() {
        "open" => 0,
        "wpa2" => 1,
        "wpa2_wpa3" => 2,
        "wpa3" => 3,
        _ => 1,
    };
    let auto_shutdown_enabled = softap.auto_shutdown_minutes > 0;
    let shutdown_timeout_ms = u64::from(softap.auto_shutdown_minutes) * 60_000;
    let ssid = escape_xml(&softap.ssid);
    let pass = if security_int == 0 {
        String::new()
    } else {
        escape_xml(&softap.passphrase)
    };
    format!(
        "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n\
<WifiConfigStoreData>\n\
  <int name=\"Version\" value=\"3\" />\n\
  <SoftApConfiguration>\n\
    <string name=\"SSID\">{ssid}</string>\n\
    <int name=\"ApBand\" value=\"{ap_band}\" />\n\
    <int name=\"Channel\" value=\"{}\" />\n\
    <boolean name=\"HiddenSSID\" value=\"{}\" />\n\
    <int name=\"SecurityType\" value=\"{security_int}\" />\n\
    <string name=\"Passphrase\">{pass}</string>\n\
    <int name=\"MaxNumberOfClients\" value=\"{}\" />\n\
    <boolean name=\"AutoShutdownEnabled\" value=\"{auto_shutdown_enabled}\" />\n\
    <long name=\"ShutdownTimeoutMillis\" value=\"{shutdown_timeout_ms}\" />\n\
  </SoftApConfiguration>\n\
</WifiConfigStoreData>\n",
        softap.channel, softap.hidden, softap.max_clients
    )
}

pub fn write_softap_xml_atomic(path: &Path, softap: &SoftApLedger) -> Result<()> {
    write_atomic_bytes(path, render_softap_xml(softap).as_bytes())
}

pub fn parse_softap_xml_into(xml: &str, softap: &mut SoftApLedger) {
    if let Some(ssid) = extract_xml_string(xml, "SSID") {
        softap.ssid = ssid;
    }
    if let Some(pass) = extract_xml_string(xml, "Passphrase") {
        softap.passphrase = pass;
    }
    if let Some(sec) = extract_xml_int(xml, "SecurityType") {
        softap.security_type = match sec {
            0 => "open",
            1 => "wpa2",
            2 => "wpa2_wpa3",
            3 => "wpa3",
            _ => "wpa2",
        }
        .to_string();
    }
    if let Some(ch) = extract_xml_int(xml, "Channel") {
        softap.channel = ch.clamp(0, 165) as u16;
    }
    if let Some(max) = extract_xml_int(xml, "MaxNumberOfClients") {
        softap.max_clients = max.clamp(1, 32) as u8;
    }
    if let Some(hidden) = extract_xml_bool(xml, "HiddenSSID") {
        softap.hidden = hidden;
    }
    if let Some(band) = extract_xml_int(xml, "ApBand") {
        softap.band = match band {
            1 => "2.4ghz",
            2 => "5ghz",
            _ => "dual",
        }
        .to_string();
    }
    match extract_xml_bool(xml, "AutoShutdownEnabled") {
        Some(false) => softap.auto_shutdown_minutes = 0,
        _ => {
            if let Some(ms) = extract_xml_long(xml, "ShutdownTimeoutMillis")
                .or_else(|| extract_xml_int(xml, "ShutdownTimeoutMillis"))
            {
                if ms >= 0 {
                    softap.auto_shutdown_minutes = (ms / 60_000).clamp(0, u16::MAX as i64) as u16;
                }
            }
        }
    }
}

pub fn write_dnsmasq_leases_atomic(path: &Path, clients: &[SoftApClient]) -> Result<()> {
    let mut out = String::new();
    for (idx, c) in clients.iter().enumerate() {
        let host = c
            .hostname
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("SimClient");
        out.push_str(&format!(
            "{} {} {} {} 01:{}\n",
            1700003600 + idx,
            c.mac.to_ascii_lowercase(),
            c.ip,
            host,
            c.mac.to_ascii_lowercase()
        ));
    }
    write_atomic_bytes(path, out.as_bytes())
}

fn sync_status(ledger: &mut ShimLedger) {
    sync_softap_status_map(
        &ledger.current.softap,
        &mut ledger.softap_status,
        ledger.current.softap_clients.len(),
    );
}

fn set_softap_field(softap: &mut SoftApLedger, key: &str, val: &str) {
    match key {
        "enabled" | "--enabled" => {
            if let Ok(en) = val.parse::<bool>() {
                softap.enabled = en;
            }
        }
        "ssid" | "--ssid" | "ssid2" => softap.ssid = val.to_string(),
        "passphrase" | "--passphrase" | "wpa_passphrase" => softap.passphrase = val.to_string(),
        "band" | "--band" => softap.band = val.to_string(),
        "channel" | "--channel" => {
            if let Ok(ch) = val.parse::<u16>() {
                softap.channel = ch;
            }
        }
        "hidden" | "--hidden" => {
            if let Ok(h) = val.parse::<bool>() {
                softap.hidden = h;
            }
        }
        "max_clients" | "--max-clients" => {
            if let Ok(m) = val.parse::<u8>() {
                softap.max_clients = m.clamp(1, 32);
            }
        }
        "security_type" | "--security-type" => {
            let norm = val.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "open" | "wpa2" | "wpa2_wpa3" | "wpa3") {
                softap.security_type = norm;
            }
        }
        "auto_shutdown_minutes" | "--auto-shutdown-minutes" => {
            if let Ok(mins) = val.parse::<u16>() {
                softap.auto_shutdown_minutes = mins;
            }
        }
        "country_code" | "--country-code" => {
            if val.is_empty() {
                softap.country_code = None;
            } else if val.len() == 2 && val.bytes().all(|b| b.is_ascii_uppercase()) {
                softap.country_code = Some(val.to_string());
            }
        }
        "ap_isolate" | "--ap-isolate" => {
            if let Ok(iso) = val.parse::<bool>() {
                softap.ap_isolate = iso;
            }
        }
        "tx_power" | "--tx-power" => {
            let norm = val.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "low" | "normal" | "max") {
                softap.tx_power = norm;
            }
        }
        "channel_width" | "--channel-width" => {
            let norm = val.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "auto" | "20mhz" | "40mhz" | "80mhz") {
                softap.channel_width = norm;
            }
        }
        "hw_mode" | "--hw-mode" => {
            let norm = val.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "auto" | "11n" | "11ac" | "11ax") {
                softap.hw_mode = norm;
            }
        }
        _ => {}
    }
}

fn extract_xml_value<'a>(xml: &'a str, needle: &str, end: &str) -> Option<&'a str> {
    let start = xml.find(needle)? + needle.len();
    let len = xml[start..].find(end)?;
    Some(&xml[start..start + len])
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn extract_xml_string(xml: &str, name: &str) -> Option<String> {
    let needle = format!("<string name=\"{name}\">");
    extract_xml_value(xml, &needle, "</string>").map(|v| {
        v.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    })
}

fn extract_xml_int(xml: &str, name: &str) -> Option<i64> {
    let needle = format!("<int name=\"{name}\" value=\"");
    extract_xml_value(xml, &needle, "\"")?.parse().ok()
}

fn extract_xml_long(xml: &str, name: &str) -> Option<i64> {
    let needle = format!("<long name=\"{name}\" value=\"");
    extract_xml_value(xml, &needle, "\"")?.parse().ok()
}

fn extract_xml_bool(xml: &str, name: &str) -> Option<bool> {
    let needle = format!("<boolean name=\"{name}\" value=\"");
    extract_xml_value(xml, &needle, "\"")?.parse().ok()
}

pub(crate) fn handle_wifi_cmd(ledger: &mut ShimLedger, rest: &[&str], action: &str) -> ShimOutput {
    match action {
        "start-softap" | "force-softap-mode" => {
            ledger.current.softap.enabled = true;
            if let Some(ssid) = rest.first().filter(|s| !s.starts_with('-')) {
                ledger.current.softap.ssid = (*ssid).to_string();
            }
            if let Some(pass) = rest.get(2).filter(|s| !s.starts_with('-')) {
                ledger.current.softap.passphrase = (*pass).to_string();
            }
        }
        "stop-softap" => ledger.current.softap.enabled = false,
        "set-softap" => {
            for [k, v] in rest.as_chunks::<2>().0 {
                set_softap_field(&mut ledger.current.softap, k, v);
            }
        }
        _ => return ShimOutput::ok(""),
    }
    sync_status(ledger);
    ledger.current.wan.ap_channel = ledger.current.softap.channel;
    ShimOutput::ok("Success\n")
}

pub(crate) fn handle_am(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let action = refs.windows(2).find(|w| w[0] == "-a").map(|w| w[1]);
    let Some(action) = action else {
        return ShimOutput::ok("");
    };
    if action == "com.openlinklan.bootstub.ACTION_SET_SOFTAP" {
        let mut saw_enabled = false;
        let mut i = 0;
        while i + 2 < refs.len() {
            if matches!(refs[i], "--es" | "--ei" | "--ez" | "--el") {
                if matches!(refs[i + 1], "enabled" | "--enabled") {
                    saw_enabled = true;
                }
                set_softap_field(&mut ledger.current.softap, refs[i + 1], refs[i + 2]);
                i += 3;
            } else {
                i += 1;
            }
        }
        if !saw_enabled {
            ledger.current.softap.enabled = true;
        }
        if ledger.current.softap.security_type == "open" {
            ledger.current.softap.passphrase.clear();
        }
        // Emulate Kingtop patched vendor/bin/hw/hostapd consuming and clearing one-shot
        // `kte.softap.*` properties inside `IHostapd::addAccessPoint`.
        if ledger.current.softap.enabled {
            if let Some(iso) = ledger.current.props.remove("kte.softap.ap_isolate") {
                ledger.current.softap.ap_isolate = matches!(iso.as_str(), "1" | "true");
            }
            for key in [
                "kte.softap.force_band",
                "kte.softap.hw_mode",
                "kte.softap.channel_width",
                "kte.softap.macaddr_acl",
            ] {
                ledger.current.props.remove(key);
            }
        }
        ledger.current.wan.ap_channel = ledger.current.softap.channel;
        sync_status(ledger);
        return ShimOutput::ok("");
    }
    let _ = handle_am_wan(ledger, &refs, action);
    ShimOutput::ok("")
}

pub(crate) fn handle_hostapd(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let mut cmd_idx = 0;
    while cmd_idx + 1 < args.len() && matches!(args[cmd_idx].as_str(), "-p" | "-i") {
        cmd_idx += 2;
    }
    let sub = args.get(cmd_idx).map(String::as_str).unwrap_or("status");
    if sub.eq_ignore_ascii_case("status") {
        let out = ledger
            .softap_status
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => format!("{k}={s}\n"),
                other => format!("{k}={other}\n"),
            })
            .collect::<String>();
        return ShimOutput::ok(out);
    }
    if sub.eq_ignore_ascii_case("chan_switch") {
        if let Some(freq_str) = args.get(cmd_idx + 2) {
            if let Ok(freq) = freq_str.parse::<u32>() {
                let ch = if freq >= 5000 {
                    ((freq - 5000) / 5) as u16
                } else if freq >= 2412 {
                    ((freq - 2407) / 5) as u16
                } else {
                    ledger.current.softap.channel
                };
                ledger.current.softap.channel = ch;
                ledger.current.wan.ap_channel = ch;
                sync_status(ledger);
            }
        }
        return ShimOutput::ok("OK\n");
    }
    if sub.eq_ignore_ascii_case("all_sta") {
        let out = ledger
            .current
            .softap_clients
            .iter()
            .map(|c| {
                format!(
                    "{}\nflags=[AUTH][ASSOC][AUTHORIZED]\nsignal={}\nrx_bytes={}\ntx_bytes={}\ninactive_msec=120\n",
                    c.mac, c.signal_dbm, c.rx_bytes, c.tx_bytes
                )
            })
            .collect::<String>();
        return ShimOutput::ok(out);
    }
    if sub.eq_ignore_ascii_case("disassociate") {
        if let Some(mac) = args.get(cmd_idx + 1) {
            ledger
                .current
                .softap_clients
                .retain(|c| !c.mac.eq_ignore_ascii_case(mac));
            sync_status(ledger);
        }
    } else if sub.eq_ignore_ascii_case("set") {
        if let (Some(k), Some(v)) = (args.get(cmd_idx + 1), args.get(cmd_idx + 2)) {
            if k == "channel" {
                if let Ok(ch) = v.parse::<u16>() {
                    ledger.current.softap.channel = ch;
                    ledger.current.softap.band = if ch > 14 { "5ghz" } else { "2.4ghz" }.into();
                    ledger.current.wan.ap_channel = ch;
                }
            } else if k == "ap_isolate" {
                ledger.current.softap.ap_isolate = matches!(v.as_str(), "1" | "true");
            } else if matches!(
                k.as_str(),
                "ssid" | "ssid2" | "wpa_passphrase" | "passphrase"
            ) {
                set_softap_field(&mut ledger.current.softap, k, v);
            }
            sync_status(ledger);
        }
    } else if sub.eq_ignore_ascii_case("enable") || sub.eq_ignore_ascii_case("disable") {
        ledger.current.softap.enabled = sub.eq_ignore_ascii_case("enable");
        sync_status(ledger);
    }
    ShimOutput::ok("OK\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::Fixtures;

    #[test]
    fn xml_round_trips_security_types_and_auto_shutdown() {
        for (sec, expected_int) in [("open", 0), ("wpa2", 1), ("wpa2_wpa3", 2), ("wpa3", 3)] {
            let input = SoftApLedger {
                security_type: sec.to_string(),
                passphrase: "TestPassphrase123".to_string(),
                auto_shutdown_minutes: 30,
                country_code: Some("JP".to_string()),
                ..SoftApLedger::default()
            };
            let xml = render_softap_xml(&input);
            assert!(
                xml.contains(&format!(
                    "<int name=\"SecurityType\" value=\"{expected_int}\" />"
                )),
                "missing SecurityType={expected_int} in:\n{xml}"
            );
            assert!(xml.contains("<boolean name=\"AutoShutdownEnabled\" value=\"true\" />"));
            assert!(xml.contains("<long name=\"ShutdownTimeoutMillis\" value=\"1800000\" />"));
            if sec == "open" {
                assert!(xml.contains("<string name=\"Passphrase\"></string>"));
            }

            let mut parsed = SoftApLedger::default();
            parse_softap_xml_into(&xml, &mut parsed);
            assert_eq!(parsed.security_type, sec);
            assert_eq!(parsed.auto_shutdown_minutes, 30);
        }

        let disabled = SoftApLedger {
            auto_shutdown_minutes: 0,
            ..SoftApLedger::default()
        };
        let xml_dis = render_softap_xml(&disabled);
        assert!(xml_dis.contains("<boolean name=\"AutoShutdownEnabled\" value=\"false\" />"));
        assert!(xml_dis.contains("<long name=\"ShutdownTimeoutMillis\" value=\"0\" />"));
        let mut parsed = SoftApLedger {
            auto_shutdown_minutes: 60,
            ..SoftApLedger::default()
        };
        parse_softap_xml_into(&xml_dis, &mut parsed);
        assert_eq!(parsed.auto_shutdown_minutes, 0);
    }

    #[test]
    fn handle_am_parses_all_softap_extras() {
        let mut ledger = ShimLedger::from_fixtures(&Fixtures::load_optional_dir(None).unwrap());
        ledger
            .current
            .props
            .insert("kte.softap.ap_isolate".into(), "1".into());
        ledger
            .current
            .props
            .insert("kte.softap.force_band".into(), "1".into());
        ledger
            .current
            .props
            .insert("kte.softap.hw_mode".into(), "10".into());
        ledger
            .current
            .props
            .insert("kte.softap.channel_width".into(), "2".into());
        let args: Vec<String> = [
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_SOFTAP",
            "-n",
            "com.openlinklan.bootstub/.ControlReceiver",
            "--ez",
            "enabled",
            "true",
            "--es",
            "ssid",
            "LabAP",
            "--es",
            "passphrase",
            "StrongPass99",
            "--es",
            "security_type",
            "wpa3",
            "--es",
            "band",
            "2.4ghz",
            "--ei",
            "channel",
            "6",
            "--ez",
            "hidden",
            "true",
            "--ei",
            "max_clients",
            "12",
            "--ei",
            "auto_shutdown_minutes",
            "20",
            "--es",
            "country_code",
            "GB",
            "--ez",
            "ap_isolate",
            "true",
            "--es",
            "tx_power",
            "low",
            "--es",
            "channel_width",
            "40mhz",
            "--es",
            "hw_mode",
            "11ax",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        let out = handle_am(&mut ledger, &args);
        assert_eq!(out.exit_code, 0);
        assert!(!ledger.current.props.contains_key("kte.softap.ap_isolate"));
        assert!(!ledger.current.props.contains_key("kte.softap.force_band"));
        assert!(!ledger.current.props.contains_key("kte.softap.hw_mode"));
        assert!(!ledger
            .current
            .props
            .contains_key("kte.softap.channel_width"));
        let ap = &ledger.current.softap;
        assert!(ap.enabled);
        assert_eq!(ap.ssid, "LabAP");
        assert_eq!(ap.passphrase, "StrongPass99");
        assert_eq!(ap.security_type, "wpa3");
        assert_eq!(ap.band, "2.4ghz");
        assert_eq!(ap.channel, 6);
        assert!(ap.hidden);
        assert_eq!(ap.max_clients, 12);
        assert_eq!(ap.auto_shutdown_minutes, 20);
        assert_eq!(ap.country_code.as_deref(), Some("GB"));
        assert!(ap.ap_isolate);
        assert_eq!(ap.tx_power, "low");
        assert_eq!(ap.channel_width, "40mhz");
        assert_eq!(ap.hw_mode, "11ax");

        // Switching to open clears passphrase
        let open_args: Vec<String> = [
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_SOFTAP",
            "--es",
            "security_type",
            "open",
            "--es",
            "passphrase",
            "ShouldBeCleared",
            "--es",
            "country_code",
            "bad!",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        handle_am(&mut ledger, &open_args);
        assert_eq!(ledger.current.softap.security_type, "open");
        assert!(ledger.current.softap.passphrase.is_empty());
        assert_eq!(ledger.current.softap.country_code.as_deref(), Some("GB"));
    }
}
