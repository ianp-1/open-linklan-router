use std::collections::HashSet;

use crate::error::AppResult;
use crate::shim_exec::BinRunner;

pub(crate) fn xt_args<'a>(table: Option<&'a str>, tail: &[&'a str]) -> Vec<&'a str> {
    let mut args = Vec::with_capacity(tail.len() + 4);
    args.extend_from_slice(&["-w", "5"]);
    if let Some(t) = table {
        args.extend_from_slice(&["-t", t]);
    }
    args.extend_from_slice(tail);
    args
}

fn rule_args<'a>(table: Option<&'a str>, op: &'a str, rule: &[&'a str]) -> Vec<&'a str> {
    let mut args = Vec::with_capacity(rule.len() + 5);
    args.extend_from_slice(&["-w", "5"]);
    if let Some(t) = table {
        args.extend_from_slice(&["-t", t]);
    }
    args.push(op);
    args.extend_from_slice(rule);
    args
}

pub async fn ensure_rule(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    rule: &[&str],
    insert: bool,
) -> AppResult<()> {
    if check_rule(runner, tool, table, rule).await {
        return Ok(());
    }
    let op = if insert { "-I" } else { "-A" };
    runner.run_ok(tool, rule_args(table, op, rule)).await?;
    Ok(())
}

pub async fn remove_rule(runner: &BinRunner, tool: &str, table: Option<&str>, rule: &[&str]) {
    let del = rule_args(table, "-D", rule);
    for _ in 0..32 {
        if runner
            .run(tool, &del)
            .await
            .map(|o| !o.status.success())
            .unwrap_or(true)
        {
            break;
        }
    }
}

pub async fn check_rule(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    rule: &[&str],
) -> bool {
    runner
        .run(tool, rule_args(table, "-C", rule))
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub async fn chain_exists(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    chain: &str,
) -> bool {
    runner
        .run(tool, xt_args(table, &["-S", chain]))
        .await
        .is_ok_and(|o| o.status.success())
}

pub async fn ensure_chain_jump_for(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    parent_chain: &str,
    chain: &str,
) -> AppResult<()> {
    if !chain_exists(runner, tool, table, chain).await {
        runner.run_ok(tool, xt_args(table, &["-N", chain])).await?;
    }
    ensure_rule(runner, tool, table, &[parent_chain, "-j", chain], true).await
}

pub async fn ensure_chain_jump(
    runner: &BinRunner,
    parent_chain: &str,
    chain: &str,
) -> AppResult<()> {
    ensure_chain_jump_for(runner, "iptables", None, parent_chain, chain).await
}

pub async fn flush_chain(runner: &BinRunner, tool: &str, table: Option<&str>, chain: &str) {
    let _ = runner.run(tool, xt_args(table, &["-F", chain])).await;
}

pub async fn flush_chain_if_exists(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    chain: &str,
) {
    if chain_exists(runner, tool, table, chain).await {
        flush_chain(runner, tool, table, chain).await;
    }
}

pub async fn teardown_chain(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    parent_chain: &str,
    chain: &str,
) {
    if !chain_exists(runner, tool, table, chain).await {
        return;
    }
    remove_rule(runner, tool, table, &[parent_chain, "-j", chain]).await;
    flush_chain(runner, tool, table, chain).await;
    let _ = runner.run(tool, xt_args(table, &["-X", chain])).await;
}

pub async fn remove_chain_if_empty_for(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    parent_chain: &str,
    chain: &str,
) {
    if !chain_exists(runner, tool, table, chain).await {
        return;
    }
    if let Ok(list) = runner.run_ok(tool, xt_args(table, &["-S", chain])).await {
        let prefix = format!("-A {chain} ");
        if !list.lines().any(|l| l.starts_with(&prefix)) {
            remove_rule(runner, tool, table, &[parent_chain, "-j", chain]).await;
            let _ = runner.run(tool, xt_args(table, &["-X", chain])).await;
        }
    }
}

pub async fn remove_chain_if_empty(runner: &BinRunner, parent_chain: &str, chain: &str) {
    remove_chain_if_empty_for(runner, "iptables", None, parent_chain, chain).await;
}

pub async fn pair_rule(
    runner: &BinRunner,
    tool: &str,
    chain: &str,
    a: &str,
    b: &str,
    target: &str,
    add: bool,
) -> AppResult<()> {
    for (i, o) in [(a, b), (b, a)] {
        let rule = [chain, "-i", i, "-o", o, "-j", target];
        if add {
            ensure_rule(runner, tool, None, &rule, false).await?;
        } else {
            remove_rule(runner, tool, None, &rule).await;
        }
    }
    Ok(())
}

/// Cached `iptables -w 5 [-t <table>] -S <chain>` snapshot to avoid redundant `-C` and no-op `-D`
/// forks. Returns `None` when `-S` fails or emits no chain header (e.g. minimal unit-test stubs),
/// falling back to `ensure_rule`/`remove_rule`.
pub(crate) struct ChainSnapshot {
    chain: String,
    rules: HashSet<Vec<String>>,
}

impl ChainSnapshot {
    pub(crate) async fn fetch(
        runner: &BinRunner,
        tool: &str,
        table: Option<&str>,
        chain: &str,
    ) -> Option<Self> {
        let stdout = runner
            .run_ok(tool, xt_args(table, &["-S", chain]))
            .await
            .ok()?;
        Self::parse(chain, &stdout)
    }

    pub(crate) fn parse(chain: &str, stdout: &str) -> Option<Self> {
        let policy_prefix = format!("-P {chain} ");
        let new_exact = format!("-N {chain}");
        let append_prefix = format!("-A {chain} ");
        let mut saw_header = false;
        let mut rules = HashSet::new();
        for raw in stdout.lines() {
            let line = raw.trim();
            if line.starts_with(&policy_prefix) || line == new_exact {
                saw_header = true;
            } else if let Some(rest) = line.strip_prefix(&append_prefix) {
                saw_header = true;
                rules.insert(canonical_rule_tokens(rest.split_whitespace()));
            }
        }
        saw_header.then(|| Self {
            chain: chain.to_string(),
            rules,
        })
    }

    pub(crate) fn contains(&self, rule: &[&str]) -> bool {
        let Some((&chain, spec)) = rule.split_first() else {
            return false;
        };
        chain == self.chain
            && self
                .rules
                .contains(&canonical_rule_tokens(spec.iter().copied()))
    }
}

fn canonical_rule_tokens<'a>(iter: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending_proto: Option<&'a str> = None;
    let mut iter = iter.peekable();
    while let Some(tok) = iter.next() {
        if tok == "-p" {
            out.push(tok.to_string());
            if let Some(&proto) = iter.peek() {
                pending_proto = Some(proto);
                out.push(iter.next().unwrap().to_string());
            }
            continue;
        }
        if tok == "-m" {
            if let (Some(proto), Some(&m_name)) = (pending_proto, iter.peek()) {
                if (proto == "tcp" || proto == "udp") && m_name == proto {
                    let _ = iter.next();
                    continue;
                }
            }
        }
        out.push(tok.to_string());
    }
    out
}

pub(crate) async fn ensure_rule_cached(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    snapshot: Option<&ChainSnapshot>,
    rule: &[&str],
    insert: bool,
) -> AppResult<()> {
    match snapshot {
        Some(snap) => {
            if snap.contains(rule) {
                return Ok(());
            }
            let op = if insert { "-I" } else { "-A" };
            runner.run_ok(tool, rule_args(table, op, rule)).await?;
            Ok(())
        }
        None => ensure_rule(runner, tool, table, rule, insert).await,
    }
}

pub(crate) async fn remove_rule_cached(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    snapshot: Option<&ChainSnapshot>,
    rule: &[&str],
) {
    if snapshot.is_some_and(|snap| !snap.contains(rule)) {
        return;
    }
    remove_rule(runner, tool, table, rule).await;
}

pub(crate) async fn sync_rule_cached(
    runner: &BinRunner,
    tool: &str,
    table: Option<&str>,
    snapshot: Option<&ChainSnapshot>,
    rule: &[&str],
    insert: bool,
    add: bool,
) -> AppResult<()> {
    if add {
        ensure_rule_cached(runner, tool, table, snapshot, rule, insert).await
    } else {
        remove_rule_cached(runner, tool, table, snapshot, rule).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shim_exec::FakeCommandRunner;
    use std::sync::Arc;

    fn runner_with(fake: &Arc<FakeCommandRunner>) -> BinRunner {
        BinRunner::new("/nonexistent/bin").with_runner(fake.clone())
    }

    fn call_args(fake: &FakeCommandRunner) -> Vec<Vec<String>> {
        fake.calls().into_iter().map(|c| c.args).collect()
    }

    #[tokio::test]
    async fn ensure_rule_skips_existing_and_passes_wait_for_append_or_insert() {
        let rule = &["FORWARD", "-s", "192.168.43.10", "-j", "DROP"];

        let fake_present = Arc::new(FakeCommandRunner::new());
        fake_present.push_ok("iptables", "");
        ensure_rule(&runner_with(&fake_present), "iptables", None, rule, false)
            .await
            .unwrap();
        assert_eq!(
            call_args(&fake_present),
            vec![vec![
                "-w",
                "5",
                "-C",
                "FORWARD",
                "-s",
                "192.168.43.10",
                "-j",
                "DROP"
            ]]
        );

        let fake_append = Arc::new(FakeCommandRunner::new());
        fake_append.push_exit("iptables", 1, "", "");
        fake_append.push_ok("iptables", "");
        ensure_rule(&runner_with(&fake_append), "iptables", None, rule, false)
            .await
            .unwrap();
        assert_eq!(
            call_args(&fake_append),
            vec![
                vec![
                    "-w",
                    "5",
                    "-C",
                    "FORWARD",
                    "-s",
                    "192.168.43.10",
                    "-j",
                    "DROP"
                ],
                vec![
                    "-w",
                    "5",
                    "-A",
                    "FORWARD",
                    "-s",
                    "192.168.43.10",
                    "-j",
                    "DROP"
                ],
            ]
        );

        let fake_insert = Arc::new(FakeCommandRunner::new());
        fake_insert.push_exit("iptables", 1, "", "");
        fake_insert.push_ok("iptables", "");
        ensure_rule(
            &runner_with(&fake_insert),
            "iptables",
            Some("nat"),
            &["POSTROUTING", "-o", "rmnet0", "-j", "MASQUERADE"],
            true,
        )
        .await
        .unwrap();
        assert_eq!(
            call_args(&fake_insert),
            vec![
                vec![
                    "-w",
                    "5",
                    "-t",
                    "nat",
                    "-C",
                    "POSTROUTING",
                    "-o",
                    "rmnet0",
                    "-j",
                    "MASQUERADE"
                ],
                vec![
                    "-w",
                    "5",
                    "-t",
                    "nat",
                    "-I",
                    "POSTROUTING",
                    "-o",
                    "rmnet0",
                    "-j",
                    "MASQUERADE"
                ],
            ]
        );

        let fake_fail = Arc::new(FakeCommandRunner::new());
        fake_fail.push_exit("iptables", 1, "", "");
        fake_fail.push_exit("iptables", 2, "", "bad rule");
        assert!(
            ensure_rule(&runner_with(&fake_fail), "iptables", None, rule, false)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn remove_rule_passes_xtables_wait_and_deletes_duplicates() {
        let fake = Arc::new(FakeCommandRunner::new());
        fake.push_ok("iptables", "");
        fake.push_ok("iptables", "");
        fake.push_exit("iptables", 1, "", "");
        remove_rule(
            &runner_with(&fake),
            "iptables",
            Some("nat"),
            &["PREROUTING", "-i", "rndis0", "-j", "ACCEPT"],
        )
        .await;
        let args = call_args(&fake);
        assert_eq!(args.len(), 3);
        for call in args {
            assert_eq!(
                call,
                vec![
                    "-w",
                    "5",
                    "-t",
                    "nat",
                    "-D",
                    "PREROUTING",
                    "-i",
                    "rndis0",
                    "-j",
                    "ACCEPT"
                ]
            );
        }

        let fake_io = Arc::new(FakeCommandRunner::new());
        fake_io.push_io_err("iptables", std::io::ErrorKind::NotFound, "missing");
        remove_rule(
            &runner_with(&fake_io),
            "iptables",
            None,
            &["FORWARD", "-j", "DROP"],
        )
        .await;
        assert_eq!(
            call_args(&fake_io),
            vec![vec!["-w", "5", "-D", "FORWARD", "-j", "DROP"]]
        );
    }

    #[tokio::test]
    async fn ensure_chain_jump_creates_chain_and_inserts_jump_idempotently() {
        let fake_new = Arc::new(FakeCommandRunner::new());
        fake_new.push_exit("iptables", 1, "", "No chain");
        fake_new.push_ok("iptables", "");
        fake_new.push_exit("iptables", 1, "", "");
        fake_new.push_ok("iptables", "");
        ensure_chain_jump(&runner_with(&fake_new), "FORWARD", "LINKLAN_CLIENT_BLOCK")
            .await
            .unwrap();
        assert_eq!(
            call_args(&fake_new),
            vec![
                vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-N", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-C", "FORWARD", "-j", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-I", "FORWARD", "-j", "LINKLAN_CLIENT_BLOCK"],
            ]
        );

        let fake_existing = Arc::new(FakeCommandRunner::new());
        fake_existing.push_ok("iptables", "-N LINKLAN_CLIENT_BLOCK\n");
        fake_existing.push_ok("iptables", "");
        ensure_chain_jump(
            &runner_with(&fake_existing),
            "FORWARD",
            "LINKLAN_CLIENT_BLOCK",
        )
        .await
        .unwrap();
        assert_eq!(
            call_args(&fake_existing),
            vec![
                vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-C", "FORWARD", "-j", "LINKLAN_CLIENT_BLOCK"],
            ]
        );
    }

    #[tokio::test]
    async fn remove_chain_if_empty_handles_missing_non_empty_and_empty_chains() {
        let fake_missing = Arc::new(FakeCommandRunner::new());
        fake_missing.push_exit("iptables", 1, "", "No chain");
        remove_chain_if_empty(
            &runner_with(&fake_missing),
            "FORWARD",
            "LINKLAN_CLIENT_BLOCK",
        )
        .await;
        assert_eq!(
            call_args(&fake_missing),
            vec![vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"]]
        );

        let fake_non_empty = Arc::new(FakeCommandRunner::new());
        let populated =
            "-N LINKLAN_CLIENT_BLOCK\n-A LINKLAN_CLIENT_BLOCK -s 192.168.43.10 -j DROP\n";
        fake_non_empty.push_ok("iptables", populated);
        fake_non_empty.push_ok("iptables", populated);
        remove_chain_if_empty(
            &runner_with(&fake_non_empty),
            "FORWARD",
            "LINKLAN_CLIENT_BLOCK",
        )
        .await;
        assert_eq!(
            call_args(&fake_non_empty),
            vec![
                vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"],
            ]
        );

        let fake_empty = Arc::new(FakeCommandRunner::new());
        fake_empty.push_ok("iptables", "-N LINKLAN_CLIENT_BLOCK\n");
        fake_empty.push_ok("iptables", "-N LINKLAN_CLIENT_BLOCK\n");
        fake_empty.push_ok("iptables", "");
        fake_empty.push_exit("iptables", 1, "", "");
        fake_empty.push_ok("iptables", "");
        remove_chain_if_empty(&runner_with(&fake_empty), "FORWARD", "LINKLAN_CLIENT_BLOCK").await;
        assert_eq!(
            call_args(&fake_empty),
            vec![
                vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-S", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-D", "FORWARD", "-j", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-D", "FORWARD", "-j", "LINKLAN_CLIENT_BLOCK"],
                vec!["-w", "5", "-X", "LINKLAN_CLIENT_BLOCK"],
            ]
        );
    }

    #[test]
    fn chain_snapshot_canonicalizes_proto_match_and_rejects_empty_stdout() {
        assert!(ChainSnapshot::parse("INPUT", "").is_none());
        let snap = ChainSnapshot::parse(
            "PREROUTING",
            "-P PREROUTING ACCEPT\n-A PREROUTING  -i ap0 -p udp -m udp --dport 53 -j REDIRECT --to-ports 5353\n",
        )
        .unwrap();
        assert!(snap.contains(&[
            "PREROUTING",
            "-i",
            "ap0",
            "-p",
            "udp",
            "--dport",
            "53",
            "-j",
            "REDIRECT",
            "--to-ports",
            "5353",
        ]));
        assert!(!snap.contains(&[
            "PREROUTING",
            "-i",
            "ap0",
            "-p",
            "tcp",
            "--dport",
            "53",
            "-j",
            "REDIRECT",
            "--to-ports",
            "5353",
        ]));
        let empty = ChainSnapshot::parse("tetherctrl_FORWARD", "-N tetherctrl_FORWARD\n").unwrap();
        assert!(!empty.contains(&[
            "tetherctrl_FORWARD",
            "-i",
            "ap0",
            "-o",
            "tailscale0",
            "-j",
            "ACCEPT"
        ]));
    }
}
