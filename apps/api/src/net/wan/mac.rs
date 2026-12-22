use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rand::rngs::SysRng;
use rand::TryRng;

use crate::config::write_json_atomic_sync;
use crate::error::{AppError, AppResult};
use crate::net::util::load_json_or_default;
use crate::redact::LogRedactor;
use crate::shim_exec::BinRunner;
use crate::types::WanMacSource;

use super::wifi_sta::WifiStaController;

const FACTORY_MAC_FILE: &str = "state/mac_factory.json";

/// Generates a random locally-administered unicast IEEE 802 MAC address.
pub fn generate_random_unicast_mac() -> String {
    let mut bytes = [0u8; 6];
    SysRng
        .try_fill_bytes(&mut bytes)
        .expect("OS RNG unavailable");
    bytes[0] = (bytes[0] & 0xfe) | 0x02;
    if bytes == [0x02, 0, 0, 0, 0, 0] {
        bytes[5] = 0x01;
    }
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    )
}

pub fn iface_for_mac_source(source: WanMacSource) -> &'static str {
    match source {
        WanMacSource::Wifi => "wlan0",
        WanMacSource::Ethernet => "eth0",
    }
}

/// Validates and normalizes a unicast IEEE 802 MAC address into lowercase colon-hex form.
/// Accepts either `:` or `-` separators consistently across all 6 octets.
pub fn parse_unicast_mac(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    let sep = if trimmed.contains(':') && !trimmed.contains('-') {
        ':'
    } else if trimmed.contains('-') && !trimmed.contains(':') {
        '-'
    } else {
        return Err(AppError::bad_request(
            "MAC address must be 6 hex octets separated by ':' or '-'",
        ));
    };
    let parts: Vec<&str> = trimmed.split(sep).collect();
    if parts.len() != 6 {
        return Err(AppError::bad_request(
            "MAC address must contain exactly 6 octets",
        ));
    }
    let mut bytes = [0u8; 6];
    for (idx, part) in parts.iter().enumerate() {
        if part.len() != 2 || !part.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(AppError::bad_request(
                "each MAC octet must be 2 hexadecimal digits",
            ));
        }
        bytes[idx] = u8::from_str_radix(part, 16)
            .map_err(|_| AppError::bad_request("invalid hexadecimal octet in MAC address"))?;
    }
    if bytes == [0u8; 6] {
        return Err(AppError::bad_request("MAC address cannot be all zeros"));
    }
    if bytes == [0xff; 6] {
        return Err(AppError::bad_request("MAC address cannot be broadcast"));
    }
    if (bytes[0] & 0x01) != 0 {
        return Err(AppError::bad_request(
            "MAC address must be unicast (first octet LSB must be 0)",
        ));
    }
    Ok(format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    ))
}

pub fn read_iface_mac(sysfs_root: &Path, iface: &str) -> Option<String> {
    let raw = fs::read_to_string(sysfs_root.join("class/net").join(iface).join("address")).ok()?;
    parse_unicast_mac(&raw).ok()
}

pub fn load_factory_mac(data_dir: &Path, iface: &str) -> Option<String> {
    let map: BTreeMap<String, String> = load_json_or_default(&data_dir.join(FACTORY_MAC_FILE));
    map.get(iface).and_then(|m| parse_unicast_mac(m).ok())
}

/// Captures the original interface MAC once into `state/mac_factory.json` (`0o600`).
/// Existing entries for `iface` are immutable so repeated overrides never clobber the factory MAC.
pub fn snapshot_factory_mac(
    data_dir: &Path,
    sysfs_root: &Path,
    iface: &str,
) -> AppResult<Option<String>> {
    let path = data_dir.join(FACTORY_MAC_FILE);
    let mut map: BTreeMap<String, String> = load_json_or_default(&path);
    if let Some(existing) = map.get(iface) {
        return Ok(Some(existing.clone()));
    }
    let Some(current) = read_iface_mac(sysfs_root, iface) else {
        return Ok(None);
    };
    map.insert(iface.to_string(), current.clone());
    write_json_atomic_sync(&path, &map, 0o600)?;
    Ok(Some(current))
}

pub async fn apply_iface_mac(
    runner: &BinRunner,
    iface: &str,
    mac: &str,
    disconnect_wifi_first: bool,
    wifi: &WifiStaController,
) -> AppResult<()> {
    let normalized = parse_unicast_mac(mac)?;
    if disconnect_wifi_first && iface == "wlan0" {
        let _ = wifi.disconnect().await;
    }
    runner
        .run_ok("ip", ["link", "set", "dev", iface, "down"])
        .await
        .map_err(|e| {
            AppError::internal(format!(
                "failed to bring {iface} down for MAC update: {}",
                LogRedactor::redact(&e.to_string())
            ))
        })?;
    let set_res = runner
        .run_ok("ip", ["link", "set", "dev", iface, "address", &normalized])
        .await;
    let up_res = runner
        .run_ok("ip", ["link", "set", "dev", iface, "up"])
        .await;
    if let Err(e) = set_res {
        return Err(AppError::internal(format!(
            "failed to set {iface} MAC address: {}",
            LogRedactor::redact(&e.to_string())
        )));
    }
    if let Err(e) = up_res {
        return Err(AppError::internal(format!(
            "failed to bring {iface} back up after MAC update: {}",
            LogRedactor::redact(&e.to_string())
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes_unicast_macs() {
        assert_eq!(
            parse_unicast_mac("02:AA:BB:CC:DD:EE").unwrap(),
            "02:aa:bb:cc:dd:ee"
        );
        assert_eq!(
            parse_unicast_mac(" 02-00-00-00-00-AB ").unwrap(),
            "02:00:00:00:00:ab"
        );
        for bad in [
            "",
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
            "01:00:5e:00:00:01",
            "03:aa:bb:cc:dd:ee",
            "02:aa:bb:cc:dd",
            "02:aa:bb:cc:dd:ee:01",
            "02:aa-bb:cc:dd:ee",
            "02:zz:bb:cc:dd:ee",
            "02aabbccddee",
        ] {
            assert!(
                parse_unicast_mac(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[test]
    fn factory_mac_snapshot_is_immutable_per_iface() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let sys = dir.path().join("sys");
        let eth_addr = sys.join("class/net/eth0/address");
        fs::create_dir_all(eth_addr.parent().unwrap()).unwrap();
        fs::write(&eth_addr, "02:00:00:00:00:11\n").unwrap();

        let first = snapshot_factory_mac(&data, &sys, "eth0").unwrap();
        assert_eq!(first.as_deref(), Some("02:00:00:00:00:11"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(data.join(FACTORY_MAC_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Simulate subsequent override visible in sysfs; snapshot MUST keep original entry.
        fs::write(&eth_addr, "02:00:00:00:00:99\n").unwrap();
        let second = snapshot_factory_mac(&data, &sys, "eth0").unwrap();
        assert_eq!(second.as_deref(), Some("02:00:00:00:00:11"));
        assert_eq!(
            load_factory_mac(&data, "eth0").as_deref(),
            Some("02:00:00:00:00:11")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apply_iface_mac_runs_ip_link_sequence_and_disconnects_wifi() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("calls.log");
        let ip_sh = format!(
            "#!/bin/sh\necho \"ip $@\" >> \"{}\"\nexit 0\n",
            log.display()
        );
        let cmd_sh = format!(
            "#!/bin/sh\necho \"cmd $@\" >> \"{}\"\nexit 0\n",
            log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("ip", &ip_sh),
                ("cmd", &cmd_sh),
                ("am", "#!/bin/sh\nexit 0\n"),
            ],
        );
        let runner = BinRunner::new(&bin);
        let wifi = WifiStaController::new(
            runner.clone(),
            dir.path().to_path_buf(),
            dir.path().join("ctrl"),
            crate::redact::LogRing::new(),
        );
        apply_iface_mac(&runner, "wlan0", "02:00:00:00:00:AB", true, &wifi)
            .await
            .unwrap();
        let calls = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert!(lines[0].contains("cmd wifi disconnect"));
        assert!(lines[1].contains("ip link set dev wlan0 down"));
        assert!(lines[2].contains("ip link set dev wlan0 address 02:00:00:00:00:ab"));
        assert!(lines[3].contains("ip link set dev wlan0 up"));
    }
}
