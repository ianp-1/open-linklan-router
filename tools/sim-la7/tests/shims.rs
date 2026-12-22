use std::fs::{self, OpenOptions};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sim_la7::fixtures::Fixtures;
use sim_la7::shims::{
    execute_shim, install_shims, sim_slot_sidecar_path, ShimLedger, MAX_SHIM_INVOCATIONS,
    SHIM_TOOLS,
};
use tempfile::TempDir;

fn sim_la7_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_sim-la7"))
}

fn setup_shims() -> (TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let state_file = dir.path().join("shims.json");
    let fixtures = Fixtures::bundled().unwrap();
    install_shims(&bin, &state_file, &sim_la7_bin(), &fixtures, true).unwrap();
    (dir, bin, state_file)
}

fn run_shim(bin_dir: &Path, tool: &str, args: &[&str]) -> Output {
    Command::new(bin_dir.join(tool))
        .args(args)
        .output()
        .expect("run shim")
}

fn run_line(bin_dir: &Path, tool: &str, line: &str) -> Output {
    let args: Vec<&str> = line.split_whitespace().collect();
    run_shim(bin_dir, tool, &args)
}

fn assert_ok(bin_dir: &Path, tool: &str, line: &str) {
    let out = run_line(bin_dir, tool, line);
    assert!(
        out.status.success(),
        "{tool} {line} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn assert_err(bin_dir: &Path, tool: &str, line: &str) {
    let out = run_line(bin_dir, tool, line);
    assert!(!out.status.success(), "expected failure for {tool} {line}");
}

#[test]
fn android_shims_record_mutations_and_verify_zero_diff_restoration() {
    let (_dir, bin, state_file) = setup_shims();
    for tool in SHIM_TOOLS {
        assert!(bin.join(tool).is_file(), "missing shim {tool}");
    }

    let settings_out = run_line(&bin, "settings", "get global tether_offload_disabled");
    assert_eq!(String::from_utf8_lossy(&settings_out.stdout).trim(), "null");
    let atci_out = run_line(&bin, "getprop", "persist.vendor.service.atci.sim");
    assert_eq!(String::from_utf8_lossy(&atci_out.stdout).trim(), "0");
    let nat6 = run_line(&bin, "ip6tables", "-t nat -S");
    assert_ne!(nat6.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&nat6.stderr).contains("Table does not exist"));

    for (t, line) in [
        ("settings", "put global tether_offload_disabled 1"),
        ("settings", "put system screen_brightness 180"),
        ("settings", "put system screen_off_timeout 25000"),
        (
            "ip",
            "-4 rule add pref 5000 fwmark 0x80000/0x80000 lookup ccmni1",
        ),
        (
            "ip",
            "-6 rule add pref 5000 fwmark 0x80000/0x80000 lookup ccmni1",
        ),
        ("iptables", "-N LINKLAN_FWD"),
        ("iptables", "-A LINKLAN_FWD -i ap0 -j ACCEPT"),
        ("ip6tables", "-A FORWARD -i ap0 -o ccmni1 -j DROP"),
        ("pm", "disable-user --user 0 cn.kte.mifi"),
        (
            "cmd",
            "package set-home-activity com.openlinklan.lcd/.LcdActivity",
        ),
        ("setprop", "persist.vendor.service.atci.sim 1"),
    ] {
        assert_ok(&bin, t, line);
    }
    assert!(
        String::from_utf8_lossy(&run_line(&bin, "dumpsys", "tethering").stdout)
            .contains("enableBpfOffload: false")
    );
    assert_err(&bin, "setprop", "persist.sys.usb.config none");
    assert!(!ShimLedger::load(&state_file)
        .unwrap()
        .diff_baseline(None)
        .is_clean());

    for (t, line) in [
        ("settings", "delete global tether_offload_disabled"),
        ("settings", "put system screen_brightness 102"),
        ("settings", "put system screen_off_timeout 60000"),
        (
            "ip",
            "-4 rule del pref 5000 fwmark 0x80000/0x80000 lookup ccmni1",
        ),
        (
            "ip",
            "-6 rule del pref 5000 fwmark 0x80000/0x80000 lookup ccmni1",
        ),
        ("iptables", "-F LINKLAN_FWD"),
        ("iptables", "-X LINKLAN_FWD"),
        ("ip6tables", "-D FORWARD -i ap0 -o ccmni1 -j DROP"),
        ("pm", "enable cn.kte.mifi"),
        (
            "cmd",
            "package set-home-activity com.android.launcher3/.uioverrides.QuickstepLauncher",
        ),
        ("setprop", "persist.vendor.service.atci.sim 0"),
    ] {
        assert_ok(&bin, t, line);
    }

    let clean = ShimLedger::load(&state_file).unwrap().diff_baseline(None);
    assert!(clean.is_clean(), "expected zero diff, got {clean:?}");
    let diff_cli = Command::new(sim_la7_bin())
        .args(["android-shims", "diff", "--state-file"])
        .arg(&state_file)
        .output()
        .unwrap();
    assert!(diff_cli.status.success());
}

#[test]
fn android_shims_enforce_iptables_checks_pm_flags_and_protected_guards() {
    let (_dir, bin, _state_file) = setup_shims();

    assert_err(&bin, "iptables", "-C INPUT -p tcp --dport 8882 -j DROP");
    assert_err(&bin, "ip6tables", "-C FORWARD -i ap0 -o ccmni1 -j DROP");
    assert_ok(&bin, "iptables", "-A INPUT -p tcp --dport 8882 -j DROP");
    assert_ok(&bin, "iptables", "-C INPUT -p tcp --dport 8882 -j DROP");

    for bad in [
        "-A NONEXISTENT_CHAIN -j ACCEPT",
        "-I NONEXISTENT_CHAIN 1 -j ACCEPT",
        "-A INPUT",
        "-I INPUT 1",
        "-D NONEXISTENT_CHAIN -j ACCEPT",
        "-F NONEXISTENT_CHAIN",
        "-X NONEXISTENT_CHAIN",
        "-X INPUT",
        "-P tetherctrl_FORWARD DROP",
        "-P NONEXISTENT_CHAIN DROP",
        "--bogus-flag",
    ] {
        assert_err(&bin, "iptables", bad);
    }

    let list_n = run_line(&bin, "iptables", "-L -n");
    assert!(list_n.status.success());
    assert!(
        String::from_utf8_lossy(&list_n.stdout).contains("-A INPUT -p tcp --dport 8882 -j DROP")
    );
    let save_n = run_line(&bin, "iptables", "-S -n");
    assert!(save_n.status.success());
    assert!(String::from_utf8_lossy(&save_n.stdout).contains("-P INPUT ACCEPT"));
    let chain_n = run_line(&bin, "iptables", "-L INPUT -n");
    assert!(chain_n.status.success());
    assert!(String::from_utf8_lossy(&chain_n.stdout).contains("--dport 8882"));

    for (t, line) in [
        ("pm", "install -r /data/local/tmp/boot-stub.apk"),
        ("pm", "install -r /data/local/tmp/open-linklan-lcd.apk"),
        ("pm", "disable-user --user 0 cn.kte.mifi"),
        ("pm", "enable --user 0 cn.kte.mifi"),
        ("pm", "uninstall --user 0 com.openlinklan.lcd"),
        ("pm", "uninstall com.openlinklan.bootstub"),
    ] {
        assert_ok(&bin, t, line);
    }
    for pkg in ["com.openlinklan.bootstub", "com.android.networkstack"] {
        assert_err(&bin, "pm", &format!("disable-user --user 0 {pkg}"));
    }
    for svc in [
        "surfaceflinger",
        "adbd",
        "mtkfusionrild",
        "netd",
        "kted",
        "ccci_mdinit",
        "thermal_manager",
    ] {
        assert_err(&bin, "setprop", &format!("ctl.stop {svc}"));
    }
    assert_ok(&bin, "setprop", "ctl.stop boa");
}

#[test]
fn ip_rule_del_handles_missing_pref_mismatch_and_invalid_priority_safely() {
    let (_dir, bin, state_file) = setup_shims();
    let baseline_rules = ShimLedger::load(&state_file).unwrap().baseline.ip_rules_v4;
    assert!(!baseline_rules.is_empty());

    assert_err(&bin, "ip", "rule del pref 5000");
    assert_eq!(
        ShimLedger::load(&state_file).unwrap().current.ip_rules_v4,
        baseline_rules
    );
    assert_err(&bin, "ip", "rule del pref abc");
    assert_err(&bin, "ip", "rule del pref");
    assert_err(&bin, "ip", "rule del");

    assert_ok(
        &bin,
        "ip",
        "rule add pref 5000 fwmark 0x80000/0x80000 lookup ccmni1",
    );
    assert_err(
        &bin,
        "ip",
        "rule del pref 9999 fwmark 0x80000/0x80000 lookup ccmni1",
    );
    assert!(ShimLedger::load(&state_file)
        .unwrap()
        .current
        .ip_rules_v4
        .contains(&"5000: from all fwmark 0x80000/0x80000 lookup ccmni1".into()));

    assert_ok(&bin, "ip", "rule del pref 5000");
    assert_eq!(
        ShimLedger::load(&state_file).unwrap().current.ip_rules_v4,
        baseline_rules
    );
}

#[test]
fn readonly_shims_never_rewrite_ledger_or_sidecar_and_sidecar_skips_unchanged_slot() {
    let (_dir, _bin, state_file) = setup_shims();
    let sidecar = sim_slot_sidecar_path(&state_file);
    let state_before = fs::read(&state_file).unwrap();
    let sidecar_before = fs::read(&sidecar).unwrap();
    #[cfg(unix)]
    let (state_ino, sidecar_ino) = (
        fs::metadata(&state_file).unwrap().ino(),
        fs::metadata(&sidecar).unwrap().ino(),
    );

    let readonly_cmds = [
        ("getprop", "persist.vendor.service.atci.sim"),
        ("settings", "get global tether_offload_disabled"),
        ("settings", "get system screen_brightness"),
        ("input", "keyevent 223"),
        ("ip", "route"),
        ("ip", "neigh"),
        ("ip", "rule"),
        ("ip", "rule show"),
        ("ip", "rule list"),
        ("iptables", "-L -n"),
        ("iptables", "-S"),
        ("iptables", "-C INPUT -p tcp --dport 9999 -j DROP"),
        ("ip6tables", "-L"),
        ("pm", "list packages"),
        ("cmd", "package resolve-activity"),
        ("hostapd_cli", "status"),
        ("hostapd_cli", "all_sta"),
        ("dumpsys", "tethering"),
        ("tailscaled", "--version"),
        ("tailscaled", "--help"),
        ("tailscaled", "status"),
        ("am", "broadcast -a test"),
        ("ndc", "netd check"),
        ("tc", "qdisc show"),
        ("ping", "-c 2 -W 2 1.1.1.1"),
        ("ping6", "-c 2 -W 2 2001:db8::1"),
        ("traceroute6", "-m 5 2001:db8::1"),
    ];
    for (tool, line) in readonly_cmds {
        let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        let _ = execute_shim(tool, &args, &state_file).unwrap();
    }

    assert_eq!(fs::read(&state_file).unwrap(), state_before);
    assert_eq!(fs::read(&sidecar).unwrap(), sidecar_before);
    #[cfg(unix)]
    {
        assert_eq!(fs::metadata(&state_file).unwrap().ino(), state_ino);
        assert_eq!(fs::metadata(&sidecar).unwrap().ino(), sidecar_ino);
    }
    let ledger = ShimLedger::load(&state_file).unwrap();
    assert!(ledger.invocations.is_empty());
    assert!(!ledger.current.tailscale.running);

    execute_shim(
        "setprop",
        &["test.unrelated".into(), "1".into()],
        &state_file,
    )
    .unwrap();
    assert_eq!(ShimLedger::load(&state_file).unwrap().invocations.len(), 1);
    #[cfg(unix)]
    assert_eq!(fs::metadata(&sidecar).unwrap().ino(), sidecar_ino);

    execute_shim(
        "setprop",
        &["persist.vendor.service.atci.sim".into(), "1".into()],
        &state_file,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&sidecar).unwrap(), "1");
}

#[test]
fn rejected_and_unknown_shims_never_acquire_lock_rewrite_disk_or_mutate_tailscale() {
    let (_dir, _bin, state_file) = setup_shims();
    let lock_path = PathBuf::from(format!("{}.lock", state_file.display()));
    let _ = fs::remove_file(&lock_path);
    let state_before = fs::read(&state_file).unwrap();

    for (tool, args) in [
        ("setprop", vec!["persist.sys.usb.config", "none"]),
        ("setprop", vec!["ctl.stop", "adbd"]),
        ("pm", vec!["disable-user", "--user", "0", "adbd"]),
        ("pm", vec!["disable-user", "--bogus", "cn.kte.mifi"]),
        ("ip", vec!["rule", "del", "pref", "9999"]),
        ("ip", vec!["rule", "add", "pref", "abc"]),
        ("iptables", vec!["-A", "NO_SUCH_CHAIN", "-j", "ACCEPT"]),
        ("iptables", vec!["-D", "INPUT", "-j", "NONEXISTENT"]),
        ("tailscaled", vec!["unknown-subcommand"]),
    ] {
        let vec_args: Vec<String> = args.into_iter().map(str::to_string).collect();
        let out = execute_shim(tool, &vec_args, &state_file).unwrap();
        assert_ne!(out.exit_code, 0, "expected failure for {tool}");
    }

    assert!(!lock_path.exists(), "rejected commands should not lock");
    assert_eq!(fs::read(&state_file).unwrap(), state_before);
    let ledger = ShimLedger::load(&state_file).unwrap();
    assert!(!ledger.current.tailscale.running);
    assert!(ledger.invocations.is_empty());

    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    lock_file.lock().unwrap();
    let out = execute_shim(
        "setprop",
        &["persist.sys.usb.config".into(), "none".into()],
        &state_file,
    )
    .unwrap();
    assert_ne!(out.exit_code, 0);
    lock_file.unlock().unwrap();
}

#[test]
fn android_shims_concurrent_locking_and_bounded_invocations() {
    let (dir, bin, state_file) = setup_shims();
    for i in 0..10 {
        assert_ok(&bin, "setprop", &format!("first.key.{i} ok"));
    }
    std::thread::scope(|s| {
        for t in 0..6 {
            let bin_ref = &bin;
            s.spawn(move || {
                for j in 0..10 {
                    assert_ok(bin_ref, "setprop", &format!("proc.key.{t}.{j} ok"));
                }
            });
        }
        for t in 0..8 {
            let sf = &state_file;
            s.spawn(move || {
                for j in 0..60 {
                    let out =
                        execute_shim("setprop", &[format!("inproc.key.{t}.{j}"), "ok".into()], sf)
                            .unwrap();
                    assert_eq!(out.exit_code, 0);
                }
            });
        }
    });

    let ledger = ShimLedger::load(&state_file).unwrap();
    assert_eq!(ledger.invocations.len(), MAX_SHIM_INVOCATIONS);
    for i in 0..10 {
        let evicted = format!("first.key.{i}");
        assert!(!ledger
            .invocations
            .iter()
            .any(|v| v.args.first() == Some(&evicted)));
    }
    for (t, j) in (0..6).flat_map(|t| (0..10).map(move |j| (t, j))) {
        assert_eq!(
            ledger
                .current
                .props
                .get(&format!("proc.key.{t}.{j}"))
                .map(String::as_str),
            Some("ok")
        );
    }
    for (t, j) in (0..8).flat_map(|t| (0..60).map(move |j| (t, j))) {
        assert_eq!(
            ledger
                .current
                .props
                .get(&format!("inproc.key.{t}.{j}"))
                .map(String::as_str),
            Some("ok")
        );
    }
    assert!(!dir.path().join("shims.json.tmp").exists());
}

#[cfg(unix)]
#[test]
fn install_shims_replaces_symlinks_without_modifying_target() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let target = dir.path().join("host-ip-sentinel");
    fs::write(&target, "ORIGINAL_HOST_BINARY").unwrap();
    let link = bin.join("ip");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let state_file = dir.path().join("shims.json");
    let fixtures = Fixtures::bundled().unwrap();
    install_shims(&bin, &state_file, &sim_la7_bin(), &fixtures, true).unwrap();

    assert_eq!(fs::read_to_string(&target).unwrap(), "ORIGINAL_HOST_BINARY");
    assert!(!fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn ping_ping6_and_traceroute6_shims_return_parseable_sim_output() {
    let (_dir, bin, state_file) = setup_shims();

    let p4 = run_line(&bin, "ping", "-c 3 -W 2 1.1.1.1");
    assert!(p4.status.success());
    let p4_out = String::from_utf8_lossy(&p4.stdout);
    assert!(p4_out.contains("64 bytes from 1.1.1.1: icmp_seq=1"));
    assert!(p4_out.contains("3 packets transmitted, 3 received, 0% packet loss"));
    assert!(p4_out.contains("rtt min/avg/max/mdev ="));

    let hop1 = run_line(&bin, "ping", "-c 1 -W 1 -t 1 1.1.1.1");
    assert_eq!(hop1.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&hop1.stdout)
        .contains("From 192.0.2.1 icmp_seq=1 Time to live exceeded"));

    let hop2 = run_line(&bin, "ping", "-c 1 -W 1 -t 2 1.1.1.1");
    assert_eq!(hop2.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&hop2.stdout)
        .contains("From 198.51.100.1 icmp_seq=1 Time to live exceeded"));

    let hop3 = run_line(&bin, "ping", "-c 1 -W 1 -t 3 1.1.1.1");
    assert!(hop3.status.success());
    assert!(String::from_utf8_lossy(&hop3.stdout).contains("64 bytes from 1.1.1.1: icmp_seq=1"));

    let p6 = run_line(&bin, "ping6", "-c 2 -W 2 2001:db8::1");
    assert!(p6.status.success());
    let p6_out = String::from_utf8_lossy(&p6.stdout);
    assert!(p6_out.contains("64 bytes from 2001:db8::1: icmp_seq=1"));
    assert!(p6_out.contains("2 packets transmitted, 2 received, 0% packet loss"));

    let hop1_v6 = run_line(&bin, "ping6", "-c 1 -W 1 -t 1 2001:db8::1");
    assert_eq!(hop1_v6.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&hop1_v6.stdout).contains("Time exceeded: Hop limit"));

    let tr6 = run_line(&bin, "traceroute6", "-m 5 -w 2 2001:db8::10");
    assert!(tr6.status.success());
    let tr6_out = String::from_utf8_lossy(&tr6.stdout);
    assert!(tr6_out.contains("traceroute to 2001:db8::10 (2001:db8::10), 5 hops max"));
    assert!(tr6_out.contains(" 1  2001:db8::1"));
    assert!(tr6_out.contains(" 2  2001:db8::2"));
    assert!(tr6_out.contains(" 3  2001:db8::10"));

    assert_err(&bin, "ping", "-c 1 bad;host");
    assert_err(&bin, "traceroute6", "-m 5 -badflag");
    assert!(ShimLedger::load(&state_file)
        .unwrap()
        .invocations
        .is_empty());
}

#[test]
fn tc_shim_records_mutations_and_restores_zero_diff() {
    let (_dir, bin, state_file) = setup_shims();

    assert_ok(
        &bin,
        "tc",
        "qdisc add dev ap0 root handle 1: htb default 99",
    );
    assert_ok(
        &bin,
        "tc",
        "class add dev ap0 parent 1: classid 1:10 htb rate 10mbit ceil 10mbit",
    );
    assert_ok(
        &bin,
        "tc",
        "class replace dev ap0 parent 1: classid 1:10 htb rate 5mbit ceil 5mbit",
    );
    assert_ok(&bin, "tc", "filter add dev ap0 protocol ip parent 1:0 prio 1 u32 match ip dst 192.168.43.10/32 flowid 1:10");

    let shown = run_line(&bin, "tc", "class show dev ap0");
    assert!(shown.status.success());
    let shown_out = String::from_utf8_lossy(&shown.stdout);
    assert!(shown_out.contains("rate 5mbit"));
    assert!(!shown_out.contains("rate 10mbit"));

    let dirty = ShimLedger::load(&state_file).unwrap();
    assert!(dirty.diff_baseline(None).tc_rules_changed);
    assert!(!dirty.diff_baseline(None).is_clean());
    assert_eq!(
        dirty.invocations.iter().filter(|i| i.tool == "tc").count(),
        4
    );

    assert_ok(&bin, "tc", "qdisc del dev ap0 root");
    let clean = ShimLedger::load(&state_file).unwrap().diff_baseline(None);
    assert!(!clean.tc_rules_changed);
    assert!(
        clean.is_clean(),
        "expected zero diff after tc teardown, got {clean:?}"
    );
}

#[test]
fn wave3_linklan_iptables_chains_track_diff_and_restore_cleanly() {
    let (_dir, bin, state_file) = setup_shims();

    let setup_cmds = [
        ("iptables", "-N LINKLAN_USER_FW"),
        ("iptables", "-I FORWARD 1 -j LINKLAN_USER_FW"),
        ("iptables", "-A LINKLAN_USER_FW -s 198.51.100.10 -j DROP"),
        ("iptables", "-t nat -N LINKLAN_PORTFWD"),
        ("iptables", "-t nat -I PREROUTING 1 -j LINKLAN_PORTFWD"),
        ("iptables", "-t nat -A LINKLAN_PORTFWD -p tcp --dport 2222 -j DNAT --to-destination 192.168.43.10:22"),
        ("iptables", "-t nat -N LINKLAN_CUSTOM_DNS"),
        ("iptables", "-t nat -I PREROUTING 1 -j LINKLAN_CUSTOM_DNS"),
        ("iptables", "-t nat -A LINKLAN_CUSTOM_DNS -i ap0 -p udp --dport 53 -j DNAT --to-destination 1.1.1.1:53"),
        ("iptables", "-t mangle -N LINKLAN_QOS"),
        ("iptables", "-t mangle -I FORWARD 1 -j LINKLAN_QOS"),
        ("iptables", "-t mangle -A LINKLAN_QOS -s 192.168.43.10/32 -m hashlimit --hashlimit-above 10mb/s --hashlimit-burst 2mb --hashlimit-mode srcip --hashlimit-name llq_1 -j DROP"),
        ("iptables", "-N LINKLAN_AP_ISOLATE"),
        ("iptables", "-I FORWARD 1 -j LINKLAN_AP_ISOLATE"),
        ("iptables", "-A LINKLAN_AP_ISOLATE -i ap0 -o ap0 -j DROP"),
        ("ip6tables", "-N LINKLAN_IPV6_TETHER"),
        ("ip6tables", "-I FORWARD 1 -j LINKLAN_IPV6_TETHER"),
        ("ip6tables", "-A LINKLAN_IPV6_TETHER -i ap0 -o ccmni+ -j DROP"),
    ];
    for (tool, line) in setup_cmds {
        assert_ok(&bin, tool, line);
    }

    let dirty = ShimLedger::load(&state_file).unwrap().diff_baseline(None);
    assert!(dirty.iptables_changed);
    assert!(dirty.ip6tables_changed);
    assert!(!dirty.is_clean());

    let teardown_cmds = [
        ("iptables", "-D FORWARD -j LINKLAN_AP_ISOLATE"),
        ("iptables", "-F LINKLAN_AP_ISOLATE"),
        ("iptables", "-X LINKLAN_AP_ISOLATE"),
        ("iptables", "-D FORWARD -j LINKLAN_USER_FW"),
        ("iptables", "-F LINKLAN_USER_FW"),
        ("iptables", "-X LINKLAN_USER_FW"),
        ("iptables", "-t nat -D PREROUTING -j LINKLAN_CUSTOM_DNS"),
        ("iptables", "-t nat -F LINKLAN_CUSTOM_DNS"),
        ("iptables", "-t nat -X LINKLAN_CUSTOM_DNS"),
        ("iptables", "-t nat -D PREROUTING -j LINKLAN_PORTFWD"),
        ("iptables", "-t nat -F LINKLAN_PORTFWD"),
        ("iptables", "-t nat -X LINKLAN_PORTFWD"),
        ("iptables", "-t mangle -D FORWARD -j LINKLAN_QOS"),
        ("iptables", "-t mangle -F LINKLAN_QOS"),
        ("iptables", "-t mangle -X LINKLAN_QOS"),
        ("ip6tables", "-D FORWARD -j LINKLAN_IPV6_TETHER"),
        ("ip6tables", "-F LINKLAN_IPV6_TETHER"),
        ("ip6tables", "-X LINKLAN_IPV6_TETHER"),
    ];
    for (tool, line) in teardown_cmds {
        assert_ok(&bin, tool, line);
    }

    let clean = ShimLedger::load(&state_file).unwrap().diff_baseline(None);
    assert!(
        clean.is_clean(),
        "expected zero diff after Wave 3 chain cleanup, got {clean:?}"
    );
}
