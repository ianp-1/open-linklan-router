use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use hickory_proto::op::{Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use rand::rngs::SysRng;
use rand::TryRng;
use tokio::net::UdpSocket;

use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;
use crate::types::{
    DnsLookupRequest, DnsLookupResponse, DnsRecordType, PingRequest, PingResponse, TracerouteHop,
    TracerouteRequest, TracerouteResponse,
};

const MAX_OUTPUT_BYTES: usize = 16 * 1024;
const MAX_TRACEROUTE_TOTAL_TIMEOUT: Duration = Duration::from_secs(45);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_DNS_SERVER: &str = "1.1.1.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Ipv4,
    Ipv6,
    Hostname,
}

fn validate_target_syntax<'a>(raw: &'a str, label: &str) -> AppResult<&'a str> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 253 {
        return Err(AppError::bad_request(format!(
            "{label} must be 1..=253 characters"
        )));
    }
    if has_forbidden_target_chars(s) || s.starts_with('-') || s.contains("..") {
        return Err(AppError::bad_request(format!(
            "{label} contains invalid syntax"
        )));
    }
    Ok(s)
}

pub fn validate_target(raw: &str) -> AppResult<(String, TargetKind)> {
    let target = validate_target_syntax(raw, "target")?;
    if let Ok(ip) = target.parse::<IpAddr>() {
        let kind = if ip.is_ipv4() {
            TargetKind::Ipv4
        } else {
            TargetKind::Ipv6
        };
        return Ok((ip.to_string(), kind));
    }
    validate_rfc_hostname(target)?;
    Ok((target.to_string(), TargetKind::Hostname))
}

pub fn validate_rfc_hostname(raw: &str) -> AppResult<String> {
    let host = validate_target_syntax(raw, "hostname")?;
    let trimmed = host.strip_suffix('.').unwrap_or(host);
    if trimmed.is_empty() || trimmed.starts_with('.') {
        return Err(AppError::bad_request("hostname is malformed"));
    }
    for label in trimmed.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(AppError::bad_request(
                "hostname label must be 1..=63 characters",
            ));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(AppError::bad_request(
                "hostname label must not start or end with '-'",
            ));
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(AppError::bad_request(
                "hostname contains invalid characters",
            ));
        }
    }
    Ok(trimmed.to_ascii_lowercase())
}

pub fn validate_interface(raw: &str) -> AppResult<String> {
    let iface = raw.trim();
    if iface.is_empty() || iface.len() > 15 {
        return Err(AppError::bad_request("interface must be 1..=15 characters"));
    }
    if iface.starts_with('-') || iface.contains("..") {
        return Err(AppError::bad_request("interface name is invalid"));
    }
    if !iface
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(AppError::bad_request(
            "interface contains invalid characters",
        ));
    }
    Ok(iface.to_string())
}

fn has_forbidden_target_chars(s: &str) -> bool {
    const BAD: &[char] = &[
        '\'', '"', ';', '|', '&', '$', '`', '\\', '/', '(', ')', '<', '>', '{', '}', '[', ']', '*',
        '?', '#', '!',
    ];
    s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || BAD.contains(&c))
}

fn truncate_output(s: String) -> String {
    if s.len() <= MAX_OUTPUT_BYTES {
        return s;
    }
    let mut end = MAX_OUTPUT_BYTES;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n...[truncated]", &s[..end])
}

fn validate_range(val: u8, min: u8, max: u8, name: &str) -> AppResult<u8> {
    if !(min..=max).contains(&val) {
        return Err(AppError::bad_request(format!(
            "{name} must be between {min} and {max}"
        )));
    }
    Ok(val)
}

fn validate_optional_iface(raw: Option<&str>) -> AppResult<Option<String>> {
    match raw {
        Some(r) if !r.trim().is_empty() => Ok(Some(validate_interface(r)?)),
        _ => Ok(None),
    }
}

fn combine_stdout_stderr(stdout: &[u8], stderr: &[u8]) -> String {
    let out = String::from_utf8_lossy(stdout);
    let err = String::from_utf8_lossy(stderr);
    if err.trim().is_empty() {
        out.into_owned()
    } else if out.trim().is_empty() {
        err.into_owned()
    } else {
        format!("{out}\n{err}")
    }
}

enum TimedCmdResult {
    Output(String),
    Failed(String),
    TimedOut,
}

async fn run_timed_cmd(
    runner: &BinRunner,
    tool: &str,
    args: Vec<&str>,
    timeout: Duration,
) -> TimedCmdResult {
    match tokio::time::timeout(timeout, runner.run(tool, args)).await {
        Ok(Ok(out)) => TimedCmdResult::Output(combine_stdout_stderr(&out.stdout, &out.stderr)),
        Ok(Err(e)) => TimedCmdResult::Failed(e.to_string()),
        Err(_) => TimedCmdResult::TimedOut,
    }
}

fn timeout_hop(hop: u8) -> TracerouteHop {
    TracerouteHop {
        hop,
        address: None,
        rtt_ms: None,
        timed_out: true,
    }
}

fn ping_err(target: String, transmitted: u32, output: String, duration_ms: u64) -> PingResponse {
    PingResponse {
        ok: false,
        target,
        transmitted,
        received: 0,
        packet_loss_pct: 100.0,
        avg_rtt_ms: None,
        output,
        duration_ms,
    }
}

fn trace_err(
    target: String,
    hops: Vec<TracerouteHop>,
    output: String,
    started: Instant,
) -> TracerouteResponse {
    TracerouteResponse {
        ok: false,
        target,
        hops,
        output,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

pub async fn run_ping(runner: &BinRunner, req: PingRequest) -> AppResult<PingResponse> {
    let (target, kind) = validate_target(&req.target)?;
    let count = validate_range(req.count.unwrap_or(4), 1, 10, "count")?;
    let timeout_s = validate_range(req.timeout_s.unwrap_or(5), 1, 15, "timeout_s")?;
    let iface = validate_optional_iface(req.interface.as_deref())?;

    let tool = if kind == TargetKind::Ipv6 {
        "ping6"
    } else {
        "ping"
    };
    let (count_s, timeout_str) = (count.to_string(), timeout_s.to_string());
    let mut args = vec!["-c", count_s.as_str(), "-W", timeout_str.as_str()];
    if let Some(ref i) = iface {
        args.extend(["-I", i.as_str()]);
    }
    args.push(target.as_str());

    let started = Instant::now();
    let hard_timeout = Duration::from_secs((u64::from(count) * u64::from(timeout_s)) + 5);
    let res = run_timed_cmd(runner, tool, args, hard_timeout).await;
    let duration_ms = started.elapsed().as_millis() as u64;

    let combined = match res {
        TimedCmdResult::Output(s) => s,
        TimedCmdResult::Failed(e) => {
            return Ok(ping_err(
                target,
                0,
                format!("{tool} failed: {e}"),
                duration_ms,
            ));
        }
        TimedCmdResult::TimedOut => {
            let msg = format!("{tool} timed out after {}s", hard_timeout.as_secs());
            return Ok(ping_err(target, u32::from(count), msg, duration_ms));
        }
    };

    let (transmitted, received, packet_loss_pct, avg_rtt_ms) = parse_ping_output(&combined);
    Ok(PingResponse {
        ok: received > 0,
        target,
        transmitted,
        received,
        packet_loss_pct,
        avg_rtt_ms,
        output: truncate_output(combined.trim().to_string()),
        duration_ms,
    })
}

pub fn parse_ping_output(output: &str) -> (u32, u32, f64, Option<f64>) {
    let mut transmitted = 0u32;
    let mut received = 0u32;
    let mut loss_pct: Option<f64> = None;
    let mut avg_rtt: Option<f64> = None;

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.contains("transmitted") && trimmed.contains("received") {
            let tokens: Vec<&str> = trimmed
                .split([',', ' '])
                .filter(|s| !s.is_empty())
                .collect();
            for (idx, tok) in tokens.iter().enumerate() {
                if *tok == "transmitted" && idx >= 2 {
                    if let Ok(v) = tokens[idx - 2].parse::<u32>() {
                        transmitted = v;
                    }
                } else if *tok == "received" && idx >= 1 {
                    if let Ok(v) = tokens[idx - 1].parse::<u32>() {
                        received = v;
                    } else if idx >= 2 {
                        if let Ok(v) = tokens[idx - 2].parse::<u32>() {
                            received = v;
                        }
                    }
                } else if let Some(pct_s) = tok.strip_suffix('%') {
                    if let Ok(p) = pct_s.parse::<f64>() {
                        loss_pct = Some(p);
                    }
                }
            }
        } else if (trimmed.starts_with("rtt ") || trimmed.starts_with("round-trip "))
            && trimmed.contains('=')
        {
            if let Some((_, rhs)) = trimmed.split_once('=') {
                let stats = rhs.split_whitespace().next().unwrap_or("");
                let mut parts = stats.split('/');
                let _min = parts.next();
                if let Some(avg_s) = parts.next() {
                    if let Ok(v) = avg_s.parse::<f64>() {
                        avg_rtt = Some(v);
                    }
                }
            }
        }
    }

    let computed_loss = loss_pct.unwrap_or_else(|| {
        if transmitted == 0 {
            100.0
        } else {
            let lost = transmitted.saturating_sub(received) as f64;
            ((lost / transmitted as f64) * 1000.0).round() / 10.0
        }
    });
    (transmitted, received, computed_loss, avg_rtt)
}

pub async fn run_traceroute(
    runner: &BinRunner,
    req: TracerouteRequest,
) -> AppResult<TracerouteResponse> {
    let (target, kind) = validate_target(&req.target)?;
    let max_hops = validate_range(req.max_hops.unwrap_or(15), 1, 30, "max_hops")?;
    let timeout_s = validate_range(req.timeout_s.unwrap_or(2), 1, 10, "timeout_s")?;
    let iface = validate_optional_iface(req.interface.as_deref())?;

    let started = Instant::now();
    if kind == TargetKind::Ipv6 {
        return run_traceroute6(runner, target, max_hops, timeout_s, iface, started).await;
    }

    let (mut hops, mut lines, mut reached) = (Vec::new(), Vec::new(), false);
    let timeout_str = timeout_s.to_string();
    for ttl in 1..=max_hops {
        if started.elapsed() >= MAX_TRACEROUTE_TOTAL_TIMEOUT {
            lines.push(format!("{ttl}  * * * (total timeout)"));
            hops.push(timeout_hop(ttl));
            break;
        }
        let ttl_str = ttl.to_string();
        let mut args = vec![
            "-c",
            "1",
            "-W",
            timeout_str.as_str(),
            "-t",
            ttl_str.as_str(),
        ];
        if let Some(ref i) = iface {
            args.extend(["-I", i.as_str()]);
        }
        args.push(target.as_str());

        let hop_started = Instant::now();
        let res = run_timed_cmd(
            runner,
            "ping",
            args,
            Duration::from_secs(u64::from(timeout_s) + 2),
        )
        .await;
        let fallback_rtt = hop_started.elapsed().as_secs_f64() * 1000.0;
        let combined = match res {
            TimedCmdResult::Output(s) => s,
            TimedCmdResult::Failed(e) => {
                return Ok(trace_err(
                    target,
                    hops,
                    format!("ping failed at hop {ttl}: {e}"),
                    started,
                ));
            }
            TimedCmdResult::TimedOut => String::new(),
        };

        let (hop, is_dest) = parse_ttl_ping_hop(ttl, &combined, fallback_rtt);
        if hop.timed_out {
            lines.push(format!("{ttl}  * * *"));
        } else {
            let addr = hop.address.as_deref().unwrap_or("?");
            match hop.rtt_ms {
                Some(ms) => lines.push(format!("{ttl}  {addr}  {ms:.2} ms")),
                None => lines.push(format!("{ttl}  {addr}")),
            }
        }
        hops.push(hop);
        if is_dest {
            reached = true;
            break;
        }
    }

    let ok = reached || hops.iter().any(|h| !h.timed_out);
    Ok(TracerouteResponse {
        ok,
        target,
        hops,
        output: truncate_output(lines.join("\n")),
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

async fn run_traceroute6(
    runner: &BinRunner,
    target: String,
    max_hops: u8,
    timeout_s: u8,
    iface: Option<String>,
    started: Instant,
) -> AppResult<TracerouteResponse> {
    let (max_hops_s, timeout_str) = (max_hops.to_string(), timeout_s.to_string());
    let mut args = vec!["-n", "-m", max_hops_s.as_str(), "-w", timeout_str.as_str()];
    if let Some(ref i) = iface {
        args.extend(["-i", i.as_str()]);
    }
    args.push(target.as_str());

    let hard_timeout = Duration::from_secs(
        (u64::from(max_hops) * u64::from(timeout_s) + 5)
            .min(MAX_TRACEROUTE_TOTAL_TIMEOUT.as_secs()),
    );
    let combined = match run_timed_cmd(runner, "traceroute6", args, hard_timeout).await {
        TimedCmdResult::Output(s) => s,
        TimedCmdResult::Failed(e) => {
            return Ok(trace_err(
                target,
                Vec::new(),
                format!("traceroute6 failed: {e}"),
                started,
            ));
        }
        TimedCmdResult::TimedOut => {
            let msg = format!("traceroute6 timed out after {}s", hard_timeout.as_secs());
            return Ok(trace_err(target, Vec::new(), msg, started));
        }
    };

    let hops = parse_traceroute_output(&combined);
    let ok = hops.iter().any(|h| !h.timed_out);
    Ok(TracerouteResponse {
        ok,
        target,
        hops,
        output: truncate_output(combined.trim().to_string()),
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

pub fn parse_ttl_ping_hop(ttl: u8, output: &str, fallback_rtt_ms: f64) -> (TracerouteHop, bool) {
    let mut address: Option<String> = None;
    let mut rtt_ms: Option<f64> = None;
    let mut ttl_exceeded = false;
    let mut echo_reply = false;

    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("time to live exceeded") || lower.contains("time exceeded") {
            ttl_exceeded = true;
            if address.is_none() {
                address = extract_ip_after_keyword(line, "from ");
            }
        } else if lower.contains("bytes from ") {
            echo_reply = true;
            if address.is_none() {
                address = extract_ip_after_keyword(line, "from ");
            }
            if rtt_ms.is_none() {
                rtt_ms = extract_time_ms(line);
            }
        } else if (lower.contains("1 received") || lower.contains("1 packets received"))
            && !ttl_exceeded
        {
            echo_reply = true;
        } else if rtt_ms.is_none()
            && (lower.starts_with("rtt ") || lower.starts_with("round-trip "))
        {
            let (_, _, _, avg) = parse_ping_output(line);
            rtt_ms = avg;
        }
    }

    if !ttl_exceeded && !echo_reply {
        return (timeout_hop(ttl), false);
    }

    let final_rtt = rtt_ms.or_else(|| ttl_exceeded.then(|| super::util::round2(fallback_rtt_ms)));
    (
        TracerouteHop {
            hop: ttl,
            address,
            rtt_ms: final_rtt,
            timed_out: false,
        },
        echo_reply && !ttl_exceeded,
    )
}

pub fn parse_traceroute_output(output: &str) -> Vec<TracerouteHop> {
    let mut hops = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if trimmed.is_empty() || lower.starts_with("traceroute ") {
            continue;
        }
        let mut tokens = trimmed.split_whitespace();
        let Some(hop_str) = tokens.next() else {
            continue;
        };
        let Ok(hop_num) = hop_str.parse::<u8>() else {
            continue;
        };
        if hop_num == 0 || hop_num > 30 {
            continue;
        }
        let rest: Vec<&str> = tokens.collect();
        if rest.is_empty() || rest.iter().all(|t| *t == "*") {
            hops.push(timeout_hop(hop_num));
            continue;
        }
        let mut address: Option<String> = None;
        let mut rtt_ms: Option<f64> = None;
        for (i, tok) in rest.iter().enumerate() {
            if address.is_none() {
                let candidate = tok.trim_matches(|c| c == '(' || c == ')' || c == ',');
                if candidate.parse::<IpAddr>().is_ok() {
                    address = Some(candidate.to_string());
                }
            }
            if rtt_ms.is_none() && *tok == "ms" && i > 0 {
                if let Ok(v) = rest[i - 1].parse::<f64>() {
                    rtt_ms = Some(v);
                }
            }
        }
        let timed_out = address.is_none();
        hops.push(TracerouteHop {
            hop: hop_num,
            address,
            rtt_ms,
            timed_out,
        });
    }
    hops
}

fn extract_ip_after_keyword(line: &str, kw: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let idx = lower.find(kw)?;
    let rest = &line[idx + kw.len()..];
    for tok in rest.split_whitespace() {
        let cleaned = tok.trim_matches(|c| matches!(c, ':' | ',' | '(' | ')' | ';'));
        if cleaned.parse::<IpAddr>().is_ok() {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn extract_time_ms(line: &str) -> Option<f64> {
    let lower = line.to_ascii_lowercase();
    let idx = lower.find("time=")?;
    let rest = &line[idx + 5..];
    let num_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    num_str.parse::<f64>().ok()
}

pub async fn run_dns(req: DnsLookupRequest) -> AppResult<DnsLookupResponse> {
    let hostname = validate_rfc_hostname(&req.hostname)?;
    let server_str = req
        .server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_DNS_SERVER);
    let server_ip: IpAddr = server_str
        .parse()
        .map_err(|_| AppError::bad_request("server must be a valid IPv4 or IPv6 address"))?;
    let rtype = req.record_type.unwrap_or(DnsRecordType::A);
    run_dns_against_addr(hostname, rtype, server_ip, SocketAddr::new(server_ip, 53)).await
}

pub async fn run_dns_against_addr(
    hostname: String,
    record_type: DnsRecordType,
    server_ip: IpAddr,
    target_addr: SocketAddr,
) -> AppResult<DnsLookupResponse> {
    let rtype_label = match record_type {
        DnsRecordType::A => "A",
        DnsRecordType::Aaaa => "AAAA",
        DnsRecordType::Txt => "TXT",
    }
    .to_string();
    let server_label = server_ip.to_string();
    let dns_err = |started: Instant, error: String| {
        Ok(DnsLookupResponse {
            ok: false,
            hostname: hostname.clone(),
            record_type: rtype_label.clone(),
            server: server_label.clone(),
            records: Vec::new(),
            duration_ms: started.elapsed().as_millis() as u64,
            error: Some(error),
        })
    };

    let (tx_id, packet) = build_dns_query(&hostname, record_type)?;
    let started = Instant::now();
    let bind_addr: SocketAddr = match target_addr {
        SocketAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        SocketAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };

    let sock = match UdpSocket::bind(bind_addr).await {
        Ok(s) => s,
        Err(e) => return dns_err(started, format!("udp bind failed: {e}")),
    };
    if let Err(e) = sock.connect(target_addr).await {
        return dns_err(started, format!("dns connect failed: {e}"));
    }
    if let Err(e) = sock.send(&packet).await {
        return dns_err(started, format!("dns send failed: {e}"));
    }

    let mut buf = [0u8; 4096];
    let recv_res = tokio::time::timeout(DNS_TIMEOUT, async {
        loop {
            let len = sock.recv(&mut buf).await?;
            if len >= 2 && u16::from_be_bytes([buf[0], buf[1]]) == tx_id {
                return Ok::<usize, std::io::Error>(len);
            }
        }
    })
    .await;

    let len = match recv_res {
        Ok(Ok(n)) => n,
        Ok(Err(e)) => return dns_err(started, format!("dns recv failed: {e}")),
        Err(_) => {
            return dns_err(
                started,
                format!("dns query timed out after {}s", DNS_TIMEOUT.as_secs()),
            );
        }
    };
    let duration_ms = started.elapsed().as_millis() as u64;

    match parse_dns_response(&buf[..len], tx_id, record_type) {
        Ok(records) => Ok(DnsLookupResponse {
            ok: true,
            hostname,
            record_type: rtype_label,
            server: server_label,
            records,
            duration_ms,
            error: None,
        }),
        Err(err) => dns_err(started, err),
    }
}

pub fn build_dns_query(hostname: &str, record_type: DnsRecordType) -> AppResult<(u16, Vec<u8>)> {
    let fqdn = format!("{hostname}.");
    let name = Name::from_ascii(&fqdn)
        .map_err(|e| AppError::bad_request(format!("invalid DNS name: {e}")))?;
    let rtype = match record_type {
        DnsRecordType::A => RecordType::A,
        DnsRecordType::Aaaa => RecordType::AAAA,
        DnsRecordType::Txt => RecordType::TXT,
    };
    let mut id_bytes = [0u8; 2];
    SysRng
        .try_fill_bytes(&mut id_bytes)
        .map_err(|e| AppError::internal(format!("os rng: {e}")))?;
    let tx_id = u16::from_be_bytes(id_bytes);

    let mut msg = Message::query();
    msg.metadata.id = tx_id;
    msg.metadata.recursion_desired = true;
    msg.queries.push(Query::query(name, rtype));
    let wire = msg
        .to_vec()
        .map_err(|e| AppError::internal(format!("dns query encode: {e}")))?;
    Ok((tx_id, wire))
}

pub fn parse_dns_response(
    packet: &[u8],
    expected_tx_id: u16,
    record_type: DnsRecordType,
) -> Result<Vec<String>, String> {
    let msg = Message::from_vec(packet).map_err(|e| format!("invalid DNS response: {e}"))?;
    if msg.metadata.id != expected_tx_id {
        return Err("DNS transaction ID mismatch".to_string());
    }
    if msg.metadata.response_code != ResponseCode::NoError {
        return Err(format!("DNS error: {:?}", msg.metadata.response_code));
    }
    let mut records = Vec::new();
    for rec in &msg.answers {
        match (record_type, &rec.data) {
            (DnsRecordType::A, RData::A(ip)) => records.push(ip.0.to_string()),
            (DnsRecordType::Aaaa, RData::AAAA(ip6)) => records.push(ip6.0.to_string()),
            (DnsRecordType::Txt, RData::TXT(txt)) => {
                let mut combined = String::new();
                for part in &txt.txt_data {
                    combined.push_str(&String::from_utf8_lossy(part));
                }
                records.push(combined);
            }
            _ => {}
        }
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::op::MessageType;
    use hickory_proto::rr::rdata::{A, AAAA, TXT};
    use hickory_proto::rr::Record;

    #[test]
    fn validator_accepts_valid_targets_and_rejects_injection() {
        assert_eq!(validate_target("1.1.1.1").unwrap().1, TargetKind::Ipv4);
        assert_eq!(validate_target("2001:db8::1").unwrap().1, TargetKind::Ipv6);
        assert_eq!(
            validate_target("google.com").unwrap().1,
            TargetKind::Hostname
        );
        assert_eq!(
            validate_target("sub-1.example.org").unwrap().1,
            TargetKind::Hostname
        );
        for bad in [
            "",
            "   ",
            "1.1.1.1; rm -rf /",
            "$(whoami)",
            "`id`",
            "-c 1 1.1.1.1",
            "--version",
            "example..com",
            "a b",
            "foo|bar",
            "foo&bar",
            "\"example.com\"",
            "'example.com'",
            &"a".repeat(254),
        ] {
            assert!(validate_target(bad).is_err(), "expected reject for {bad:?}");
        }

        assert_eq!(validate_interface("ccmni1").unwrap(), "ccmni1");
        assert_eq!(validate_interface("ap0").unwrap(), "ap0");
        assert_eq!(validate_interface("eth0.10").unwrap(), "eth0.10");
        for bad in [
            "",
            "-i",
            "ccmni1;id",
            "iface with space",
            "waytoolonginterface",
        ] {
            assert!(
                validate_interface(bad).is_err(),
                "expected iface reject for {bad:?}"
            );
        }
    }

    #[test]
    fn parses_iputils_and_busybox_ping_output() {
        let iputils = "\
PING 1.1.1.1 (1.1.1.1) 56(84) bytes of data.
64 bytes from 1.1.1.1: icmp_seq=1 ttl=57 time=14.2 ms
64 bytes from 1.1.1.1: icmp_seq=2 ttl=57 time=18.6 ms

--- 1.1.1.1 ping statistics ---
2 packets transmitted, 2 received, 0% packet loss, time 1001ms
rtt min/avg/max/mdev = 14.200/16.400/18.600/2.200 ms
";
        let (tx, rx, loss, avg) = parse_ping_output(iputils);
        assert_eq!((tx, rx, loss, avg), (2, 2, 0.0, Some(16.4)));

        let busybox = "\
PING 8.8.8.8 (8.8.8.8): 56 data bytes
64 bytes from 8.8.8.8: seq=0 ttl=115 time=22.1 ms

--- 8.8.8.8 ping statistics ---
3 packets transmitted, 1 packets received, 66.7% packet loss
round-trip min/avg/max = 22.1/22.1/22.1 ms
";
        let (tx, rx, loss, avg) = parse_ping_output(busybox);
        assert_eq!((tx, rx, loss, avg), (3, 1, 66.7, Some(22.1)));
    }

    #[test]
    fn parses_ttl_ping_hops_and_traceroute6_output() {
        let exceeded = "From 10.0.0.1 icmp_seq=1 Time to live exceeded\n1 packets transmitted, 0 received, +1 errors, 100% packet loss\n";
        let (h1, done1) = parse_ttl_ping_hop(1, exceeded, 8.5);
        assert!(!done1);
        assert!(!h1.timed_out);
        assert_eq!(h1.address.as_deref(), Some("10.0.0.1"));
        assert_eq!(h1.rtt_ms, Some(8.5));

        let reply = "64 bytes from 1.1.1.1: icmp_seq=1 ttl=57 time=12.4 ms\n1 packets transmitted, 1 received, 0% packet loss\n";
        let (h2, done2) = parse_ttl_ping_hop(2, reply, 15.0);
        assert!(done2);
        assert_eq!(h2.address.as_deref(), Some("1.1.1.1"));
        assert_eq!(h2.rtt_ms, Some(12.4));

        let (h3, done3) = parse_ttl_ping_hop(3, "1 packets transmitted, 0 received", 2000.0);
        assert!(!done3);
        assert!(h3.timed_out);

        let tr6 = "\
traceroute to 2001:db8::1 (2001:db8::1), 30 hops max, 64 byte packets
 1  fe80::1  2.345 ms  2.100 ms  2.000 ms
 2  * * *
 3  2001:db8::1  19.876 ms  19.500 ms  19.100 ms
";
        let parsed = parse_traceroute_output(tr6);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].address.as_deref(), Some("fe80::1"));
        assert_eq!(parsed[0].rtt_ms, Some(2.345));
        assert!(parsed[1].timed_out);
        assert_eq!(parsed[2].address.as_deref(), Some("2001:db8::1"));
    }

    #[test]
    fn builds_and_parses_dns_a_aaaa_txt_packets() {
        for (rtype, rdata, expected) in [
            (
                DnsRecordType::A,
                RData::A(A(Ipv4Addr::new(93, 184, 216, 34))),
                "93.184.216.34",
            ),
            (
                DnsRecordType::Aaaa,
                RData::AAAA(AAAA("2606:2800:220:1:248:1893:25c8:1946".parse().unwrap())),
                "2606:2800:220:1:248:1893:25c8:1946",
            ),
            (
                DnsRecordType::Txt,
                RData::TXT(
                    TXT::try_new(
                        [b"v=spf1 ".to_vec(), b"include:example.com".to_vec()].into_iter(),
                    )
                    .unwrap(),
                ),
                "v=spf1 include:example.com",
            ),
        ] {
            let (tx_id, wire) = build_dns_query("example.com", rtype).unwrap();
            let req = Message::from_vec(&wire).unwrap();
            let mut resp = req.into_response();
            resp.metadata.message_type = MessageType::Response;
            resp.metadata.response_code = ResponseCode::NoError;
            let rec = Record::from_rdata(Name::from_ascii("example.com.").unwrap(), 300, rdata);
            resp.answers.push(rec);
            let resp_wire = resp.to_vec().unwrap();
            let out = parse_dns_response(&resp_wire, tx_id, rtype).unwrap();
            assert_eq!(out, vec![expected.to_string()]);
        }
    }

    #[tokio::test]
    async fn run_dns_roundtrips_against_local_udp_mock() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = server.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let (len, peer) = server.recv_from(&mut buf).await.unwrap();
            let req = Message::from_vec(&buf[..len]).unwrap();
            let mut resp = req.into_response();
            resp.metadata.message_type = MessageType::Response;
            resp.metadata.response_code = ResponseCode::NoError;
            resp.answers.push(Record::from_rdata(
                Name::from_ascii("example.com.").unwrap(),
                60,
                RData::A(A(Ipv4Addr::new(1, 2, 3, 4))),
            ));
            server.send_to(&resp.to_vec().unwrap(), peer).await.unwrap();
        });

        let res = run_dns_against_addr(
            "example.com".into(),
            DnsRecordType::A,
            server_addr.ip(),
            server_addr,
        )
        .await
        .unwrap();
        assert!(res.ok);
        assert_eq!(res.records, vec!["1.2.3.4"]);
    }
}
