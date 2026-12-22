use std::net::Ipv4Addr;

use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;

use super::firewall::{ensure_chain_jump, ensure_rule, remove_chain_if_empty, remove_rule};

pub const QOS_CHAIN: &str = "LINKLAN_QOS";
pub const MAX_RATE_LIMIT_MBPS: u32 = 1000;

pub fn normalize_rate_limit(raw: Option<u32>) -> AppResult<Option<u32>> {
    match raw {
        None | Some(0) => Ok(None),
        Some(v) if v <= MAX_RATE_LIMIT_MBPS => Ok(Some(v)),
        Some(_) => Err(AppError::bad_request(format!(
            "rate_limit_mbps must be between 0 and {MAX_RATE_LIMIT_MBPS}"
        ))),
    }
}

pub fn hashlimit_spec(ip: Ipv4Addr, mbps: u32) -> (String, String, String, String) {
    let [a, b, c, d] = ip.octets();
    let hex_ip = format!("{a:02x}{b:02x}{c:02x}{d:02x}");
    let rate_kbs = u64::from(mbps).saturating_mul(125);
    let burst_kb = (rate_kbs / 4).max(64);
    (
        format!("llq_u_{hex_ip}"),
        format!("llq_d_{hex_ip}"),
        format!("{rate_kbs}kb/s"),
        format!("{burst_kb}kb"),
    )
}

pub async fn apply_client_rate_limit(
    runner: &BinRunner,
    logs: &LogRing,
    ip_str: &str,
    mbps: Option<u32>,
) -> AppResult<()> {
    let Ok(ip) = ip_str.parse::<Ipv4Addr>() else {
        logs.push(
            "WARN",
            "net::qos",
            &format!("skipping QoS for non-IPv4 address {ip_str}"),
        );
        return Ok(());
    };
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        logs.push(
            "WARN",
            "net::qos",
            &format!("skipping QoS for unusable IPv4 {ip}"),
        );
        return Ok(());
    }

    remove_client_qos_rules(runner, ip).await;
    let Some(limit) = normalize_rate_limit(mbps)? else {
        remove_chain_if_empty(runner, "FORWARD", QOS_CHAIN).await;
        return Ok(());
    };

    let (ul_name, dl_name, rate_arg, burst_arg) = hashlimit_spec(ip, limit);
    let ip_s = ip.to_string();
    ensure_chain_jump(runner, "FORWARD", QOS_CHAIN).await?;
    for (dir_flag, name, mode) in [("-s", &ul_name, "srcip"), ("-d", &dl_name, "dstip")] {
        ensure_rule(
            runner,
            "iptables",
            None,
            &[
                QOS_CHAIN,
                dir_flag,
                &ip_s,
                "-m",
                "hashlimit",
                "--hashlimit-name",
                name,
                "--hashlimit-mode",
                mode,
                "--hashlimit-above",
                &rate_arg,
                "--hashlimit-burst",
                &burst_arg,
                "-j",
                "DROP",
            ],
            false,
        )
        .await?;
    }
    Ok(())
}

async fn remove_client_qos_rules(runner: &BinRunner, ip: Ipv4Addr) {
    let Ok(listing) = runner
        .run_ok("iptables", ["-w", "5", "-S", QOS_CHAIN])
        .await
    else {
        return;
    };
    let ip_s = ip.to_string();
    let (ul_name, dl_name, _, _) = hashlimit_spec(ip, 1);
    let prefix = format!("-A {QOS_CHAIN} ");
    for rest in listing.lines().filter_map(|l| l.strip_prefix(&prefix)) {
        if (rest.contains(&ul_name) || rest.contains(&dl_name))
            && (rest.contains(&format!("-s {ip_s}")) || rest.contains(&format!("-d {ip_s}")))
        {
            let mut rule = vec![QOS_CHAIN];
            rule.extend(rest.split_whitespace());
            remove_rule(runner, "iptables", None, &rule).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::write_sh_stubs;

    #[test]
    fn normalizes_limits_and_builds_bounded_hashlimit_names() {
        assert_eq!(normalize_rate_limit(None).unwrap(), None);
        assert_eq!(normalize_rate_limit(Some(0)).unwrap(), None);
        assert_eq!(normalize_rate_limit(Some(25)).unwrap(), Some(25));
        assert!(normalize_rate_limit(Some(1001)).is_err());

        let (ul, dl, rate, burst) = hashlimit_spec(Ipv4Addr::new(192, 168, 43, 25), 10);
        assert!(ul.len() <= 15 && dl.len() <= 15);
        assert_eq!(
            (ul.as_str(), dl.as_str(), rate.as_str(), burst.as_str()),
            ("llq_u_c0a82b19", "llq_d_c0a82b19", "1250kb/s", "312kb")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn adds_replaces_and_clears_client_qos_rules() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("ipt.log");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nif [ \"$3\" = \"-S\" ]; then echo '-N LINKLAN_QOS'; fi\nexit 0\n",
            log.display()
        );
        write_sh_stubs(&bin, &[("iptables", &script)]);
        let (runner, logs) = (BinRunner::new(&bin), LogRing::new());

        apply_client_rate_limit(&runner, &logs, "192.168.43.25", Some(20))
            .await
            .unwrap();
        let add_calls = std::fs::read_to_string(&log).unwrap();
        assert!(add_calls
            .contains("LINKLAN_QOS -s 192.168.43.25 -m hashlimit --hashlimit-name llq_u_c0a82b19"));
        assert!(add_calls.contains("--hashlimit-above 2500kb/s"));
        assert!(add_calls
            .contains("LINKLAN_QOS -d 192.168.43.25 -m hashlimit --hashlimit-name llq_d_c0a82b19"));

        std::fs::write(&log, "").unwrap();
        apply_client_rate_limit(&runner, &logs, "0.0.0.0", Some(20))
            .await
            .unwrap();
        assert!(std::fs::read_to_string(&log).unwrap().is_empty());

        std::fs::write(&log, "").unwrap();
        apply_client_rate_limit(&runner, &logs, "192.168.43.25", None)
            .await
            .unwrap();
        assert!(std::fs::read_to_string(&log)
            .unwrap()
            .contains("-X LINKLAN_QOS"));
    }
}
