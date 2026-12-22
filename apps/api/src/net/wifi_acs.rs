use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::clock::now_rfc3339;
use crate::config::DEFAULT_WLAN_DRIVER_PROC;
use crate::error::AppResult;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    SoftApBand, SoftApChannelWidth, SoftApHwMode, WifiAcsChannelScore, WifiAcsRequest,
    WifiAcsResponse,
};

use super::softap_radio::{apply_mt6635_country, build_chan_switch_args, read_mt6635_country};

const DEFAULT_WLAN_PROC_DIR: &str = "/proc/net/wlan";

const NON_DFS_5GHZ_CHANNELS: &[u16] = &[36, 40, 44, 48, 149, 153, 157, 161];
const NON_OVERLAP_2GHZ_CHANNELS: &[u16] = &[1, 6, 11];
const CHAN_SWITCH_BEACON_COUNT: &str = "5";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedBss {
    pub freq_mhz: u32,
    pub channel: u16,
    pub rssi_dbm: i32,
}

pub fn freq_for_channel(ch: u16) -> Option<u32> {
    match ch {
        1..=13 => Some(2407 + u32::from(ch) * 5),
        14 => Some(2484),
        36..=177 => Some(5000 + u32::from(ch) * 5),
        _ => None,
    }
}

pub fn channel_for_freq(freq_mhz: u32) -> Option<u16> {
    match freq_mhz {
        2412..=2472 if (freq_mhz - 2407).is_multiple_of(5) => Some(((freq_mhz - 2407) / 5) as u16),
        2484 => Some(14),
        5180..=5885 if (freq_mhz - 5000).is_multiple_of(5) => Some(((freq_mhz - 5000) / 5) as u16),
        _ => None,
    }
}

const MCC_COUNTRY_TABLE: &[(&str, &str)] = &[
    ("310", "US"),
    ("311", "US"),
    ("312", "US"),
    ("313", "US"),
    ("314", "US"),
    ("315", "US"),
    ("316", "US"),
    ("302", "CA"),
    ("234", "GB"),
    ("235", "GB"),
    ("262", "DE"),
    ("208", "FR"),
    ("222", "IT"),
    ("214", "ES"),
    ("204", "NL"),
    ("228", "CH"),
    ("232", "AT"),
    ("206", "BE"),
    ("240", "SE"),
    ("242", "NO"),
    ("238", "DK"),
    ("244", "FI"),
    ("272", "IE"),
    ("268", "PT"),
    ("260", "PL"),
    ("440", "JP"),
    ("441", "JP"),
    ("450", "KR"),
    ("460", "CN"),
    ("466", "TW"),
    ("454", "HK"),
    ("525", "SG"),
    ("505", "AU"),
    ("530", "NZ"),
    ("404", "IN"),
    ("405", "IN"),
    ("334", "MX"),
    ("724", "BR"),
    ("425", "IL"),
    ("424", "AE"),
    ("420", "SA"),
    ("655", "ZA"),
];

pub fn country_for_mcc(mcc_raw: &str) -> Option<&'static str> {
    let digits: String = mcc_raw
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let prefix = digits.get(..3)?;
    MCC_COUNTRY_TABLE
        .iter()
        .find_map(|&(m, cc)| (m == prefix).then_some(cc))
}

pub fn normalize_country_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        let upper = trimmed.to_ascii_uppercase();
        if upper != "00" {
            return Some(upper);
        }
    }
    None
}

pub fn parse_iso_country_prop(raw: &str) -> Option<String> {
    raw.split(',').find_map(normalize_country_code)
}

pub async fn resolve_sim_country(runner: &BinRunner) -> Option<String> {
    for prop in ["gsm.sim.operator.numeric", "gsm.operator.numeric"] {
        if let Ok(raw) = runner.run_ok("getprop", [prop]).await {
            for entry in raw.split(',').map(str::trim) {
                if let Some(cc) = country_for_mcc(entry) {
                    return Some(cc.to_string());
                }
            }
        }
    }
    for prop in ["gsm.sim.operator.iso-country", "gsm.operator.iso-country"] {
        if let Ok(raw) = runner.run_ok("getprop", [prop]).await {
            if let Some(cc) = parse_iso_country_prop(&raw) {
                return Some(cc);
            }
        }
    }
    None
}

pub async fn sync_regulatory_country(
    runner: &BinRunner,
    configured: Option<&str>,
    auto_country: bool,
    logs: &LogRing,
) -> Option<String> {
    let lock = Arc::new(Mutex::new(()));
    sync_regulatory_country_with_proc(
        runner,
        configured,
        auto_country,
        Path::new(DEFAULT_WLAN_PROC_DIR),
        Path::new(DEFAULT_WLAN_DRIVER_PROC),
        &lock,
        logs,
    )
    .await
}

pub async fn sync_regulatory_country_with_proc(
    runner: &BinRunner,
    configured: Option<&str>,
    auto_country: bool,
    wlan_proc_dir: &Path,
    wlan_driver_proc: &Path,
    wlan_driver_lock: &Arc<Mutex<()>>,
    logs: &LogRing,
) -> Option<String> {
    let target = match configured.and_then(normalize_country_code) {
        Some(cc) => Some(cc),
        None if auto_country => resolve_sim_country(runner).await,
        None => None,
    }?;
    // LA7-5G (Android 11 / API 30) omits WifiManager.setCountryCode() in framework-wifi.jar
    // and boots with ro.boot.wificountrycode=CN while MT6635 `/proc/net/wlan/country` stays
    // stuck at `12336` (`0x3030` = `"00"` World Safe Mode). Enforce via Android's `cmd wifi
    // force-country-code`, kernel `iw reg set`, and RAM-only MT6635 procfs (`country` +
    // `/proc/net/wlan/driver` `COUNTRY <CC>`, zero NVRAM writes).
    let cmd_res = runner
        .run_ok("cmd", ["wifi", "force-country-code", "enabled", &target])
        .await;
    let iw_res = runner.run_ok("iw", ["reg", "set", &target]).await;
    let proc_dir = wlan_proc_dir.to_path_buf();
    let driver_proc = wlan_driver_proc.to_path_buf();
    let lock = Arc::clone(wlan_driver_lock);
    let cc_for_proc = target.clone();
    let proc_res = tokio::task::spawn_blocking(move || {
        let applied = apply_mt6635_country(&proc_dir, &driver_proc, &lock, &cc_for_proc)?;
        let effective = read_mt6635_country(&proc_dir);
        Ok::<_, String>((applied, effective))
    })
    .await
    .unwrap_or_else(|e| Err(format!("task join failed: {e}")));

    let (proc_applied, driver_cc) = match &proc_res {
        Ok((applied, eff)) => (*applied, eff.as_deref()),
        Err(_) => (false, None),
    };
    let mut errs = Vec::new();
    if let Err(ce) = &cmd_res {
        errs.push(format!("cmd wifi force-country-code: {ce}"));
    }
    if let Err(ie) = &iw_res {
        errs.push(format!("iw reg set: {ie}"));
    }
    if let Err(pe) = &proc_res {
        errs.push(format!("mt6635 proc country: {pe}"));
    }
    let any_ok = cmd_res.is_ok() || iw_res.is_ok() || proc_applied;
    let driver_note = driver_cc.map_or_else(String::new, |c| format!(", driver={c}"));
    let (level, msg) = if errs.is_empty() {
        (
            "INFO",
            format!(
                "regulatory country synced to {target} (mt6635_proc={proc_applied}{driver_note})"
            ),
        )
    } else if any_ok {
        (
            "WARN",
            format!(
                "regulatory country sync {target} partially failed ({})",
                errs.join("; ")
            ),
        )
    } else {
        (
            "WARN",
            format!("country sync {target} failed ({})", errs.join("; ")),
        )
    };
    logs.push(level, "net::wifi_acs", &msg);
    Some(target)
}

fn parse_iw_prefixed_f64(line: &str, prefix: &str) -> Option<f64> {
    line.strip_prefix(prefix)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

pub fn parse_iw_scan(stdout: &str) -> Vec<ScannedBss> {
    let mut out = Vec::new();
    let (mut cur_freq, mut cur_rssi) = (None, None);

    let flush = |freq: &mut Option<u32>, rssi: &mut Option<i32>, list: &mut Vec<ScannedBss>| {
        if let Some(f) = freq.take() {
            if let Some(ch) = channel_for_freq(f) {
                list.push(ScannedBss {
                    freq_mhz: f,
                    channel: ch,
                    rssi_dbm: rssi.take().unwrap_or(-85),
                });
            }
        }
        *rssi = None;
    };

    for trimmed in stdout.lines().map(str::trim) {
        if trimmed.starts_with("BSS ") {
            flush(&mut cur_freq, &mut cur_rssi, &mut out);
        } else if let Some(f) = parse_iw_prefixed_f64(trimmed, "freq:") {
            cur_freq = Some(f.round() as u32);
        } else if let Some(sig) = parse_iw_prefixed_f64(trimmed, "signal:") {
            cur_rssi = Some(sig.round() as i32);
        }
    }
    flush(&mut cur_freq, &mut cur_rssi, &mut out);
    out
}

pub fn score_channels(band: SoftApBand, bsses: &[ScannedBss]) -> Vec<WifiAcsChannelScore> {
    let candidates: Vec<(u16, &'static str)> = match band {
        SoftApBand::FiveGhz => NON_DFS_5GHZ_CHANNELS
            .iter()
            .map(|&ch| (ch, "5ghz"))
            .collect(),
        SoftApBand::TwoFourGhz => NON_OVERLAP_2GHZ_CHANNELS
            .iter()
            .map(|&ch| (ch, "2.4ghz"))
            .collect(),
        SoftApBand::Dual => NON_DFS_5GHZ_CHANNELS
            .iter()
            .map(|&ch| (ch, "5ghz"))
            .chain(NON_OVERLAP_2GHZ_CHANNELS.iter().map(|&ch| (ch, "2.4ghz")))
            .collect(),
    };

    let mut scores = Vec::with_capacity(candidates.len());
    for (ch, band_label) in candidates {
        let Some(freq_mhz) = freq_for_channel(ch) else {
            continue;
        };
        let mut penalty: i32 = 0;
        let mut bss_count: u32 = 0;
        let mut max_rssi: Option<i32> = None;
        for bss in bsses {
            let weight = if bss.channel == ch {
                bss_count += 1;
                max_rssi = Some(max_rssi.map_or(bss.rssi_dbm, |m| m.max(bss.rssi_dbm)));
                100
            } else if band_label == "2.4ghz" && bss.channel <= 14 {
                let dist = bss.channel.abs_diff(ch);
                if dist <= 4 {
                    (5 - i32::from(dist)) * 18
                } else {
                    0
                }
            } else if band_label == "5ghz" && bss.channel > 14 {
                // Penalize same 80 MHz block overlap gently so HE80 picks the cleanest UNII block.
                let same_unii1 = (36..=48).contains(&ch) && (36..=48).contains(&bss.channel);
                let same_unii3 = (149..=161).contains(&ch) && (149..=161).contains(&bss.channel);
                if same_unii1 || same_unii3 {
                    35
                } else {
                    0
                }
            } else {
                0
            };
            if weight > 0 {
                let strength = (bss.rssi_dbm + 100).clamp(5, 70);
                penalty += (weight * strength) / 50;
            }
        }
        // Slight preference for 5 GHz UNII-3 (149-161) higher EIRP on equal score.
        let unii3_bonus = if (149..=161).contains(&ch) { 2 } else { 0 };
        let score = (1000 - penalty + unii3_bonus).max(0);
        scores.push(WifiAcsChannelScore {
            channel: ch,
            freq_mhz,
            band: band_label.to_string(),
            bss_count,
            max_rssi_dbm: max_rssi,
            score,
        });
    }
    scores.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.channel.cmp(&b.channel))
    });
    scores
}

fn parse_wlan0_link_freq(stdout: &str) -> Option<u32> {
    if stdout.contains("Not connected") {
        return None;
    }
    stdout
        .lines()
        .find_map(|l| parse_iw_prefixed_f64(l.trim(), "freq:"))
        .map(|f| f.round() as u32)
}

pub(crate) fn parse_hostapd_channel(stdout: &str) -> Option<u16> {
    stdout.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == "channel")
            .then(|| v.trim().parse().ok())
            .flatten()
    })
}

#[derive(Clone)]
pub struct WifiAcsEngine {
    runner: BinRunner,
    hostapd_ctrl_dir: String,
    logs: LogRing,
}

impl WifiAcsEngine {
    pub fn new(runner: BinRunner, hostapd_ctrl_dir: String, logs: LogRing) -> Self {
        Self {
            runner,
            hostapd_ctrl_dir,
            logs,
        }
    }

    pub async fn run(
        &self,
        req: WifiAcsRequest,
        default_band: SoftApBand,
        wlan0_5ghz_sta_active_hint: bool,
    ) -> AppResult<WifiAcsResponse> {
        self.run_with_radio(
            req,
            default_band,
            SoftApChannelWidth::Auto,
            SoftApHwMode::Auto,
            wlan0_5ghz_sta_active_hint,
        )
        .await
    }

    pub async fn run_with_radio(
        &self,
        req: WifiAcsRequest,
        default_band: SoftApBand,
        channel_width: SoftApChannelWidth,
        hw_mode: SoftApHwMode,
        wlan0_5ghz_sta_active_hint: bool,
    ) -> AppResult<WifiAcsResponse> {
        let band = req.band.unwrap_or(default_band);
        let status_out = self
            .runner
            .run_ok(
                "hostapd_cli",
                ["-p", &self.hostapd_ctrl_dir, "-i", "ap0", "status"],
            )
            .await
            .unwrap_or_default();
        let current_channel = parse_hostapd_channel(&status_out);

        let link_out = self
            .runner
            .run_ok("iw", ["dev", "wlan0", "link"])
            .await
            .unwrap_or_default();
        let wlan0_5ghz_link = parse_wlan0_link_freq(&link_out).is_some_and(|f| f >= 5000);
        let scc_suppressed = matches!(band, SoftApBand::FiveGhz | SoftApBand::Dual)
            && (wlan0_5ghz_sta_active_hint || wlan0_5ghz_link);

        if scc_suppressed {
            self.logs.push(
                "INFO",
                "net::wifi_acs",
                "5 GHz ACS suppressed while wlan0 5 GHz STA repeater is active (SCC constraint)",
            );
            return Ok(WifiAcsResponse {
                suppressed: true,
                suppression_reason: Some(
                    "wlan0 5 GHz STA repeater active (MT6635 SCC constraint)".to_string(),
                ),
                current_channel,
                recommended_channel: current_channel,
                recommended_freq_mhz: current_channel.and_then(freq_for_channel),
                switched: false,
                scanned_at: now_rfc3339(),
                candidates: Vec::new(),
            });
        }

        let scan_out = self.scan_airwaves().await;
        let bsses = parse_iw_scan(&scan_out);
        let candidates = score_channels(band, &bsses);
        let best = candidates.first().cloned();
        let recommended_channel = best.as_ref().map(|c| c.channel);
        let recommended_freq_mhz = best.as_ref().map(|c| c.freq_mhz);

        let mut switched = false;
        if req.apply {
            if let (Some(ch), Some(freq)) = (recommended_channel, recommended_freq_mhz) {
                let should_switch = req.force || current_channel != Some(ch);
                if should_switch {
                    // Pass explicit HT/VHT/80MHz CSA parameters: LA7-5G hostapd sets
                    // CH_SWITCH_VHT_DISABLED (clearing ieee80211ac=0 while leaving
                    // ieee80211ax=1) whenever `chan_switch` omits `vht`.
                    let csa_args = build_chan_switch_args(
                        &self.hostapd_ctrl_dir,
                        CHAN_SWITCH_BEACON_COUNT,
                        ch,
                        freq,
                        channel_width,
                        hw_mode,
                    );
                    let primary = self.runner.run_ok("hostapd_cli", csa_args).await;
                    if let Err(err) = primary {
                        // Retry with 20 MHz + vht/ht before giving up so VHT isn't lost if
                        // a wider 80 MHz CSA is rejected by the driver on a restricted channel.
                        let fallback_args = build_chan_switch_args(
                            &self.hostapd_ctrl_dir,
                            CHAN_SWITCH_BEACON_COUNT,
                            ch,
                            freq,
                            SoftApChannelWidth::Mhz20,
                            hw_mode,
                        );
                        if self
                            .runner
                            .run_ok("hostapd_cli", fallback_args)
                            .await
                            .is_err()
                        {
                            return Err(err);
                        }
                    }
                    switched = true;
                    self.logs.push(
                        "INFO",
                        "net::wifi_acs",
                        &format!(
                            "hitless chan_switch ap0 {:?} -> ch {} ({} MHz)",
                            current_channel, ch, freq
                        ),
                    );
                }
            }
        }

        Ok(WifiAcsResponse {
            suppressed: false,
            suppression_reason: None,
            current_channel,
            recommended_channel,
            recommended_freq_mhz,
            switched,
            scanned_at: now_rfc3339(),
            candidates,
        })
    }

    async fn scan_airwaves(&self) -> String {
        for args in [
            ["dev", "wlan0", "scan", "dump"].as_slice(),
            ["dev", "wlan0", "scan"].as_slice(),
            ["dev", "ap0", "scan"].as_slice(),
        ] {
            if let Ok(out) = self.runner.run_ok("iw", args.iter().copied()).await {
                if out.contains("BSS ") || out.contains("freq:") {
                    return out;
                }
            }
        }
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_sim_mcc_to_iso_country_code() {
        assert_eq!(country_for_mcc("310410"), Some("US"));
        assert_eq!(country_for_mcc("26201"), Some("DE"));
        assert_eq!(country_for_mcc("44010"), Some("JP"));
        assert_eq!(country_for_mcc("23415"), Some("GB"));
        assert_eq!(country_for_mcc("000"), None);
        assert_eq!(country_for_mcc(""), None);
    }

    #[test]
    fn parses_iw_scan_and_scores_cleanest_non_dfs_5ghz_and_2ghz_channels() {
        let sample = "\
BSS aa:bb:cc:dd:ee:01(on wlan0)
\tfreq: 5745
\tsignal: -42.00 dBm
BSS aa:bb:cc:dd:ee:02(on wlan0)
\tfreq: 5745
\tsignal: -48.00 dBm
BSS aa:bb:cc:dd:ee:03(on wlan0)
\tfreq: 5765
\tsignal: -50.00 dBm
BSS aa:bb:cc:dd:ee:04(on wlan0)
\tfreq: 2412
\tsignal: -45.00 dBm
BSS aa:bb:cc:dd:ee:05(on wlan0)
\tfreq: 2437
\tsignal: -52.00 dBm
";
        let bsses = parse_iw_scan(sample);
        assert_eq!(bsses.len(), 5);
        assert_eq!(bsses[0].channel, 149);
        assert_eq!(bsses[0].rssi_dbm, -42);

        // UNII-3 (149-161) is congested -> UNII-1 (36-48) should win!
        let scores5 = score_channels(SoftApBand::FiveGhz, &bsses);
        assert!((36..=48).contains(&scores5[0].channel));
        assert!(scores5
            .iter()
            .all(|s| NON_DFS_5GHZ_CHANNELS.contains(&s.channel)));

        // 2.4 GHz: ch 1 and 6 occupied -> ch 11 should win!
        let scores2 = score_channels(SoftApBand::TwoFourGhz, &bsses);
        assert_eq!(scores2[0].channel, 11);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn acs_suppresses_5ghz_when_wlan0_5ghz_sta_active_and_runs_hitless_chan_switch() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let hostapd_log = dir.path().join("hostapd.log");
        let iw_script = "\
#!/bin/sh
if [ \"$3\" = \"link\" ]; then
  echo 'Not connected.'
  exit 0
fi
printf 'BSS 02:00:00:00:00:01(on wlan0)\\n\\tfreq: 5745\\n\\tsignal: -40.00 dBm\\n'
exit 0
";
        let hostapd_script = format!(
            "#!/bin/sh\necho \"$*\" >> \"{}\"\nif [ \"$5\" = \"status\" ]; then echo 'state=ENABLED\nchannel=149\nfreq=5745'; fi\nexit 0\n",
            hostapd_log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[("iw", iw_script), ("hostapd_cli", &hostapd_script)],
        );
        let engine = WifiAcsEngine::new(
            BinRunner::new(&bin),
            "/data/vendor/wifi/hostapd/ctrl".into(),
            LogRing::new(),
        );

        // Suppressed when wlan0 5 GHz STA hint is active (SCC constraint).
        let suppressed = engine
            .run(
                WifiAcsRequest {
                    apply: true,
                    band: Some(SoftApBand::FiveGhz),
                    force: false,
                },
                SoftApBand::FiveGhz,
                true,
            )
            .await
            .unwrap();
        assert!(suppressed.suppressed);
        assert!(!suppressed.switched);

        // When STA is inactive, applies hitless chan_switch 5 <freq> to UNII-1.
        std::fs::write(&hostapd_log, "").unwrap();
        let applied = engine
            .run(
                WifiAcsRequest {
                    apply: true,
                    band: Some(SoftApBand::FiveGhz),
                    force: false,
                },
                SoftApBand::FiveGhz,
                false,
            )
            .await
            .unwrap();
        assert!(!applied.suppressed);
        assert!(applied.switched);
        assert!((36..=48).contains(&applied.recommended_channel.unwrap()));
        let calls = std::fs::read_to_string(&hostapd_log).unwrap();
        assert!(calls.contains("-i ap0 chan_switch 5 5180"));
        assert!(
            calls.contains("center_freq1=5210 bandwidth=80 sec_channel_offset=1 ht vht"),
            "5 GHz CSA must preserve HT/VHT/80MHz flags so hostapd keeps ieee80211ac=1: {calls}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_sim_country_falls_back_to_iso_country_props_and_sync_writes_mt6635_proc() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("calls.log");
        let proc_dir = dir.path().join("proc_wlan");
        std::fs::create_dir_all(&proc_dir).unwrap();
        std::fs::write(proc_dir.join("country"), "Current Country Code: 12336\n").unwrap();
        let driver_proc = proc_dir.join("driver");
        std::fs::write(&driver_proc, "").unwrap();

        let getprop = "\
#!/bin/sh
case \"$1\" in
  gsm.sim.operator.numeric) echo ',99901' ;;
  gsm.operator.numeric) echo '' ;;
  gsm.sim.operator.iso-country) echo ',hk' ;;
  *) echo '' ;;
esac
exit 0
";
        let log_stub = format!(
            "#!/bin/sh\necho \"$0 $*\" >> \"{}\"\nexit 0\n",
            log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[("getprop", getprop), ("cmd", &log_stub), ("iw", &log_stub)],
        );
        let runner = BinRunner::new(&bin);
        assert_eq!(resolve_sim_country(&runner).await.as_deref(), Some("HK"));

        let lock = Arc::new(Mutex::new(()));
        let res = sync_regulatory_country_with_proc(
            &runner,
            None,
            true,
            &proc_dir,
            &driver_proc,
            &lock,
            &LogRing::new(),
        )
        .await;
        assert_eq!(res.as_deref(), Some("HK"));
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("wifi force-country-code enabled HK"));
        assert!(calls.contains("reg set HK"));
        assert_eq!(
            std::fs::read_to_string(proc_dir.join("country")).unwrap(),
            "HK\n"
        );
        assert_eq!(std::fs::read_to_string(&driver_proc).unwrap(), "COUNTRY HK");
    }

    #[test]
    fn parses_dual_sim_iso_country_props_and_rejects_world_00() {
        assert_eq!(parse_iso_country_prop(",hk").as_deref(), Some("HK"));
        assert_eq!(parse_iso_country_prop("00, us ").as_deref(), Some("US"));
        assert_eq!(parse_iso_country_prop("00,"), None);
        assert_eq!(parse_iso_country_prop("123"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sync_regulatory_country_invokes_cmd_wifi_force_country_code_and_iw() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("calls.log");
        let script = format!(
            "#!/bin/sh\necho \"$0 $*\" >> \"{}\"\nexit 0\n",
            log.display()
        );
        crate::test_support::write_sh_stubs(&bin, &[("cmd", &script), ("iw", &script)]);
        let res =
            sync_regulatory_country(&BinRunner::new(&bin), Some("JP"), false, &LogRing::new())
                .await;
        assert_eq!(res.as_deref(), Some("JP"));
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("wifi force-country-code enabled JP"));
        assert!(calls.contains("reg set JP"));
    }
}
