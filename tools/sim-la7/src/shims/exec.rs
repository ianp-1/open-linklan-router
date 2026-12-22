use std::path::Path;

use super::diag::{handle_ping, handle_tc, handle_traceroute6};
use super::ledger::{
    acquire_lock, write_atomic_bytes, ShimInvocation, ShimLedger, ShimOutput, SimApnRecord,
    MAX_SHIM_INVOCATIONS,
};
use super::net::{handle_ip, handle_iptables};
use super::softap::{handle_am, handle_hostapd, handle_wifi_cmd, write_softap_xml_atomic};
use super::wan::{
    format_dumpsys_connectivity, format_dumpsys_ethernet, format_dumpsys_tethering,
    handle_wifi_sta_cmd, sync_wan_network_state,
};
use crate::sysfs::FakeSysfs;
use crate::Result;

fn is_read_only_invocation(tool: &str, args: &[String]) -> bool {
    let a0 = args.first().map(String::as_str).unwrap_or("");
    let a1 = args.get(1).map(String::as_str).unwrap_or("");
    match tool {
        "getprop" | "dumpsys" | "ping" | "ping6" | "traceroute6" | "input" | "boringtun"
        | "ndc" | "iw" => true,
        "settings" => a0 == "get",
        "pm" => a0 == "list",
        "wg" => a0 == "show",
        "tailscaled" => matches!(a0, "--version" | "--help" | "-h" | "help" | "status"),
        "hostapd_cli" => {
            let mut idx = 0;
            while idx + 1 < args.len() && matches!(args[idx].as_str(), "-p" | "-i") {
                idx += 2;
            }
            let sub = args.get(idx).map(String::as_str).unwrap_or("status");
            sub.eq_ignore_ascii_case("status") || sub.eq_ignore_ascii_case("all_sta")
        }
        "cmd" => {
            (a0 == "package" && a1 == "resolve-activity")
                || (a0 == "wifi"
                    && matches!(
                        a1,
                        "status"
                            | "list-scan-results"
                            | "list-networks"
                            | "get-country-code"
                            | "reset-connected-score"
                    ))
        }
        "ip" => {
            let obj = args
                .iter()
                .map(String::as_str)
                .find(|f| !matches!(*f, "-4" | "-6" | "-o" | "-oneline" | "-br" | "-brief"));
            match obj {
                Some("route" | "neigh" | "addr") => true,
                Some("rule") => !args
                    .iter()
                    .any(|a| matches!(a.as_str(), "add" | "del" | "delete")),
                _ => false,
            }
        }
        "iptables" | "ip6tables" => args.iter().any(|a| {
            matches!(
                a.as_str(),
                "-S" | "--list-rules" | "-L" | "--list" | "-C" | "--check"
            ) || (a.starts_with('-')
                && !a.starts_with("--")
                && a.len() > 2
                && (a.contains('L') || a.contains('S')))
        }),
        _ => false,
    }
}

pub fn execute_shim(tool: &str, args: &[String], state_file: &Path) -> Result<ShimOutput> {
    if is_read_only_invocation(tool, args) {
        let mut ledger = ShimLedger::load(state_file)?;
        return Ok(dispatch_tool(&mut ledger, tool, args));
    }
    let mut ledger = ShimLedger::load(state_file)?;
    let (before, before_status) = (ledger.current.clone(), ledger.softap_status.clone());
    let out = dispatch_tool(&mut ledger, tool, args);
    if ledger.current == before && ledger.softap_status == before_status {
        return Ok(out);
    }

    let _guard = acquire_lock(state_file)?;
    let mut ledger = ShimLedger::load(state_file)?;
    let (before, before_status) = (ledger.current.clone(), ledger.softap_status.clone());
    let out = dispatch_tool(&mut ledger, tool, args);
    if ledger.current != before || ledger.softap_status != before_status {
        if ledger.invocations.len() >= MAX_SHIM_INVOCATIONS {
            let drop_n = ledger.invocations.len() + 1 - MAX_SHIM_INVOCATIONS;
            ledger.invocations.drain(..drop_n);
        }
        ledger.invocations.push(ShimInvocation {
            tool: tool.to_string(),
            args: args.to_vec(),
            exit_code: out.exit_code,
        });
        if ledger.current.softap != before.softap {
            if let Some(xml) = std::env::var_os("SIM_LA7_SOFTAP_XML").filter(|v| !v.is_empty()) {
                write_softap_xml_atomic(Path::new(&xml), &ledger.current.softap)?;
            }
        }
        if ledger.current.wan != before.wan || ledger.current.softap != before.softap {
            if let Some(sysfs) = std::env::var_os("SIM_LA7_SYSFS_ROOT").filter(|v| !v.is_empty()) {
                FakeSysfs::sync_wan_minimal(
                    Path::new(&sysfs),
                    &ledger.current.wan,
                    ledger.current.softap.enabled,
                )?;
            }
        }
        ledger.save_atomic(state_file)?;
    }
    Ok(out)
}

fn dispatch_tool(ledger: &mut ShimLedger, tool: &str, args: &[String]) -> ShimOutput {
    match tool {
        "getprop" => handle_getprop(ledger, args),
        "setprop" => handle_setprop(ledger, args),
        "settings" => handle_settings(ledger, args),
        "ip" => handle_ip(ledger, args),
        "iptables" => handle_iptables(ledger, args, false),
        "ip6tables" => handle_iptables(ledger, args, true),
        "pm" => handle_pm(ledger, args),
        "cmd" => handle_cmd(ledger, args),
        "hostapd_cli" => handle_hostapd(ledger, args),
        "dumpsys" => handle_dumpsys(ledger, args),
        "tailscaled" => handle_tailscaled(ledger, args),
        "am" => handle_am_dispatch(ledger, args),
        "input" => handle_input(args),
        "ping" => handle_ping(args, false),
        "ping6" => handle_ping(args, true),
        "traceroute6" => handle_traceroute6(args),
        "tc" => handle_tc(ledger, args),
        "wg" => handle_wg(args),
        "boringtun" => ShimOutput::ok(""),
        "ndc" | "iw" => handle_misc(ledger, tool, args),
        _ => ShimOutput::err(127, format!("unknown shim tool: {tool}\n")),
    }
}

fn handle_getprop(ledger: &ShimLedger, args: &[String]) -> ShimOutput {
    if let Some(key) = args.first() {
        let val = ledger.current.props.get(key).cloned().unwrap_or_default();
        ShimOutput::ok(format!("{val}\n"))
    } else {
        let mut out = String::new();
        for (k, v) in &ledger.current.props {
            out.push_str(&format!("[{k}]: [{v}]\n"));
        }
        ShimOutput::ok(out)
    }
}

fn is_protected_daemon(svc: &str) -> bool {
    matches!(
        svc,
        "surfaceflinger"
            | "vendor.hwcomposer-2-1"
            | "vendor.gralloc-4-0"
            | "smartcharging"
            | "kted"
            | "kteexeccmd"
            | "kteexeccmd1"
            | "nvram_daemon"
            | "adbd"
            | "mtkfusionrild"
            | "gsm0710muxd"
            | "netd"
            | "hostapd"
            | "wpa_supplicant"
            | "dnsmasq"
            | "fuelgauged"
            | "lmkd"
            | "servicemanager"
            | "hwservicemanager"
            | "vold"
            | "zygote"
            | "zygote64"
    ) || svc.starts_with("ccci_")
        || svc.starts_with("thermal")
        || svc.starts_with("vendor.thermal")
}

fn handle_setprop(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    if args.len() < 2 {
        return ShimOutput::err(1, "usage: setprop <key> <value>\n");
    }
    let (key, val) = (&args[0], &args[1]);
    if key == "persist.sys.usb.config" || key == "persist.sys.wifipa.level" {
        return ShimOutput::err(1, format!("refusing to mutate {key}\n"));
    }
    if key == "ctl.stop" {
        if is_protected_daemon(val) {
            return ShimOutput::err(1, format!("refusing to stop protected service: {val}\n"));
        }
        ledger.current.services_stopped.insert(val.clone());
    } else if key == "ctl.start" {
        ledger.current.services_stopped.remove(val);
    } else if key.starts_with("kte.softap.") && val.is_empty() {
        ledger.current.props.remove(key);
    } else {
        ledger.current.props.insert(key.clone(), val.clone());
    }
    ShimOutput::ok("")
}

fn handle_settings(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["get", ns @ ("global" | "system"), key] => {
            let map = if *ns == "global" {
                &ledger.current.settings_global
            } else {
                &ledger.current.settings_system
            };
            ShimOutput::ok(format!(
                "{}\n",
                map.get(*key).map(String::as_str).unwrap_or("null")
            ))
        }
        ["put", "global", "wifi_on", val @ ("1" | "0")] => {
            ledger.current.wan.set_wifi_enabled(*val == "1");
            sync_wan_network_state(ledger);
            ShimOutput::ok("")
        }
        ["put", ns @ ("global" | "system"), key, val] => {
            let map = if *ns == "global" {
                &mut ledger.current.settings_global
            } else {
                &mut ledger.current.settings_system
            };
            map.insert((*key).to_string(), (*val).to_string());
            ShimOutput::ok("")
        }
        ["delete", ns @ ("global" | "system"), key] => {
            let map = if *ns == "global" {
                &mut ledger.current.settings_global
            } else {
                &mut ledger.current.settings_system
            };
            ShimOutput::ok(format!(
                "Deleted {} rows\n",
                usize::from(map.remove(*key).is_some())
            ))
        }
        _ => ShimOutput::err(1, "unsupported settings arguments\n"),
    }
}

fn handle_input(args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["keyevent", code] if code.parse::<u32>().is_ok() => ShimOutput::ok(""),
        _ => ShimOutput::err(1, "unsupported input command\n"),
    }
}

fn is_protected_stock_package(pkg: &str) -> bool {
    matches!(
        pkg,
        "adbd"
            | "com.android.wifi"
            | "com.android.phone"
            | "com.android.networkstack"
            | "com.android.networkstack.tethering"
    )
}

fn is_protected_disable_package(pkg: &str) -> bool {
    is_protected_stock_package(pkg) || pkg == "com.openlinklan.bootstub"
}

fn parse_pm_single_arg<'a>(
    args: &[&'a str],
    bool_flags: &[&str],
    value_flags: &[&str],
) -> std::result::Result<&'a str, ShimOutput> {
    let mut target = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        if value_flags.contains(&arg) {
            if i + 1 >= args.len() {
                return Err(ShimOutput::err(1, format!("missing value for {arg}\n")));
            }
            i += 2;
        } else if bool_flags.contains(&arg) {
            i += 1;
        } else if arg.starts_with('-') {
            return Err(ShimOutput::err(1, format!("unsupported pm flag: {arg}\n")));
        } else if target.is_none() {
            target = Some(arg);
            i += 1;
        } else {
            return Err(ShimOutput::err(1, "unexpected extra pm argument\n"));
        }
    }
    target.ok_or_else(|| ShimOutput::err(1, "missing package or APK argument\n"))
}

fn handle_pm(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["disable-user", rest @ ..] => {
            let pkg = match parse_pm_single_arg(rest, &[], &["--user"]) {
                Ok(p) => p,
                Err(e) => return e,
            };
            if is_protected_disable_package(pkg) {
                return ShimOutput::err(1, format!("Cannot disable protected package: {pkg}\n"));
            }
            ledger.current.disabled_packages.insert(pkg.to_string());
            ShimOutput::ok(format!("Package {pkg} new state: disabled-user\n"))
        }
        ["enable", rest @ ..] => {
            let pkg = match parse_pm_single_arg(rest, &[], &["--user"]) {
                Ok(p) => p,
                Err(e) => return e,
            };
            ledger.current.disabled_packages.remove(pkg);
            ShimOutput::ok(format!("Package {pkg} new state: enabled\n"))
        }
        ["install", rest @ ..] => {
            let target = match parse_pm_single_arg(
                rest,
                &["-r", "-t", "-d", "-g", "-f", "-s"],
                &["--user", "-i", "--abi"],
            ) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let pkg = infer_pkg_name(target);
            ledger.current.installed_packages.insert(pkg);
            ShimOutput::ok("Success\n")
        }
        ["uninstall", rest @ ..] => {
            let pkg = match parse_pm_single_arg(rest, &["-k"], &["--user"]) {
                Ok(p) => p,
                Err(e) => return e,
            };
            if is_protected_stock_package(pkg) {
                return ShimOutput::err(1, format!("Cannot uninstall protected package: {pkg}\n"));
            }
            ledger.current.installed_packages.remove(pkg);
            ledger.current.disabled_packages.remove(pkg);
            ShimOutput::ok("Success\n")
        }
        ["list", "packages", rest @ ..] => {
            let mut filter_disabled = false;
            let mut filter_enabled = false;
            let mut i = 0;
            while i < rest.len() {
                match rest[i] {
                    "-d" => {
                        filter_disabled = true;
                        i += 1;
                    }
                    "-e" => {
                        filter_enabled = true;
                        i += 1;
                    }
                    "-s" | "-3" => i += 1,
                    "--user" if i + 1 < rest.len() => i += 2,
                    other => {
                        return ShimOutput::err(1, format!("unsupported pm list flag: {other}\n"));
                    }
                }
            }
            let mut out = String::new();
            for pkg in ledger
                .current
                .installed_packages
                .union(&ledger.current.disabled_packages)
            {
                let is_disabled = ledger.current.disabled_packages.contains(pkg);
                if (filter_disabled && !is_disabled) || (filter_enabled && is_disabled) {
                    continue;
                }
                out.push_str(&format!("package:{pkg}\n"));
            }
            ShimOutput::ok(out)
        }
        _ => ShimOutput::err(1, "unsupported pm command\n"),
    }
}

fn infer_pkg_name(target: &str) -> String {
    let base = Path::new(target)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(target);
    if base.contains("boot-stub") {
        "com.openlinklan.bootstub".to_string()
    } else if base.contains("lcd") {
        "com.openlinklan.lcd".to_string()
    } else {
        base.to_string()
    }
}

fn handle_cmd(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["package", "set-home-activity", component] => {
            ledger.current.home_activity = (*component).to_string();
            ShimOutput::ok("Success\n")
        }
        ["package", "resolve-activity", ..] => {
            ShimOutput::ok(format!("{}\n", ledger.current.home_activity))
        }
        ["wifi", "force-country-code", "enabled", cc]
            if cc.len() == 2 && cc.bytes().all(|b| b.is_ascii_uppercase()) =>
        {
            ledger.current.softap.country_code = Some((*cc).to_string());
            ShimOutput::ok("")
        }
        ["wifi", "force-country-code", "disabled"] => {
            ledger.current.softap.country_code = None;
            ShimOutput::ok("")
        }
        ["wifi", "get-country-code"] => {
            let cc = ledger
                .current
                .softap
                .country_code
                .as_deref()
                .unwrap_or("US");
            ShimOutput::ok(format!("Wifi Country Code = {cc}\n"))
        }
        ["wifi", action @ ("start-softap" | "force-softap-mode" | "stop-softap" | "set-softap"), rest @ ..] => {
            handle_wifi_cmd(ledger, rest, action)
        }
        ["wifi", action @ ("status"
        | "set-wifi-enabled"
        | "start-scan"
        | "list-scan-results"
        | "list-networks"
        | "add-network"
        | "connect-network"
        | "forget-network"
        | "set-connected-score"
        | "reset-connected-score"), rest @ ..] => handle_wifi_sta_cmd(ledger, action, rest),
        _ => ShimOutput::ok(""),
    }
}

fn handle_dumpsys(ledger: &ShimLedger, args: &[String]) -> ShimOutput {
    match args.first().map(String::as_str) {
        Some("tethering") => ShimOutput::ok(format_dumpsys_tethering(ledger)),
        Some("connectivity") => ShimOutput::ok(format_dumpsys_connectivity(&ledger.current.wan)),
        Some("ethernet") => ShimOutput::ok(format_dumpsys_ethernet(&ledger.current.wan)),
        Some("wifi") => {
            let ap_state = if ledger.current.softap.enabled {
                "Started"
            } else {
                "Stopped"
            };
            let sta_state = if ledger.current.wan.wifi_enabled {
                "Wi-Fi is enabled"
            } else {
                "Wi-Fi is disabled"
            };
            ShimOutput::ok(format!("SoftApManager state: {ap_state}\n{sta_state}\n"))
        }
        Some("telephony.registry") => ShimOutput::ok("mServiceState=0 IN_SERVICE\n"),
        _ => ShimOutput::ok(""),
    }
}

fn handle_tailscaled(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    match args.first().map(String::as_str) {
        Some("--version") => ShimOutput::ok("1.78.0-sim\n"),
        Some("--help" | "-h" | "help") => ShimOutput::ok("tailscaled sim\n"),
        Some("status") => ShimOutput::ok(format!(
            "running={} logged_in={} up={}\n",
            ledger.current.tailscale.running,
            ledger.current.tailscale.logged_in,
            ledger.current.tailscale.up
        )),
        Some("up") => {
            ledger.current.tailscale.running = true;
            ledger.current.tailscale.up = true;
            ShimOutput::ok("Success.\n")
        }
        Some("down") => {
            ledger.current.tailscale.up = false;
            ledger.current.tailscale.running = false;
            ShimOutput::ok("")
        }
        Some("login") => {
            ledger.current.tailscale.logged_in = true;
            ShimOutput::ok("Success.\n")
        }
        _ => ShimOutput::err(1, "unsupported tailscaled command\n"),
    }
}

fn handle_misc(_ledger: &mut ShimLedger, tool: &str, args: &[String]) -> ShimOutput {
    let _ = (tool, args);
    ShimOutput::ok("")
}

fn find_intent_str<'a>(refs: &[&'a str], key: &str) -> Option<&'a str> {
    refs.windows(3)
        .find(|w| w[0] == "--es" && w[1] == key)
        .map(|w| w[2])
}

fn write_json_out(path: &str, value: &serde_json::Value) {
    if let Ok(raw) = serde_json::to_vec(value) {
        let _ = write_atomic_bytes(Path::new(path), &raw);
    }
}

fn apn_list_json(ledger: &ShimLedger) -> serde_json::Value {
    serde_json::json!({
        "active_sub_id": ledger.current.default_data_sub_id,
        "apns": ledger.current.sim_apns,
    })
}

fn handle_am_dispatch(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let action = refs.windows(2).find(|w| w[0] == "-a").map(|w| w[1]);
    let Some(action) = action else {
        return handle_am(ledger, args);
    };
    let out_file = find_intent_str(&refs, "out_file");
    match action {
        "com.openlinklan.bootstub.ACTION_SET_SIM_SLOT" => {
            let Some(json_str) = find_intent_str(&refs, "json") else {
                return ShimOutput::err(1, "missing json extra\n");
            };
            let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
                return ShimOutput::err(1, "invalid json extra\n");
            };
            let Some(slot) = val.get("slot").and_then(|v| v.as_u64()) else {
                return ShimOutput::err(1, "missing integer slot\n");
            };
            let sub_id = match slot {
                0 => -1,
                1 => 5,
                _ => return ShimOutput::err(1, "slot must be 0 or 1\n"),
            };
            // Deliberately separate from persist.vendor.service.atci.sim.
            ledger.current.default_data_sub_id = sub_id;
            if let Some(path) = out_file {
                write_json_out(
                    path,
                    &serde_json::json!({ "slot": slot, "telephony_sub_id": sub_id }),
                );
            }
            ShimOutput::ok("")
        }
        "com.openlinklan.bootstub.ACTION_GET_APNS" => {
            if let Some(path) = out_file {
                write_json_out(path, &apn_list_json(ledger));
            }
            ShimOutput::ok("")
        }
        "com.openlinklan.bootstub.ACTION_PUT_APN" => {
            let Some(req) = find_intent_str(&refs, "json")
                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            else {
                return ShimOutput::err(1, "missing or invalid json extra\n");
            };
            let (Some(name), Some(apn)) = (
                req.get("name").and_then(|v| v.as_str()),
                req.get("apn").and_then(|v| v.as_str()),
            ) else {
                return ShimOutput::err(1, "missing apn name or apn\n");
            };
            let str_or = |k, def: &str| {
                req.get(k)
                    .and_then(|v| v.as_str())
                    .unwrap_or(def)
                    .to_string()
            };
            let opt_str = |k| {
                req.get(k)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            let (protocol, roaming_protocol, apn_type) = (
                str_or("protocol", "IPV4V6"),
                str_or("roaming_protocol", "IPV4V6"),
                str_or("type", "default,supl"),
            );
            let mtu = req
                .get("mtu")
                .and_then(|v| v.as_u64())
                .filter(|&n| n > 0)
                .and_then(|n| u32::try_from(n).ok());
            let (user, password_opt, proxy) = (
                opt_str("user"),
                req.get("password").and_then(|v| v.as_str()),
                opt_str("proxy"),
            );
            let auth_type = req
                .get("auth_type")
                .and_then(|v| v.as_u64())
                .filter(|&n| n <= 3)
                .and_then(|n| u8::try_from(n).ok());
            let port = req
                .get("port")
                .and_then(|v| v.as_u64())
                .filter(|n| (1..=65535).contains(n))
                .and_then(|n| u16::try_from(n).ok());
            let mcc_ov = req
                .get("mcc")
                .and_then(|v| v.as_str())
                .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()));
            let mnc_ov = req
                .get("mnc")
                .and_then(|v| v.as_str())
                .filter(|s| matches!(s.len(), 2 | 3) && s.bytes().all(|b| b.is_ascii_digit()));

            let target_id = if let Some(id) = req.get("id").and_then(|v| v.as_i64()) {
                if let Some(rec) = ledger.current.sim_apns.iter_mut().find(|r| r.id == id) {
                    (
                        rec.name,
                        rec.apn,
                        rec.protocol,
                        rec.roaming_protocol,
                        rec.apn_type,
                    ) = (
                        name.to_string(),
                        apn.to_string(),
                        protocol,
                        roaming_protocol,
                        apn_type,
                    );
                    if mtu.is_some() {
                        rec.mtu = mtu;
                    }
                    if req.get("user").is_some() {
                        rec.user = user;
                    }
                    if let Some(pw) = password_opt {
                        rec.has_password = Some(!pw.is_empty());
                    }
                    if req.get("auth_type").is_some() {
                        rec.auth_type = auth_type;
                    }
                    if req.get("proxy").is_some() {
                        rec.proxy = proxy;
                    }
                    if req.get("port").is_some() {
                        rec.port = port;
                    }
                    if let (Some(mcc), Some(mnc)) = (mcc_ov, mnc_ov) {
                        (rec.numeric, rec.mcc, rec.mnc) =
                            (format!("{mcc}{mnc}"), mcc.to_string(), mnc.to_string());
                    }
                }
                id
            } else {
                let next_id = ledger
                    .current
                    .sim_apns
                    .iter()
                    .map(|r| r.id)
                    .max()
                    .unwrap_or(0)
                    + 1;
                let (mcc, mnc) = match (mcc_ov, mnc_ov) {
                    (Some(a), Some(b)) => (a.to_string(), b.to_string()),
                    _ => ("001".into(), "01".into()),
                };
                ledger.current.sim_apns.push(SimApnRecord {
                    id: next_id,
                    name: name.to_string(),
                    apn: apn.to_string(),
                    numeric: format!("{mcc}{mnc}"),
                    mcc,
                    mnc,
                    protocol,
                    roaming_protocol,
                    apn_type,
                    mtu,
                    carrier_enabled: true,
                    active: true,
                    ipv6_dotted_raw: None,
                    user,
                    has_password: Some(password_opt.is_some_and(|pw| !pw.is_empty())),
                    auth_type,
                    proxy,
                    port,
                });
                next_id
            };
            for rec in &mut ledger.current.sim_apns {
                rec.active = rec.id == target_id;
            }
            if let Some(path) = out_file {
                write_json_out(path, &apn_list_json(ledger));
            }
            ShimOutput::ok("")
        }
        "com.openlinklan.bootstub.ACTION_DELETE_APN" => {
            let Some(json_str) = find_intent_str(&refs, "json") else {
                return ShimOutput::err(1, "missing json extra\n");
            };
            let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
                return ShimOutput::err(1, "invalid json extra\n");
            };
            let Some(row_id) = val.get("id").and_then(|v| v.as_i64()).filter(|&n| n > 0) else {
                return ShimOutput::err(1, "missing positive integer id\n");
            };
            ledger.current.sim_apns.retain(|r| r.id != row_id);
            if let Some(path) = out_file {
                write_json_out(path, &apn_list_json(ledger));
            }
            ShimOutput::ok("")
        }
        _ => handle_am(ledger, args),
    }
}

fn handle_wg(args: &[String]) -> ShimOutput {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["setconf", iface, conf_path] if !iface.is_empty() => {
            if Path::new(conf_path).is_file() {
                ShimOutput::ok("")
            } else {
                ShimOutput::err(1, format!("wg config file not found: {conf_path}\n"))
            }
        }
        ["show", ..] | ["set", ..] => ShimOutput::ok(""),
        _ => ShimOutput::err(1, "unsupported wg command\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::Fixtures;

    fn run(tool: &str, args: &[&str], state: &Path) -> ShimOutput {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        execute_shim(tool, &owned, state).unwrap()
    }

    fn init_state() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("shims.json");
        ShimLedger::from_fixtures(&Fixtures::bundled().unwrap())
            .save_atomic(&state)
            .unwrap();
        (dir, state)
    }

    #[test]
    fn action_set_sim_slot_and_atci_sim_stay_independent() {
        let (dir, state_file) = init_state();
        let out_file = dir.path().join("slot_reply.json");
        let out_s = out_file.to_string_lossy().into_owned();
        let out = run(
            "am",
            &[
                "broadcast",
                "-a",
                "com.openlinklan.bootstub.ACTION_SET_SIM_SLOT",
                "--es",
                "json",
                r#"{"slot":1}"#,
                "--es",
                "out_file",
                &out_s,
            ],
            &state_file,
        );
        assert_eq!(out.exit_code, 0);

        let reply: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out_file).unwrap()).unwrap();
        assert_eq!(
            (&reply["slot"], &reply["telephony_sub_id"]),
            (&serde_json::json!(1), &serde_json::json!(5))
        );

        let ledger = ShimLedger::load(&state_file).unwrap();
        assert_eq!(ledger.current.default_data_sub_id, 5);
        assert_eq!(
            ledger
                .current
                .props
                .get("persist.vendor.service.atci.sim")
                .map(String::as_str),
            Some("0")
        );
        assert_eq!(
            std::fs::read_to_string(super::super::ledger::default_data_sub_id_sidecar_path(
                &state_file
            ))
            .unwrap(),
            "5"
        );
        assert_eq!(
            std::fs::read_to_string(super::super::ledger::sim_slot_sidecar_path(&state_file))
                .unwrap(),
            "0"
        );
        assert!(ledger.diff_baseline(None).default_data_sub_id_changed);

        run(
            "setprop",
            &["persist.vendor.service.atci.sim", "1"],
            &state_file,
        );
        run(
            "am",
            &[
                "broadcast",
                "-a",
                "com.openlinklan.bootstub.ACTION_SET_SIM_SLOT",
                "--es",
                "json",
                r#"{"slot":0}"#,
            ],
            &state_file,
        );
        let ledger2 = ShimLedger::load(&state_file).unwrap();
        assert_eq!(ledger2.current.default_data_sub_id, -1);
        assert_eq!(
            ledger2
                .current
                .props
                .get("persist.vendor.service.atci.sim")
                .map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn action_put_and_delete_apn_round_trip_without_leaking_password() {
        let (dir, state_file) = init_state();
        let reply_file = dir.path().join("apn_reply.json");
        let reply_s = reply_file.to_string_lossy().into_owned();
        let put_json = serde_json::json!({
            "name": "CarrierPro", "apn": "pro.example", "protocol": "IPV4V6",
            "roaming_protocol": "IPV4", "type": "default,dun", "mtu": 1420,
            "user": "alice", "password": "super-secret-value", "auth_type": 2,
            "proxy": "198.51.100.5", "port": 8080, "mcc": "310", "mnc": "410"
        })
        .to_string();

        assert_eq!(
            run(
                "am",
                &[
                    "broadcast",
                    "-a",
                    "com.openlinklan.bootstub.ACTION_PUT_APN",
                    "--es",
                    "json",
                    &put_json,
                    "--es",
                    "out_file",
                    &reply_s,
                ],
                &state_file,
            )
            .exit_code,
            0
        );

        let raw_reply = std::fs::read_to_string(&reply_file).unwrap();
        assert!(!raw_reply.contains("super-secret-value"));
        let parsed: serde_json::Value = serde_json::from_str(&raw_reply).unwrap();
        let apns = parsed["apns"].as_array().unwrap();
        assert_eq!(apns.len(), 2);
        let created = apns.iter().find(|a| a["apn"] == "pro.example").unwrap();
        let created_id = created["id"].as_i64().unwrap();
        assert_eq!(created["user"], "alice");
        assert_eq!(created["has_password"], true);
        assert_eq!(created["auth_type"], 2);
        assert_eq!(created["proxy"], "198.51.100.5");
        assert_eq!(created["port"], 8080);
        assert_eq!(created["numeric"], "310410");
        assert_eq!(created["mcc"], "310");
        assert_eq!(created["mnc"], "410");
        assert_eq!(created["active"], true);

        let del_json = format!(r#"{{"id":{created_id}}}"#);
        assert_eq!(
            run(
                "am",
                &[
                    "broadcast",
                    "-a",
                    "com.openlinklan.bootstub.ACTION_DELETE_APN",
                    "--es",
                    "json",
                    &del_json,
                    "--es",
                    "out_file",
                    &reply_s,
                ],
                &state_file,
            )
            .exit_code,
            0
        );
        let after: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&reply_file).unwrap()).unwrap();
        assert_eq!(after["apns"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn protected_daemons_country_code_and_wg_shims() {
        let (dir, state_file) = init_state();
        assert_ne!(
            run("setprop", &["ctl.stop", "zygote64"], &state_file).exit_code,
            0
        );
        // zygote_secondary is a HIL-verified Tier-3 ctl.stop-only target (never kill).
        assert_eq!(
            run("setprop", &["ctl.stop", "zygote_secondary"], &state_file).exit_code,
            0
        );
        assert_eq!(
            run(
                "cmd",
                &["wifi", "force-country-code", "enabled", "JP"],
                &state_file
            )
            .exit_code,
            0
        );
        assert!(run("cmd", &["wifi", "get-country-code"], &state_file)
            .stdout
            .contains("JP"));

        let wg_conf = dir.path().join("wg0.conf");
        std::fs::write(&wg_conf, "[Interface]\nPrivateKey = test\n").unwrap();
        assert_eq!(
            run(
                "wg",
                &["setconf", "wg0", &wg_conf.to_string_lossy()],
                &state_file
            )
            .exit_code,
            0
        );
        assert_ne!(
            run(
                "wg",
                &[
                    "setconf",
                    "wg0",
                    &dir.path().join("nope.conf").to_string_lossy()
                ],
                &state_file
            )
            .exit_code,
            0
        );
    }
}
