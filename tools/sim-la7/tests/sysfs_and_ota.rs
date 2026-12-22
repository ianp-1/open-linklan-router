use std::fs;
use std::process::Command;

use ring::signature::{UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha256};
use sim_la7::fixtures::Fixtures;
use sim_la7::ota::{MockOtaServer, OtaBehavior, OtaConfig, OtaManifest};
use sim_la7::sysfs::FakeSysfs;

#[test]
fn fake_sysfs_populates_all_nodes_ticks_and_enforces_smart_charging_cutoff() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixtures = Fixtures::bundled().unwrap();

    FakeSysfs::populate(root, &fixtures).unwrap();

    assert_eq!(
        fs::read_to_string(root.join("class/power_supply/battery/charge_full_design"))
            .unwrap()
            .trim(),
        "294000"
    );
    assert_eq!(
        fs::read_to_string(root.join("class/power_supply/battery/charge_full"))
            .unwrap()
            .trim(),
        "2946000"
    );

    let mut inactive = 0;
    for z in 0..=22 {
        let temp: i64 =
            fs::read_to_string(root.join(format!("class/thermal/thermal_zone{z}/temp")))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
        if temp == -127000 {
            inactive += 1;
        }
    }
    assert_eq!(inactive, 14);

    for iface in ["ccmni0", "ccmni1", "ap0", "rndis0", "tailscale0"] {
        for stat in &fixtures.sysfs.net_statistics_files {
            assert!(root
                .join(format!("class/net/{iface}/statistics/{stat}"))
                .is_file());
        }
    }

    FakeSysfs::set_battery_capacity(root, 78).unwrap();
    fs::write(root.join("devices/platform/charger/enable_sc"), "1\n").unwrap();
    fs::write(root.join("devices/platform/charger/sc_tuisoc"), "80\n").unwrap();

    let rx_before: u64 = fs::read_to_string(root.join("class/net/ccmni1/statistics/rx_bytes"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    FakeSysfs::tick_once(root, 4096).unwrap();
    let rx_after: u64 = fs::read_to_string(root.join("class/net/ccmni1/statistics/rx_bytes"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(rx_after > rx_before);
    assert_eq!(
        fs::read_to_string(root.join("class/power_supply/battery/capacity"))
            .unwrap()
            .trim(),
        "79"
    );
    assert_eq!(
        fs::read_to_string(root.join("class/power_supply/battery/status"))
            .unwrap()
            .trim(),
        "Charging"
    );

    FakeSysfs::tick_once(root, 4096).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("class/power_supply/battery/capacity"))
            .unwrap()
            .trim(),
        "80"
    );
    assert_eq!(
        fs::read_to_string(root.join("class/power_supply/battery/status"))
            .unwrap()
            .trim(),
        "Not charging"
    );

    assert!(root.join("proc/net/wlan/driver").is_file());
    assert!(root.join("proc/net/wlan/cfg").is_file());
    assert_eq!(
        fs::read_to_string(root.join("class/net/ap0/flags"))
            .unwrap()
            .trim(),
        "0x1003"
    );
    let uevent = fs::read_to_string(root.join("class/power_supply/battery/uevent")).unwrap();
    assert!(
        uevent.lines().any(|l| l == "POWER_SUPPLY_NAME=battery")
            && uevent
                .lines()
                .any(|l| l == "POWER_SUPPLY_STATUS=Not charging"),
        "expected newline-separated KEY=VALUE uevent, got:\n{uevent}"
    );
}

#[tokio::test]
async fn mock_ota_server_signs_manifest_and_serves_valid_crash_unhealthy_binaries() {
    let ota = MockOtaServer::bind(
        "127.0.0.1:0".parse().unwrap(),
        OtaConfig {
            version: "1.2.0".to_string(),
            build_seq: 99,
            behavior: OtaBehavior::Valid,
            ..OtaConfig::default()
        },
    )
    .await
    .unwrap();
    let base_url = ota.base_url().to_string();
    let pubkey_bytes = ota.public_key_bytes().to_vec();
    let state_handle = ota.state.clone();
    let sd = ota.shutdown_handle();
    tokio::spawn(async move {
        let _ = ota.run().await;
    });

    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::new();
    let manifest_bytes = client
        .get(format!("{base_url}/manifest.v1.json"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let sig_bytes = client
        .get(format!("{base_url}/manifest.v1.json.sig"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let bin_bytes = client
        .get(format!("{base_url}/binary"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();

    UnparsedPublicKey::new(&ED25519, &pubkey_bytes)
        .verify(&manifest_bytes, &sig_bytes)
        .unwrap();
    let manifest: OtaManifest = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest.schema, 1);
    assert_eq!(manifest.build_seq, 99);
    assert_eq!(manifest.binary_size, bin_bytes.len());
    assert_eq!(
        manifest.binary_sha256,
        hex::encode(Sha256::digest(&bin_bytes))
    );

    let dir = tempfile::tempdir().unwrap();
    let bin_path = dir.path().join("slot-b");
    fs::write(&bin_path, &bin_bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let valid_hc = Command::new(&bin_path)
        .arg("--healthcheck")
        .status()
        .unwrap();
    assert!(valid_hc.success());

    state_handle.config.lock().unwrap().behavior = OtaBehavior::Crash;
    let crash_bytes = client
        .get(format!("{base_url}/binary"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    fs::write(&bin_path, &crash_bytes).unwrap();
    let crash_status = Command::new(&bin_path).status().unwrap();
    assert!(!crash_status.success());

    state_handle.config.lock().unwrap().behavior = OtaBehavior::Unhealthy;
    let unhealthy_bytes = client
        .get(format!("{base_url}/binary"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    fs::write(&bin_path, &unhealthy_bytes).unwrap();
    let unhealthy_hc = Command::new(&bin_path)
        .arg("--healthcheck")
        .status()
        .unwrap();
    assert!(!unhealthy_hc.success());

    let poisoned_cfg = state_handle.config.clone();
    let _ = std::panic::catch_unwind(move || {
        let _guard = poisoned_cfg.lock().unwrap();
        panic!("intentional poison");
    });
    for path in ["manifest.v1.json", "manifest.v1.json.sig", "binary"] {
        let resp = client
            .get(format!("{base_url}/{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 500, "expected HTTP 500 for {path}");
    }

    sd.notify_waiters();
}
