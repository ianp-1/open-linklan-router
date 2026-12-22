use std::net::IpAddr;

use super::ledger::{ShimLedger, ShimOutput};

fn is_valid_diag_target(target: &str) -> bool {
    !target.is_empty()
        && target.len() <= 253
        && !target.starts_with('-')
        && !target.contains("..")
        && target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-' | b'_'))
}

fn resolve_sim_ip(target: &str, is_v6: bool) -> String {
    if let Ok(ip) = target.parse::<IpAddr>() {
        return ip.to_string();
    }
    if is_v6 {
        "2001:db8::10".to_string()
    } else {
        super::wan::CELLULAR_IP_CIDR
            .split('/')
            .next()
            .unwrap_or(super::wan::CELLULAR_IP_CIDR)
            .to_string()
    }
}

pub(crate) fn handle_ping(args: &[String], is_v6: bool) -> ShimOutput {
    let mut count: u32 = 4;
    let mut ttl: Option<u8> = None;
    let mut target: Option<&str> = None;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-c" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) else {
                    return ShimOutput::err(2, "ping: invalid count argument\n");
                };
                if val == 0 || val > 20 {
                    return ShimOutput::err(2, "ping: count out of range\n");
                }
                count = val;
                i += 2;
            }
            "-W" | "-w" => {
                if args
                    .get(i + 1)
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_none()
                {
                    return ShimOutput::err(2, format!("ping: invalid timeout after {arg}\n"));
                }
                i += 2;
            }
            "-t" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u8>().ok()) else {
                    return ShimOutput::err(2, "ping: invalid ttl argument\n");
                };
                if val == 0 {
                    return ShimOutput::err(2, "ping: ttl out of range\n");
                }
                ttl = Some(val);
                i += 2;
            }
            "-I" => {
                if args.get(i + 1).is_none_or(|s| s.is_empty()) {
                    return ShimOutput::err(2, "ping: missing interface after -I\n");
                }
                i += 2;
            }
            "-n" | "-q" | "-v" | "-4" | "-6" => {
                i += 1;
            }
            other if other.starts_with('-') => {
                return ShimOutput::err(2, format!("ping: unsupported option {other}\n"));
            }
            other => {
                if target.is_some() {
                    return ShimOutput::err(2, "ping: too many target arguments\n");
                }
                target = Some(other);
                i += 1;
            }
        }
    }

    let Some(target) = target else {
        return ShimOutput::err(2, "ping: usage error: Destination address required\n");
    };
    if !is_valid_diag_target(target) {
        return ShimOutput::err(2, format!("ping: invalid host: {target}\n"));
    }

    let resolved = resolve_sim_ip(target, is_v6);
    let header = if is_v6 {
        format!("PING {target}({resolved}) 56 data bytes\n")
    } else {
        format!("PING {target} ({resolved}) 56(84) bytes of data.\n")
    };

    if let Some(hop_ttl) = ttl.filter(|&t| t <= 2) {
        let hop_ip = match (is_v6, hop_ttl) {
            (false, 1) => super::wan::WIFI_GW,
            (false, _) => super::wan::CELLULAR_DNS[0],
            (true, 1) => "2001:db8::1",
            (true, _) => "2001:db8::2",
        };
        let reason = if is_v6 {
            "Time exceeded: Hop limit"
        } else {
            "Time to live exceeded"
        };
        let mut out = header;
        for seq in 1..=count {
            out.push_str(&format!("From {hop_ip} icmp_seq={seq} {reason}\n"));
        }
        out.push_str(&format!(
            "\n--- {target} ping statistics ---\n\
{count} packets transmitted, 0 received, +{count} errors, 100% packet loss, time 0ms\n"
        ));
        return ShimOutput {
            exit_code: 1,
            stdout: out,
            stderr: String::new(),
        };
    }

    let mut out = header;
    let mut sum = 0.0f64;
    let mut min_rtt = f64::MAX;
    let mut max_rtt = 0.0f64;
    for seq in 1..=count {
        let base = if is_v6 { 18.0 } else { 12.0 };
        let rtt = base + f64::from(seq % 3) * 0.3;
        sum += rtt;
        min_rtt = min_rtt.min(rtt);
        max_rtt = max_rtt.max(rtt);
        out.push_str(&format!(
            "64 bytes from {resolved}: icmp_seq={seq} ttl=58 time={rtt:.1} ms\n"
        ));
    }
    let avg = sum / f64::from(count);
    let total_ms = count.saturating_sub(1) * 10 + 1;
    out.push_str(&format!(
        "\n--- {target} ping statistics ---\n\
{count} packets transmitted, {count} received, 0% packet loss, time {total_ms}ms\n\
rtt min/avg/max/mdev = {min_rtt:.3}/{avg:.3}/{max_rtt:.3}/0.150 ms\n"
    ));
    ShimOutput::ok(out)
}

pub(crate) fn handle_traceroute6(args: &[String]) -> ShimOutput {
    let mut max_hops: u8 = 30;
    let mut target: Option<&str> = None;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-m" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u8>().ok()) else {
                    return ShimOutput::err(2, "traceroute6: invalid max_hops argument\n");
                };
                if val == 0 || val > 64 {
                    return ShimOutput::err(2, "traceroute6: max_hops out of range\n");
                }
                max_hops = val;
                i += 2;
            }
            "-w" | "-q" => {
                if args
                    .get(i + 1)
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_none()
                {
                    return ShimOutput::err(2, format!("traceroute6: invalid value after {arg}\n"));
                }
                i += 2;
            }
            "-i" => {
                if args.get(i + 1).is_none_or(|s| s.is_empty()) {
                    return ShimOutput::err(2, "traceroute6: missing interface after -i\n");
                }
                i += 2;
            }
            "-n" | "-I" => {
                i += 1;
            }
            other if other.starts_with('-') => {
                return ShimOutput::err(2, format!("traceroute6: unsupported option {other}\n"));
            }
            other => {
                if target.is_some() {
                    return ShimOutput::err(2, "traceroute6: too many target arguments\n");
                }
                target = Some(other);
                i += 1;
            }
        }
    }

    let Some(target) = target else {
        return ShimOutput::err(
            2,
            "traceroute6: usage error: Destination address required\n",
        );
    };
    if !is_valid_diag_target(target) {
        return ShimOutput::err(2, format!("traceroute6: invalid host: {target}\n"));
    }

    let resolved = resolve_sim_ip(target, true);
    let mut out =
        format!("traceroute to {target} ({resolved}), {max_hops} hops max, 80 byte packets\n");
    let hops: &[(u8, &str, &str)] = &[
        (1, "2001:db8::1", "4.123 ms  4.011 ms  4.205 ms"),
        (2, "2001:db8::2", "11.450 ms  11.310 ms  11.520 ms"),
        (3, &resolved, "18.720 ms  18.610 ms  18.805 ms"),
    ];
    for (hop, addr, timings) in hops {
        if *hop > max_hops {
            break;
        }
        out.push_str(&format!("{hop:>2}  {addr}  {timings}\n"));
    }
    ShimOutput::ok(out)
}

fn find_flag_value<'a>(tokens: &[&'a str], flag: &str) -> Option<&'a str> {
    tokens.windows(2).find(|w| w[0] == flag).map(|w| w[1])
}

fn tc_rule_key(obj: &str, tokens: &[&str]) -> String {
    let dev = find_flag_value(tokens, "dev").unwrap_or("");
    match obj {
        "qdisc" => {
            if tokens.contains(&"root") {
                return format!("qdisc dev {dev} root");
            }
            if tokens.contains(&"ingress") {
                return format!("qdisc dev {dev} ingress");
            }
            if let Some(handle) = find_flag_value(tokens, "handle") {
                return format!("qdisc dev {dev} handle {handle}");
            }
        }
        "class" => {
            if let Some(classid) = find_flag_value(tokens, "classid") {
                return format!("class dev {dev} classid {classid}");
            }
        }
        "filter" => {
            if let Some(prio) = find_flag_value(tokens, "prio") {
                return format!("filter dev {dev} prio {prio}");
            }
        }
        _ => {}
    }
    format!("{obj} {}", tokens.join(" "))
}

pub(crate) fn handle_tc(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    if args.is_empty() {
        return ShimOutput::ok("");
    }
    let obj = args[0].as_str();
    let action = args.get(1).map(String::as_str).unwrap_or("show");
    let rest: Vec<&str> = if args.len() > 2 {
        args[2..].iter().map(String::as_str).collect()
    } else {
        Vec::new()
    };

    match action {
        "show" | "ls" | "list" | "get" => {
            let dev_filter = find_flag_value(&rest, "dev");
            let mut out = String::new();
            for rule in &ledger.current.tc_rules {
                if !rule.starts_with(&format!("{obj} ")) && rule != obj {
                    continue;
                }
                if let Some(dev) = dev_filter {
                    let needle = format!(" dev {dev} ");
                    let suffix = format!(" dev {dev}");
                    if !rule.contains(&needle) && !rule.ends_with(&suffix) {
                        continue;
                    }
                }
                out.push_str(rule);
                out.push('\n');
            }
            ShimOutput::ok(out)
        }
        "add" | "replace" | "change" => {
            let entry = if rest.is_empty() {
                obj.to_string()
            } else {
                format!("{obj} {}", rest.join(" "))
            };
            let key = tc_rule_key(obj, &rest);
            let same_key = |r: &str| {
                let toks: Vec<&str> = r.split_whitespace().collect();
                !toks.is_empty() && tc_rule_key(toks[0], &toks[1..]) == key
            };
            if let Some(pos) = ledger.current.tc_rules.iter().position(|r| same_key(r)) {
                if ledger.current.tc_rules[pos] != entry {
                    ledger.current.tc_rules[pos] = entry;
                }
            } else {
                ledger.current.tc_rules.push(entry);
            }
            ShimOutput::ok("")
        }
        "del" | "delete" => {
            let dev_filter = find_flag_value(&rest, "dev");
            if obj == "qdisc" && rest.contains(&"root") {
                if let Some(dev) = dev_filter {
                    let dev_needle = format!(" dev {dev} ");
                    let dev_suffix = format!(" dev {dev}");
                    ledger.current.tc_rules.retain(|r| {
                        let on_dev = r.contains(&dev_needle) || r.ends_with(&dev_suffix);
                        !(on_dev && !r.contains(" ingress"))
                    });
                } else {
                    ledger.current.tc_rules.clear();
                }
                return ShimOutput::ok("");
            }
            let key = tc_rule_key(obj, &rest);
            ledger.current.tc_rules.retain(|r| {
                let toks: Vec<&str> = r.split_whitespace().collect();
                !(toks.first().copied() == Some(obj) && tc_rule_key(obj, &toks[1..]) == key)
            });
            ShimOutput::ok("")
        }
        _ => ShimOutput::ok(""),
    }
}
