use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hickory_proto::op::{Message, MessageType, Query, ResponseCode};
use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record, RecordType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use crate::config::AgentConfig;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{AdblockUpdateRequest, DohProvider};

use super::DohProxy;

fn build_query(name: &str, tx_id: u16) -> Vec<u8> {
    let mut msg = Message::query();
    msg.metadata.id = tx_id;
    msg.queries
        .push(Query::query(Name::from_ascii(name).unwrap(), RecordType::A));
    msg.to_vec().unwrap()
}

fn build_dns_resp(req_wire: &[u8], ip: Option<Ipv4Addr>) -> Vec<u8> {
    let req = Message::from_vec(req_wire).unwrap();
    let mut resp = req.clone().into_response();
    resp.metadata.message_type = MessageType::Response;
    resp.metadata.response_code = if ip.is_some() {
        ResponseCode::NoError
    } else {
        ResponseCode::NXDomain
    };
    if let Some(ip) = ip {
        let q = req.queries.first().unwrap();
        resp.answers
            .push(Record::from_rdata(q.name.clone(), 120, RData::A(A(ip))));
    }
    resp.to_vec().unwrap()
}

fn new_test_proxy(dir: &std::path::Path, cfg: Arc<RwLock<AgentConfig>>) -> DohProxy {
    DohProxy::new(
        BinRunner::new(dir.join("bin")),
        cfg,
        dir.to_path_buf(),
        "127.0.0.1:0".parse().unwrap(),
        LogRing::new(),
    )
}

async fn spawn_mock_doh_server(
    hits: Arc<AtomicUsize>,
    delay_ms: u64,
    nxdomain: bool,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let raw = &buf[..n];
                let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                    return;
                };
                let body = &raw[split + 4..];
                hits.fetch_add(1, Ordering::SeqCst);
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                let dns_resp =
                    build_dns_resp(body, (!nxdomain).then_some(Ipv4Addr::new(93, 184, 216, 34)));
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/dns-message\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    dns_resp.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&dns_resp).await;
            });
        }
    });
    (format!("http://{addr}/dns-query"), handle)
}

#[tokio::test]
async fn single_flight_coalescing_negative_cache_lan_dns_and_adblock_work() {
    let dir = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let (url, srv) = spawn_mock_doh_server(Arc::clone(&hits), 80, false).await;

    let cfg = Arc::new(RwLock::new(AgentConfig {
        doh_provider: DohProvider::Custom,
        doh_custom_url: Some(url),
        ..Default::default()
    }));
    let proxy = new_test_proxy(dir.path(), Arc::clone(&cfg));

    // 1. Local .lan resolution hits 0 upstream requests.
    let lan_reply = proxy
        .handle_dns_wire(&build_query("router.lan.", 0x1111))
        .await
        .unwrap();
    let lan_msg = Message::from_vec(&lan_reply).unwrap();
    assert_eq!(lan_msg.metadata.id, 0x1111);
    assert_eq!(lan_msg.answers.len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // 2. Opt-in adblock blocks before upstream, and captive bypass disables blocking.
    proxy
        .adblock()
        .update(AdblockUpdateRequest {
            enabled: true,
            local_lan_dns: Some(true),
            custom_deny: Some(vec!["ads.blocked.test".into()]),
            custom_allow: None,
            blocklist_domains: None,
        })
        .await
        .unwrap();
    let blk_reply = proxy
        .handle_dns_wire(&build_query("ads.blocked.test.", 0x2222))
        .await
        .unwrap();
    let blk_msg = Message::from_vec(&blk_reply).unwrap();
    assert_eq!(blk_msg.metadata.id, 0x2222);
    assert_eq!(proxy.adblock().status().queries_blocked, 1);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // 3. Single-flight coalescing: 5 concurrent identical queries trigger ONLY 1 upstream request!
    let mut futs = Vec::new();
    for i in 0..5u16 {
        let p = proxy.clone();
        futs.push(tokio::spawn(async move {
            p.handle_dns_wire(&build_query("coalesce.example.com.", 0x3000 + i))
                .await
                .unwrap()
        }));
    }
    for (i, f) in futs.into_iter().enumerate() {
        let wire = f.await.unwrap();
        let parsed = Message::from_vec(&wire).unwrap();
        assert_eq!(parsed.metadata.id, 0x3000 + i as u16);
        assert_eq!(parsed.metadata.response_code, ResponseCode::NoError);
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "concurrent identical queries must coalesce into 1 upstream request"
    );
    srv.abort();

    // 4. Negative (NXDOMAIN) caching avoids repeat upstream hits.
    let neg_hits = Arc::new(AtomicUsize::new(0));
    let (neg_url, neg_srv) = spawn_mock_doh_server(Arc::clone(&neg_hits), 0, true).await;
    cfg.write().await.doh_custom_url = Some(neg_url);
    let r1 = proxy
        .handle_dns_wire(&build_query("nonexistent.example.com.", 0x4001))
        .await
        .unwrap();
    let r2 = proxy
        .handle_dns_wire(&build_query("nonexistent.example.com.", 0x4002))
        .await
        .unwrap();
    assert_eq!(
        Message::from_vec(&r1).unwrap().metadata.response_code,
        ResponseCode::NXDomain
    );
    assert_eq!(
        Message::from_vec(&r2).unwrap().metadata.response_code,
        ResponseCode::NXDomain
    );
    assert_eq!(neg_hits.load(Ordering::SeqCst), 1);
    neg_srv.abort();

    // 5. Stopping DoH listeners clears and shrinks the DNS cache.
    assert!(!proxy.cache.lock().await.is_empty());
    proxy.start_listeners().await.unwrap();
    proxy.stop_listeners().await;
    let cache = proxy.cache.lock().await;
    assert!(cache.is_empty());
    assert_eq!(cache.wire_bytes(), 0);
    assert_eq!(cache.map_capacity(), 0);
}

#[tokio::test]
async fn upstream_url_rejects_unconfigured_nextdns_and_custom_providers() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(RwLock::new(AgentConfig {
        doh_provider: DohProvider::Nextdns,
        doh_nextdns_id: None,
        doh_custom_url: None,
        ..Default::default()
    }));
    let proxy = new_test_proxy(dir.path(), Arc::clone(&cfg));
    assert_eq!(proxy.upstream_url().await, None);
    cfg.write().await.doh_nextdns_id = Some("abc123".into());
    assert_eq!(
        proxy.upstream_url().await.as_deref(),
        Some("https://dns.nextdns.io/abc123")
    );
    cfg.write().await.doh_provider = DohProvider::Custom;
    assert_eq!(proxy.upstream_url().await, None);
}

#[tokio::test]
async fn status_bootstrap_ips_match_active_provider_and_custom_url() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(RwLock::new(AgentConfig::default()));
    let proxy = new_test_proxy(dir.path(), Arc::clone(&cfg));
    assert_eq!(
        proxy.get_status().await.unwrap().bootstrap_ips,
        vec!["1.1.1.1", "1.0.0.1"]
    );
    cfg.write().await.doh_provider = DohProvider::Quad9;
    assert_eq!(
        proxy.get_status().await.unwrap().bootstrap_ips,
        vec!["9.9.9.9", "149.112.112.112"]
    );
    cfg.write().await.doh_provider = DohProvider::Nextdns;
    assert_eq!(
        proxy.get_status().await.unwrap().bootstrap_ips,
        vec!["45.90.28.0", "45.90.30.0"]
    );
    {
        let mut c = cfg.write().await;
        c.doh_provider = DohProvider::Custom;
        c.doh_custom_url = Some("https://dns.example.test/dns-query".into());
    }
    assert!(proxy.get_status().await.unwrap().bootstrap_ips.is_empty());
    cfg.write().await.doh_custom_url = Some("https://8.8.8.8/dns-query".into());
    assert_eq!(
        proxy.get_status().await.unwrap().bootstrap_ips,
        vec!["8.8.8.8"]
    );
}
