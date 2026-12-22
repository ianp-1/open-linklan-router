use std::collections::BTreeMap;

use super::ledger::{ShimLedger, ShimOutput, TableState};

pub(crate) fn handle_ip(ledger: &mut ShimLedger, args: &[String]) -> ShimOutput {
    let mut idx = 0;
    let mut is_v6 = false;
    while let Some(flag) = args.get(idx).map(String::as_str) {
        if flag == "-6" {
            is_v6 = true;
            idx += 1;
        } else if matches!(flag, "-4" | "-o" | "-oneline" | "-br" | "-brief") {
            idx += 1;
        } else {
            break;
        }
    }
    let Some(obj) = args.get(idx).map(String::as_str) else {
        return ShimOutput::err(1, "usage: ip [-4|-6] <rule|route|neigh> ...\n");
    };
    let rest: Vec<&str> = args[idx + 1..].iter().map(String::as_str).collect();
    match obj {
        "rule" => handle_ip_rule(ledger, is_v6, &rest),
        "route" => {
            let routes = if is_v6 {
                &ledger.current.routes_v6
            } else {
                &ledger.current.routes_v4
            };
            let table_filter = rest.windows(2).find(|w| w[0] == "table").map(|w| w[1]);
            let lines: Vec<&str> = match table_filter {
                Some(table) => {
                    let needle = format!(" table {table} ");
                    let suffix = format!(" table {table}");
                    routes
                        .iter()
                        .filter(|r| r.contains(&needle) || r.ends_with(&suffix))
                        .map(String::as_str)
                        .collect()
                }
                None => routes.iter().map(String::as_str).collect(),
            };
            if lines.is_empty() {
                ShimOutput::ok("")
            } else {
                ShimOutput::ok(format!("{}\n", lines.join("\n")))
            }
        }
        "neigh" => {
            let mut out = String::new();
            for c in &ledger.current.softap_clients {
                out.push_str(&format!("{} dev ap0 lladdr {} REACHABLE\n", c.ip, c.mac));
            }
            ShimOutput::ok(out)
        }
        "link" => handle_ip_link(ledger, &rest),
        "addr" => handle_ip_addr(ledger, &rest),
        _ => ShimOutput::ok(""),
    }
}

fn handle_ip_link(ledger: &mut ShimLedger, rest: &[&str]) -> ShimOutput {
    if let ["set", "dev", iface, "address", mac] = rest {
        let lower = mac.to_ascii_lowercase();
        match *iface {
            "wlan0" => {
                ledger.current.wan.wifi_mac = lower;
                return ShimOutput::ok("");
            }
            "eth0" => {
                if !ledger.current.wan.eth_plugged {
                    return ShimOutput::err(1, "Cannot find device \"eth0\"\n");
                }
                ledger.current.wan.eth_mac = lower;
                return ShimOutput::ok("");
            }
            _ => return ShimOutput::ok(""),
        }
    }
    if let ["set", "dev", iface, "up" | "down"] = rest {
        if *iface == "eth0" && !ledger.current.wan.eth_plugged {
            return ShimOutput::err(1, "Cannot find device \"eth0\"\n");
        }
        return ShimOutput::ok("");
    }
    ShimOutput::ok("")
}

fn handle_ip_addr(ledger: &ShimLedger, rest: &[&str]) -> ShimOutput {
    if matches!(
        rest.first().copied(),
        Some("add" | "replace" | "del" | "delete" | "flush")
    ) {
        return ShimOutput::ok("");
    }
    let iface = rest.windows(2).find(|w| w[0] == "dev").map(|w| w[1]);
    let Some(iface) = iface else {
        return ShimOutput::ok("");
    };
    let wan = &ledger.current.wan;
    let cidr = match iface {
        "eth0" if wan.eth_plugged && wan.eth_carrier => {
            if wan.eth_ip_mode == "static" {
                wan.eth_ipv4_cidr.clone()
            } else {
                Some(super::wan::ETH_DHCP_CIDR.to_string())
            }
        }
        "wlan0" if wan.wifi_enabled => wan.wifi_connected.as_ref().map(|c| format!("{}/24", c.ip)),
        "ccmni1" => Some(super::wan::CELLULAR_IP_CIDR.to_string()),
        _ => None,
    };
    match cidr {
        Some(c) => ShimOutput::ok(format!("10: {iface}    inet {c} scope global {iface}\n")),
        None => ShimOutput::err(1, ""),
    }
}

fn handle_ip_rule(ledger: &mut ShimLedger, is_v6: bool, rest: &[&str]) -> ShimOutput {
    let rules = if is_v6 {
        &mut ledger.current.ip_rules_v6
    } else {
        &mut ledger.current.ip_rules_v4
    };
    let action = rest.first().copied().unwrap_or("show");
    match action {
        "show" | "list" => ShimOutput::ok(format!("{}\n", rules.join("\n"))),
        "add" => {
            let (opt_prio, body) = match format_ip_rule(&rest[1..]) {
                Ok(parsed) => parsed,
                Err(err) => return err,
            };
            if body.is_empty() {
                return ShimOutput::err(1, "ip rule add requires a rule selector\n");
            }
            let prio = opt_prio.unwrap_or(32765);
            let entry = format!("{prio}: {body}");
            if !rules.contains(&entry) {
                rules.push(entry);
                rules.sort_by_key(|r| {
                    r.split(':')
                        .next()
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .unwrap_or(u32::MAX)
                });
            }
            ShimOutput::ok("")
        }
        "del" | "delete" => {
            let (opt_prio, body) = match format_ip_rule(&rest[1..]) {
                Ok(parsed) => parsed,
                Err(err) => return err,
            };
            let pos = match (opt_prio, body.is_empty()) {
                (None, true) => {
                    return ShimOutput::err(1, "ip rule del requires preference or selector\n");
                }
                (Some(prio), true) => {
                    let prefix = format!("{prio}: ");
                    rules.iter().position(|r| r.starts_with(&prefix))
                }
                (Some(prio), false) => {
                    let exact = format!("{prio}: {body}");
                    rules.iter().position(|r| r == &exact)
                }
                (None, false) => rules
                    .iter()
                    .position(|r| r.split_once(": ").is_some_and(|(_, b)| b == body)),
            };
            if let Some(idx) = pos {
                rules.remove(idx);
                ShimOutput::ok("")
            } else {
                ShimOutput::err(2, "RTNETLINK answers: No such file or directory\n")
            }
        }
        _ => ShimOutput::err(1, "unsupported ip rule action\n"),
    }
}

fn format_ip_rule(tokens: &[&str]) -> std::result::Result<(Option<u32>, String), ShimOutput> {
    let mut prio: Option<u32> = None;
    let mut parts = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "pref" || tokens[i] == "priority" {
            let Some(val) = tokens.get(i + 1) else {
                return Err(ShimOutput::err(
                    1,
                    format!(
                        "Error: argument \"{}\" is wrong: missing preference value\n",
                        tokens[i]
                    ),
                ));
            };
            let p = val.parse::<u32>().map_err(|_| {
                ShimOutput::err(
                    1,
                    format!("Error: argument \"{val}\" is wrong: invalid preference value\n"),
                )
            })?;
            prio = Some(p);
            i += 2;
            continue;
        }
        parts.push(tokens[i]);
        i += 1;
    }
    let body = if parts.is_empty() {
        String::new()
    } else if parts[0] == "from" {
        parts.join(" ")
    } else {
        format!("from all {}", parts.join(" "))
    };
    Ok((prio, body))
}

fn is_iptables_list_flag(arg: &str) -> bool {
    matches!(
        arg,
        "-n" | "--numeric" | "-v" | "--verbose" | "-x" | "--exact" | "--line-numbers"
    )
}

fn expand_combined_list_flag(arg: &str) -> Option<&'static str> {
    if !arg.starts_with('-') || arg.starts_with("--") || arg.len() <= 2 {
        return None;
    }
    let mut cmd = None;
    for ch in arg[1..].chars() {
        match ch {
            'L' | 'S' => {
                if cmd.is_some() {
                    return None;
                }
                cmd = Some(if ch == 'L' { "-L" } else { "-S" });
            }
            'n' | 'v' | 'x' => {}
            _ => return None,
        }
    }
    cmd
}

fn chain_exists(tbl: &TableState, ch: &str) -> bool {
    tbl.policies.contains_key(ch) || tbl.custom_chains.contains(ch)
}

pub(crate) fn handle_iptables(ledger: &mut ShimLedger, args: &[String], is_v6: bool) -> ShimOutput {
    let mut table = "filter".to_string();
    let mut rest: Vec<String> = Vec::new();
    let mut verbose = false;
    let mut exact = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "-t" || arg == "--table" {
            let Some(val) = args.get(i + 1) else {
                return ShimOutput::err(2, "missing table name after -t\n");
            };
            table = val.clone();
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--table=") {
            table = val.to_string();
            i += 1;
        } else if arg == "-w" || arg == "--wait" {
            if args.get(i + 1).is_some_and(|s| s.parse::<u64>().is_ok()) {
                i += 2;
            } else {
                i += 1;
            }
        } else if arg.starts_with("--wait=") {
            i += 1;
        } else if is_iptables_list_flag(arg) {
            if matches!(arg, "-v" | "--verbose") {
                verbose = true;
            } else if matches!(arg, "-x" | "--exact") {
                exact = true;
            }
            i += 1;
        } else if rest.is_empty() {
            if let Some(cmd) = expand_combined_list_flag(arg) {
                if arg.contains('v') {
                    verbose = true;
                }
                if arg.contains('x') {
                    exact = true;
                }
                rest.push(cmd.to_string());
            } else {
                rest.push(args[i].clone());
            }
            i += 1;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }

    if is_v6 && table == "nat" {
        return ShimOutput::err(3, format!("{}\n", ledger.ip6tables_nat_error));
    }

    let clients_ref = ledger.current.softap_clients.clone();
    let tables: &mut BTreeMap<String, TableState> = if is_v6 {
        &mut ledger.current.ip6tables
    } else {
        &mut ledger.current.iptables
    };
    let Some(tbl) = tables.get_mut(&table) else {
        return ShimOutput::err(3, format!("table `{table}` does not exist\n"));
    };

    let Some(flag) = rest.first().map(String::as_str) else {
        return ShimOutput::err(2, "no iptables command specified\n");
    };
    let ch = rest.get(1).map(String::as_str).unwrap_or("");
    let rule_args = if rest.len() > 2 { &rest[2..] } else { &[] };
    let need_chain = |c: &str| -> std::result::Result<(), ShimOutput> {
        if chain_exists(tbl, c) {
            Ok(())
        } else {
            Err(ShimOutput::err(1, "No chain/target/match by that name.\n"))
        }
    };
    match flag {
        "-S" | "--list-rules" | "-L" | "--list" => {
            if !ch.is_empty() && !ch.starts_with('-') {
                if let Err(e) = need_chain(ch) {
                    return e;
                }
            }
            if matches!(flag, "-L" | "--list") && verbose && exact && !ch.is_empty() {
                handle_iptables_verbose_list(tbl, ch, &clients_ref, is_v6)
            } else {
                handle_iptables_list(tbl, &rest[1..])
            }
        }
        "-N" | "--new-chain" => match rest.get(1) {
            Some(c) if chain_exists(tbl, c) => {
                ShimOutput::err(1, format!("Chain already exists: {c}\n"))
            }
            Some(c) => {
                tbl.custom_chains.insert(c.clone());
                ShimOutput::ok("")
            }
            None => ShimOutput::err(2, "-N requires chain name\n"),
        },
        "-F" | "--flush" => {
            if ch.is_empty() {
                tbl.rules.clear();
            } else {
                if let Err(e) = need_chain(ch) {
                    return e;
                }
                let prefix = format!("-A {ch} ");
                tbl.rules.retain(|r| !r.starts_with(&prefix));
            }
            ShimOutput::ok("")
        }
        "-X" | "--delete-chain" => {
            if ch.is_empty() {
                let rules_ref = &tbl.rules;
                tbl.custom_chains.retain(|c| {
                    let prefix = format!("-A {c} ");
                    rules_ref.iter().any(|r| r.starts_with(&prefix))
                });
            } else if let Err(e) = need_chain(ch) {
                return e;
            } else if tbl.policies.contains_key(ch) {
                return ShimOutput::err(1, "Cannot delete built-in chain.\n");
            } else if tbl
                .rules
                .iter()
                .any(|r| r.starts_with(&format!("-A {ch} ")))
            {
                return ShimOutput::err(1, "Chain is not empty\n");
            } else {
                tbl.custom_chains.remove(ch);
            }
            ShimOutput::ok("")
        }
        "-A" | "--append" | "-I" | "--insert" => {
            if ch.is_empty() {
                return ShimOutput::err(2, "missing chain name\n");
            }
            if let Err(e) = need_chain(ch) {
                return e;
            }
            let is_insert = matches!(flag, "-I" | "--insert");
            let (insert_pos, spec) = if is_insert {
                match rule_args.first().and_then(|s| s.parse::<usize>().ok()) {
                    Some(n) => (n.saturating_sub(1), &rule_args[1..]),
                    None => (0, rule_args),
                }
            } else {
                (tbl.rules.len(), rule_args)
            };
            if spec.is_empty() {
                return ShimOutput::err(2, "missing rule specification\n");
            }
            let rule = format!("-A {ch} {}", spec.join(" "));
            tbl.rules.insert(insert_pos.min(tbl.rules.len()), rule);
            ShimOutput::ok("")
        }
        "-D" | "--delete" | "-C" | "--check" => {
            if ch.is_empty() {
                return ShimOutput::err(2, "missing chain name\n");
            }
            if let Err(e) = need_chain(ch) {
                return e;
            }
            if rule_args.is_empty() {
                return ShimOutput::err(2, "missing rule specification\n");
            }
            let rule = format!("-A {ch} {}", rule_args.join(" "));
            if let Some(pos) = tbl.rules.iter().position(|r| r == &rule) {
                if matches!(flag, "-D" | "--delete") {
                    tbl.rules.remove(pos);
                }
                ShimOutput::ok("")
            } else {
                ShimOutput::err(1, "Bad rule (does a matching rule exist in that chain?).\n")
            }
        }
        "-P" | "--policy" => {
            if rest.len() < 3 {
                return ShimOutput::err(2, "usage: -P <chain> <policy>\n");
            }
            if let Err(e) = need_chain(ch) {
                return e;
            }
            if !tbl.policies.contains_key(ch) {
                return ShimOutput::err(1, "Bad built-in chain name.\n");
            }
            tbl.policies.insert(ch.to_string(), rest[2].clone());
            ShimOutput::ok("")
        }
        _ => ShimOutput::err(2, format!("unsupported iptables command: {flag}\n")),
    }
}

fn handle_iptables_verbose_list(
    tbl: &TableState,
    chain: &str,
    clients: &[super::ledger::SoftApClient],
    is_v6: bool,
) -> ShimOutput {
    let any_ip = if is_v6 { "::/0" } else { "0.0.0.0/0" };
    let jump_suffix = format!("-j {chain}");
    let refs = tbl
        .rules
        .iter()
        .filter(|r| r.ends_with(&jump_suffix))
        .count();
    let mut out = format!("Chain {chain} ({refs} references)\n");
    out.push_str(
        "    pkts      bytes target     prot opt in     out     source               destination\n",
    );
    let prefix = format!("-A {chain} ");
    for r in tbl.rules.iter().filter(|r| r.starts_with(&prefix)) {
        let toks: Vec<&str> = r[prefix.len()..].split_whitespace().collect();
        let mut in_if = "*";
        let mut out_if = "*";
        let mut src = any_ip;
        let mut dst = any_ip;
        let mut target = "";
        let mut idx = 0;
        while idx + 1 < toks.len() {
            match toks[idx] {
                "-i" => {
                    in_if = toks[idx + 1];
                    idx += 2;
                }
                "-o" => {
                    out_if = toks[idx + 1];
                    idx += 2;
                }
                "-s" => {
                    src = toks[idx + 1];
                    idx += 2;
                }
                "-d" => {
                    dst = toks[idx + 1];
                    idx += 2;
                }
                "-j" => {
                    target = toks[idx + 1];
                    idx += 2;
                }
                _ => idx += 1,
            }
        }
        let lookup = |cidr: &str| {
            let ip = cidr
                .strip_suffix("/32")
                .or_else(|| cidr.strip_suffix("/128"))
                .unwrap_or(cidr);
            clients.iter().find(|c| c.ip == ip)
        };
        let bytes = if src == any_ip && dst != any_ip {
            lookup(dst).map(|c| c.rx_bytes).unwrap_or(0)
        } else if dst == any_ip && src != any_ip {
            lookup(src).map(|c| c.tx_bytes).unwrap_or(0)
        } else {
            0
        };
        let pkts = bytes / 1000;
        if is_v6 {
            out.push_str(&format!(
                "{pkts:>8} {bytes:>10} {target:<10} all      {in_if:<6} {out_if:<7} {src:<20} {dst}\n"
            ));
        } else {
            out.push_str(&format!(
                "{pkts:>8} {bytes:>10} {target:<10} all  --  {in_if:<6} {out_if:<7} {src:<20} {dst}\n"
            ));
        }
    }
    ShimOutput::ok(out)
}

fn handle_iptables_list(tbl: &TableState, args: &[String]) -> ShimOutput {
    let mut chains = Vec::new();
    for opt in args {
        if is_iptables_list_flag(opt) {
            continue;
        }
        if opt.starts_with('-') {
            return ShimOutput::err(2, format!("unsupported iptables option: {opt}\n"));
        }
        chains.push(opt.as_str());
    }
    if chains.len() > 1 {
        return ShimOutput::err(2, "too many arguments for -L/-S\n");
    }
    let filter_chain = chains.first().copied();
    let mut out = String::new();
    for (ch, pol) in &tbl.policies {
        if filter_chain.is_none_or(|c| c == ch) {
            out.push_str(&format!("-P {ch} {pol}\n"));
        }
    }
    for ch in &tbl.custom_chains {
        if filter_chain.is_none_or(|c| c == ch) {
            out.push_str(&format!("-N {ch}\n"));
        }
    }
    for r in &tbl.rules {
        if filter_chain.is_none_or(|c| r.starts_with(&format!("-A {c} "))) {
            out.push_str(&format!("{r}\n"));
        }
    }
    ShimOutput::ok(out)
}
