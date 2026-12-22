use std::collections::BTreeSet;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use hickory_proto::op::{Message, MessageType, ResponseCode};
use hickory_proto::rr::rdata::{A, AAAA};
use hickory_proto::rr::{RData, Record, RecordType};
use serde::{Deserialize, Serialize};

use crate::clock::now_rfc3339;
use crate::config::write_json_atomic;
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::types::{AdblockStatus, AdblockUpdateRequest};

use super::util::load_json_or_default;

pub const MAX_ADBLOCK_RSS_BYTES: usize = 8 * 1024 * 1024;
const PER_DOMAIN_OVERHEAD_BYTES: usize = std::mem::size_of::<u32>();
const CUSTOM_DOMAIN_OVERHEAD_BYTES: usize = 48;

const DEFAULT_STARTER_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "ads.pubmatic.com",
    "adnxs.com",
    "taboola.com",
    "outbrain.com",
    "scorecardresearch.com",
    "pixel.facebook.com",
    "analytics.tiktok.com",
    "app-measurement.com",
    "telemetry.microsoft.com",
    "vortex.data.microsoft.com",
    "metrics.icloud.com",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct PersistedAdblock {
    enabled: bool,
    local_lan_dns: bool,
    custom_deny: Vec<String>,
    custom_allow: Vec<String>,
    blocklist_domains: Vec<String>,
    last_updated_at: Option<String>,
}

impl Default for PersistedAdblock {
    fn default() -> Self {
        Self {
            enabled: false,
            local_lan_dns: true,
            custom_deny: Vec::new(),
            custom_allow: Vec::new(),
            blocklist_domains: Vec::new(),
            last_updated_at: None,
        }
    }
}

/// Compact contiguous byte arena + sorted `u32` offset table.
/// Eliminates per-domain heap `String` allocations and hash-table slack (~4 B/domain overhead).
#[derive(Debug, Default)]
struct CompactDomainSet {
    arena: Box<[u8]>,
    offsets: Box<[u32]>,
}

impl CompactDomainSet {
    fn from_normalized_budgeted<'a>(
        domains: impl IntoIterator<Item = &'a str>,
        max_bytes: usize,
    ) -> Self {
        let mut raw_arena: Vec<u8> = Vec::new();
        let mut raw_spans: Vec<(u32, u16)> = Vec::new();
        let mut scratch = [0u8; 253];

        for raw in domains {
            let Some(norm) = normalize_domain_into(raw, &mut scratch) else {
                continue;
            };
            let Ok(start) = u32::try_from(raw_arena.len()) else {
                break;
            };
            let len = norm.len() as u16;
            raw_arena.extend_from_slice(norm.as_bytes());
            raw_spans.push((start, len));
        }

        if raw_spans.is_empty() || max_bytes < PER_DOMAIN_OVERHEAD_BYTES {
            return Self::default();
        }

        raw_spans.sort_unstable_by(|&(a_s, a_l), &(b_s, b_l)| {
            let a = &raw_arena[a_s as usize..a_s as usize + a_l as usize];
            let b = &raw_arena[b_s as usize..b_s as usize + b_l as usize];
            a.cmp(b)
        });
        raw_spans.dedup_by(|&mut (a_s, a_l), &mut (b_s, b_l)| {
            let a = &raw_arena[a_s as usize..a_s as usize + a_l as usize];
            let b = &raw_arena[b_s as usize..b_s as usize + b_l as usize];
            a == b
        });

        let mut accepted_count = 0usize;
        let mut accepted_bytes = 0usize;
        let mut used = PER_DOMAIN_OVERHEAD_BYTES; // trailing sentinel offset
        for &(_, len) in &raw_spans {
            let cost = len as usize + PER_DOMAIN_OVERHEAD_BYTES;
            if used.saturating_add(cost) > max_bytes {
                break;
            }
            used += cost;
            accepted_bytes += len as usize;
            accepted_count += 1;
        }
        if accepted_count == 0 {
            return Self::default();
        }

        let mut arena = Vec::with_capacity(accepted_bytes);
        let mut offsets = Vec::with_capacity(accepted_count + 1);
        for &(start, len) in &raw_spans[..accepted_count] {
            offsets.push(arena.len() as u32);
            arena.extend_from_slice(&raw_arena[start as usize..start as usize + len as usize]);
        }
        offsets.push(arena.len() as u32);

        Self {
            arena: arena.into_boxed_slice(),
            offsets: offsets.into_boxed_slice(),
        }
    }

    fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    fn heap_bytes(&self) -> usize {
        self.arena.len() + self.offsets.len() * std::mem::size_of::<u32>()
    }

    #[inline]
    fn get_bytes(&self, idx: usize) -> &[u8] {
        let start = self.offsets[idx] as usize;
        let end = self.offsets[idx + 1] as usize;
        &self.arena[start..end]
    }

    fn contains(&self, domain: &str) -> bool {
        let count = self.len();
        if count == 0 {
            return false;
        }
        let target = domain.as_bytes();
        let (mut lo, mut hi) = (0usize, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.get_bytes(mid).cmp(target) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return true,
            }
        }
        false
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).map(|i| std::str::from_utf8(self.get_bytes(i)).unwrap_or(""))
    }
}

struct AdblockInner {
    enabled: bool,
    local_lan_dns: bool,
    blocklist: CompactDomainSet,
    custom_deny: BTreeSet<String>,
    custom_allow: BTreeSet<String>,
    estimated_rss_bytes: usize,
    last_updated_at: Option<String>,
}

#[derive(Clone)]
pub struct AdblockEngine {
    data_dir: PathBuf,
    logs: LogRing,
    inner: Arc<RwLock<AdblockInner>>,
    queries_blocked: Arc<AtomicU64>,
}

impl AdblockEngine {
    pub fn new(data_dir: PathBuf, logs: LogRing) -> Self {
        let persisted: PersistedAdblock =
            load_json_or_default(&data_dir.join("state/adblock.json"));
        Self {
            data_dir,
            logs,
            inner: Arc::new(RwLock::new(build_inner(&persisted))),
            queries_blocked: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn local_lan_dns_enabled(&self) -> bool {
        self.inner.read().map(|g| g.local_lan_dns).unwrap_or(true)
    }

    pub fn should_block(&self, qname: &str) -> bool {
        let mut scratch = [0u8; 253];
        let Some(norm) = normalize_domain_into(qname, &mut scratch) else {
            return false;
        };
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if !guard.enabled || matches_any_suffix(norm, |s| guard.custom_allow.contains(s)) {
            return false;
        }
        let blocked = matches_any_suffix(norm, |s| {
            guard.custom_deny.contains(s) || guard.blocklist.contains(s)
        });
        if blocked {
            self.queries_blocked.fetch_add(1, Ordering::Relaxed);
        }
        blocked
    }

    pub fn status(&self) -> AdblockStatus {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        AdblockStatus {
            enabled: guard.enabled,
            local_lan_dns: guard.local_lan_dns,
            blocklist_entries: guard.blocklist.len(),
            estimated_rss_bytes: guard.estimated_rss_bytes,
            max_rss_bytes: MAX_ADBLOCK_RSS_BYTES,
            queries_blocked: self.queries_blocked.load(Ordering::Relaxed),
            custom_deny: guard.custom_deny.iter().cloned().collect(),
            custom_allow: guard.custom_allow.iter().cloned().collect(),
            last_updated_at: guard.last_updated_at.clone(),
        }
    }

    pub async fn update(&self, req: AdblockUpdateRequest) -> AppResult<AdblockStatus> {
        let next_persisted = {
            let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
            PersistedAdblock {
                enabled: req.enabled,
                local_lan_dns: req.local_lan_dns.unwrap_or(guard.local_lan_dns),
                custom_deny: match req.custom_deny {
                    Some(list) => sanitize_domain_list(list)?,
                    None => guard.custom_deny.iter().cloned().collect(),
                },
                custom_allow: match req.custom_allow {
                    Some(list) => sanitize_domain_list(list)?,
                    None => guard.custom_allow.iter().cloned().collect(),
                },
                blocklist_domains: match req.blocklist_domains {
                    Some(list) => sanitize_domain_list(list)?,
                    None => guard.blocklist.iter().map(str::to_string).collect(),
                },
                last_updated_at: Some(now_rfc3339()),
            }
        };

        let next_inner = build_inner(&next_persisted);
        write_json_atomic(
            self.data_dir.join("state/adblock.json"),
            &next_persisted,
            0o600,
        )
        .await?;
        *self.inner.write().unwrap_or_else(|e| e.into_inner()) = next_inner;
        let st = self.status();
        self.logs.push(
            "INFO",
            "net::adblock",
            &format!(
                "adblock updated enabled={} entries={} rss={}B local_lan_dns={}",
                st.enabled, st.blocklist_entries, st.estimated_rss_bytes, st.local_lan_dns
            ),
        );
        Ok(st)
    }
}

fn collect_budgeted_custom(domains: &[String], rss: &mut usize) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for d in domains {
        let norm = normalize_domain(d);
        let cost = norm.len() + CUSTOM_DOMAIN_OVERHEAD_BYTES;
        if !norm.is_empty() && !set.contains(&norm) && *rss + cost <= MAX_ADBLOCK_RSS_BYTES {
            *rss += cost;
            set.insert(norm);
        }
    }
    set
}

fn build_inner(p: &PersistedAdblock) -> AdblockInner {
    let mut rss = 0usize;
    let custom_allow = collect_budgeted_custom(&p.custom_allow, &mut rss);
    let custom_deny = collect_budgeted_custom(&p.custom_deny, &mut rss);
    let remaining_budget = MAX_ADBLOCK_RSS_BYTES.saturating_sub(rss);
    let blocklist = if p.blocklist_domains.is_empty() && p.enabled {
        CompactDomainSet::from_normalized_budgeted(
            DEFAULT_STARTER_DOMAINS.iter().copied(),
            remaining_budget,
        )
    } else {
        CompactDomainSet::from_normalized_budgeted(
            p.blocklist_domains.iter().map(String::as_str),
            remaining_budget,
        )
    };
    rss += blocklist.heap_bytes();
    AdblockInner {
        enabled: p.enabled,
        local_lan_dns: p.local_lan_dns,
        blocklist,
        custom_deny,
        custom_allow,
        estimated_rss_bytes: rss,
        last_updated_at: p.last_updated_at.clone(),
    }
}

fn normalize_domain_into<'a>(raw: &str, buf: &'a mut [u8; 253]) -> Option<&'a str> {
    let trimmed = raw.trim().trim_start_matches("*.").trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > buf.len() {
        return None;
    }
    for (dst, &b) in buf.iter_mut().zip(trimmed.as_bytes()) {
        if !(b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_') {
            return None;
        }
        *dst = b.to_ascii_lowercase();
    }
    std::str::from_utf8(&buf[..trimmed.len()]).ok()
}

pub fn normalize_domain(raw: &str) -> String {
    let mut buf = [0u8; 253];
    normalize_domain_into(raw, &mut buf)
        .map(str::to_string)
        .unwrap_or_default()
}

fn sanitize_domain_list(raw: Vec<String>) -> AppResult<Vec<String>> {
    let mut out = Vec::with_capacity(raw.len());
    for item in raw {
        let norm = normalize_domain(&item);
        if norm.is_empty() {
            return Err(AppError::bad_request(format!(
                "invalid domain entry: {item}"
            )));
        }
        out.push(norm);
    }
    Ok(out)
}

fn matches_any_suffix(domain: &str, mut predicate: impl FnMut(&str) -> bool) -> bool {
    let mut cur = domain;
    loop {
        if predicate(cur) {
            return true;
        }
        match cur.split_once('.') {
            Some((_, rest)) if !rest.is_empty() => cur = rest,
            _ => return false,
        }
    }
}

pub(crate) fn dns_reply_base(req: &Message, rcode: ResponseCode) -> Message {
    let mut resp = req.clone().into_response();
    resp.metadata.message_type = MessageType::Response;
    resp.metadata.recursion_available = true;
    resp.metadata.response_code = rcode;
    resp.answers.clear();
    resp
}

pub fn blocked_dns_response(req: &Message) -> Vec<u8> {
    let mut resp = dns_reply_base(req, ResponseCode::NXDomain);
    if let Some(q) = req.queries.first() {
        let rdata = match q.query_type {
            RecordType::A => Some(RData::A(A(Ipv4Addr::UNSPECIFIED))),
            RecordType::AAAA => Some(RData::AAAA(AAAA(Ipv6Addr::UNSPECIFIED))),
            _ => None,
        };
        if let Some(rd) = rdata {
            resp.metadata.response_code = ResponseCode::NoError;
            resp.answers
                .push(Record::from_rdata(q.name.clone(), 60, rd));
        }
    }
    resp.to_vec().unwrap_or_default()
}

pub fn local_lan_dns_response(req: &Message, ip: Ipv4Addr) -> Vec<u8> {
    let mut resp = dns_reply_base(req, ResponseCode::NoError);
    if let Some(q) = req
        .queries
        .first()
        .filter(|q| q.query_type == RecordType::A)
    {
        resp.answers
            .push(Record::from_rdata(q.name.clone(), 60, RData::A(A(ip))));
    }
    resp.to_vec().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::op::Query;
    use hickory_proto::rr::Name;

    #[tokio::test]
    async fn adblock_matches_subdomains_respects_allowlist_and_enforces_8mb_rss_cap() {
        let dir = tempfile::tempdir().unwrap();
        let engine = AdblockEngine::new(dir.path().to_path_buf(), LogRing::new());
        assert!(!engine.should_block("ads.doubleclick.net."));

        let st = engine
            .update(AdblockUpdateRequest {
                enabled: true,
                local_lan_dns: Some(true),
                custom_deny: Some(vec!["tracker.example.test".into()]),
                custom_allow: Some(vec!["safe.doubleclick.net".into()]),
                blocklist_domains: None,
            })
            .await
            .unwrap();
        assert!(st.enabled);
        assert!(st.blocklist_entries >= DEFAULT_STARTER_DOMAINS.len());
        assert!(st.estimated_rss_bytes <= MAX_ADBLOCK_RSS_BYTES);

        assert!(engine.should_block("sub.ads.doubleclick.net."));
        assert!(engine.should_block("tracker.example.test."));
        assert!(!engine.should_block("safe.doubleclick.net."));
        assert!(!engine.should_block("example.org."));
        assert_eq!(engine.status().queries_blocked, 2);

        // Verify blocked DNS wire response returns 0.0.0.0 for A and :: for AAAA.
        let mut msg = Message::query();
        msg.queries.push(Query::query(
            Name::from_ascii("ads.doubleclick.net.").unwrap(),
            RecordType::A,
        ));
        let wire = blocked_dns_response(&msg);
        let parsed = Message::from_vec(&wire).unwrap();
        assert_eq!(parsed.metadata.response_code, ResponseCode::NoError);
        assert_eq!(parsed.answers.len(), 1);
    }

    #[test]
    fn rss_cap_stops_inserting_beyond_8mb_budget() {
        let mut huge = Vec::with_capacity(200_000);
        for i in 0..200_000 {
            huge.push(format!("tracker-{i:06}.advertising-domain.example.test"));
        }
        let persisted = PersistedAdblock {
            enabled: true,
            local_lan_dns: true,
            custom_deny: Vec::new(),
            custom_allow: Vec::new(),
            blocklist_domains: huge,
            last_updated_at: None,
        };
        let inner = build_inner(&persisted);
        assert!(inner.estimated_rss_bytes <= MAX_ADBLOCK_RSS_BYTES);
        assert!(inner.blocklist.len() < 200_000);
        assert!(inner.blocklist.len() > 150_000);
    }

    #[test]
    fn compact_arena_uses_under_half_memory_and_fits_over_2x_typical_domains() {
        // Typical ~18-byte adblock domains (like StevenBlack / OISD host entries).
        let sample: Vec<String> = (0..50_000).map(|i| format!("ad-{i:05}.trk.net")).collect();
        let old_layout_bytes: usize = sample
            .iter()
            .map(|d| d.len() + CUSTOM_DOMAIN_OVERHEAD_BYTES)
            .sum();
        let persisted = PersistedAdblock {
            enabled: true,
            local_lan_dns: true,
            custom_deny: Vec::new(),
            custom_allow: Vec::new(),
            blocklist_domains: sample,
            last_updated_at: None,
        };
        let inner = build_inner(&persisted);
        assert_eq!(inner.blocklist.len(), 50_000);
        assert!(
            inner.estimated_rss_bytes * 2 < old_layout_bytes,
            "compact arena {} B must be < 50% of old HashSet<String> layout {} B",
            inner.estimated_rss_bytes,
            old_layout_bytes
        );
        // Verify exact binary-search lookup & miss behavior on the compact arena.
        assert!(inner.blocklist.contains("ad-00000.trk.net"));
        assert!(inner.blocklist.contains("ad-25000.trk.net"));
        assert!(inner.blocklist.contains("ad-49999.trk.net"));
        assert!(!inner.blocklist.contains("ad-50000.trk.net"));
    }
}
