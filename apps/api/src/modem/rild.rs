use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use linklan_modem::denylist::is_at_denylisted;
use linklan_modem::parser::parse_cme_error;

pub const MAX_AT_FRAME_LEN: usize = 8192;
const MAX_RESPONSE_BYTES: usize = 65_536;
const MAX_QUEUE_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PriorityLane {
    Slow = 0,
    Fast = 1,
    User = 2,
    Esim = 3,
}

#[derive(Debug, Clone)]
pub struct RildReply {
    pub raw: String,
    pub ok: bool,
    pub cme_error: Option<i32>,
}

#[derive(Debug, Default)]
struct RildMetrics {
    connected: AtomicBool,
    esim_locked: AtomicBool,
    errors: Mutex<BTreeMap<String, u64>>,
}

impl RildMetrics {
    fn new() -> Self {
        let mut map = BTreeMap::new();
        for k in ["timeout", "desync_reconnect", "cme_100"] {
            map.insert(k.to_string(), 0);
        }
        Self {
            connected: AtomicBool::new(false),
            esim_locked: AtomicBool::new(false),
            errors: Mutex::new(map),
        }
    }

    fn inc(&self, key: &str) {
        if let Ok(mut g) = self.errors.lock() {
            *g.entry(key.to_string()).or_insert(0) += 1;
        }
    }
}

struct PendingAt {
    cmd: String,
    timeout: Duration,
    resp_tx: oneshot::Sender<AppResult<RildReply>>,
}

enum ActorMsg {
    Command { lane: PriorityLane, req: PendingAt },
    AcquireEsimLock { ack: oneshot::Sender<()> },
    ReleaseEsimLock,
}

pub struct EsimLockGuard {
    tx: mpsc::UnboundedSender<ActorMsg>,
    metrics: Arc<RildMetrics>,
    _permit: tokio::sync::OwnedMutexGuard<()>,
}

impl Drop for EsimLockGuard {
    fn drop(&mut self) {
        self.metrics.esim_locked.store(false, Ordering::Release);
        let _ = self.tx.send(ActorMsg::ReleaseEsimLock);
    }
}

#[derive(Clone)]
pub struct RildClient {
    tx: mpsc::UnboundedSender<ActorMsg>,
    esim_mutex: Arc<AsyncMutex<()>>,
    metrics: Arc<RildMetrics>,
}

impl RildClient {
    pub fn spawn(socket_path: PathBuf, logs: LogRing) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let metrics = Arc::new(RildMetrics::new());
        tokio::spawn(run_rild_actor(socket_path, rx, Arc::clone(&metrics), logs));
        Self {
            tx,
            esim_mutex: Arc::new(AsyncMutex::new(())),
            metrics,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.metrics.connected.load(Ordering::Acquire)
    }

    pub fn is_esim_locked(&self) -> bool {
        self.metrics.esim_locked.load(Ordering::Acquire)
    }

    pub fn error_counts(&self) -> BTreeMap<String, u64> {
        self.metrics
            .errors
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub async fn acquire_esim_lock(&self) -> AppResult<EsimLockGuard> {
        let permit = Arc::clone(&self.esim_mutex).lock_owned().await;
        self.metrics.esim_locked.store(true, Ordering::Release);
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .tx
            .send(ActorMsg::AcquireEsimLock { ack: ack_tx })
            .is_err()
        {
            self.metrics.esim_locked.store(false, Ordering::Release);
            return Err(AppError::internal("rild actor unavailable"));
        }
        if ack_rx.await.is_err() {
            self.metrics.esim_locked.store(false, Ordering::Release);
            return Err(AppError::internal("rild actor closed during lock"));
        }
        Ok(EsimLockGuard {
            tx: self.tx.clone(),
            metrics: Arc::clone(&self.metrics),
            _permit: permit,
        })
    }

    pub async fn send(
        &self,
        lane: PriorityLane,
        cmd: &str,
        timeout: Duration,
    ) -> AppResult<RildReply> {
        let trimmed = cmd.trim_end_matches(['\r', '\n']).trim();
        if trimmed.is_empty() || trimmed.len() + 1 > MAX_AT_FRAME_LEN {
            return Err(AppError::bad_request(format!(
                "AT command length out of bounds (1..={MAX_AT_FRAME_LEN})"
            )));
        }
        if is_at_denylisted(trimmed) {
            return Err(AppError::forbidden(
                "blocked_by_denylist: AT command prohibited on LA7-5G",
            ));
        }
        let (resp_tx, resp_rx) = oneshot::channel();
        self.tx
            .send(ActorMsg::Command {
                lane,
                req: PendingAt {
                    cmd: trimmed.to_string(),
                    timeout,
                    resp_tx,
                },
            })
            .map_err(|_| AppError::internal("rild actor unavailable"))?;
        resp_rx
            .await
            .map_err(|_| AppError::internal("rild actor dropped request"))?
    }
}

#[derive(Default)]
struct LaneQueues {
    esim: VecDeque<PendingAt>,
    user: VecDeque<PendingAt>,
    fast: VecDeque<PendingAt>,
    slow: VecDeque<PendingAt>,
}

impl LaneQueues {
    fn push(&mut self, lane: PriorityLane, req: PendingAt) {
        if self.esim.len() + self.user.len() + self.fast.len() + self.slow.len() >= MAX_QUEUE_LEN {
            let _ = req
                .resp_tx
                .send(Err(AppError::RateLimited("rild queue full".into())));
            return;
        }
        let q = match lane {
            PriorityLane::Esim => &mut self.esim,
            PriorityLane::User => &mut self.user,
            PriorityLane::Fast => &mut self.fast,
            PriorityLane::Slow => &mut self.slow,
        };
        if matches!(lane, PriorityLane::Fast | PriorityLane::Slow)
            && q.iter().any(|p| p.cmd == req.cmd)
        {
            let _ = req.resp_tx.send(Err(AppError::RateLimited(
                "duplicate poll coalesced".into(),
            )));
            return;
        }
        q.push_back(req);
    }

    fn pop_next(&mut self, esim_locked: bool) -> Option<PendingAt> {
        self.esim.pop_front().or_else(|| {
            if esim_locked {
                None
            } else {
                self.user
                    .pop_front()
                    .or_else(|| self.fast.pop_front())
                    .or_else(|| self.slow.pop_front())
            }
        })
    }
}

async fn run_rild_actor(
    socket_path: PathBuf,
    mut rx: mpsc::UnboundedReceiver<ActorMsg>,
    metrics: Arc<RildMetrics>,
    logs: LogRing,
) {
    let mut queues = LaneQueues::default();
    let mut esim_locked = false;
    let mut stream: Option<UnixStream> = None;

    while let Some(msg) = rx.recv().await {
        handle_actor_msg(msg, &mut queues, &mut esim_locked);
        while let Ok(extra) = rx.try_recv() {
            handle_actor_msg(extra, &mut queues, &mut esim_locked);
        }
        while let Some(req) = queues.pop_next(esim_locked) {
            while let Ok(extra) = rx.try_recv() {
                handle_actor_msg(extra, &mut queues, &mut esim_locked);
            }
            let res = if is_at_denylisted(&req.cmd) {
                Err(AppError::forbidden("blocked_by_denylist"))
            } else {
                execute_single_flight(
                    &socket_path,
                    &mut stream,
                    &req.cmd,
                    req.timeout,
                    &metrics,
                    &logs,
                )
                .await
            };
            let _ = req.resp_tx.send(res);
        }
    }
}

fn handle_actor_msg(msg: ActorMsg, queues: &mut LaneQueues, esim_locked: &mut bool) {
    match msg {
        ActorMsg::Command { lane, req } => queues.push(lane, req),
        ActorMsg::AcquireEsimLock { ack } => {
            *esim_locked = true;
            let _ = ack.send(());
        }
        ActorMsg::ReleaseEsimLock => *esim_locked = false,
    }
}

fn drop_stream(stream: &mut Option<UnixStream>, metrics: &RildMetrics, count_desync: bool) {
    *stream = None;
    metrics.connected.store(false, Ordering::Release);
    if count_desync {
        metrics.inc("desync_reconnect");
    }
}

async fn execute_single_flight(
    socket_path: &Path,
    stream: &mut Option<UnixStream>,
    cmd: &str,
    timeout: Duration,
    metrics: &RildMetrics,
    logs: &LogRing,
) -> AppResult<RildReply> {
    if let Some(existing) = stream.as_mut() {
        let mut probe = [0u8; 64];
        match existing.try_read(&mut probe) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Ok(0) => drop_stream(stream, metrics, false),
            _ => {
                drop_stream(stream, metrics, true);
                logs.push("WARN", "modem::rild", "dropped desynced idle rild stream");
            }
        }
    }
    if stream.is_none() {
        match UnixStream::connect(socket_path).await {
            Ok(s) => {
                *stream = Some(s);
                metrics.connected.store(true, Ordering::Release);
            }
            Err(e) => {
                metrics.connected.store(false, Ordering::Release);
                return Err(AppError::internal(format!(
                    "rild socket {} unavailable: {e}",
                    socket_path.display()
                )));
            }
        }
    }

    let frame = encode_rild_frame(cmd)?;
    let sock = stream.as_mut().expect("stream connected");
    if let Err(e) = sock.write_all(&frame).await {
        drop_stream(stream, metrics, true);
        return Err(AppError::internal(format!("rild write failed: {e}")));
    }
    if let Err(e) = sock.flush().await {
        drop_stream(stream, metrics, true);
        return Err(AppError::internal(format!("rild flush failed: {e}")));
    }

    match read_at_response(sock, timeout).await {
        Ok(raw) => {
            let cme_error = parse_cme_error(&raw);
            if cme_error == Some(100) {
                metrics.inc("cme_100");
            }
            let ok = cme_error.is_none()
                && !raw
                    .lines()
                    .rev()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .is_some_and(|l| l.eq_ignore_ascii_case("ERROR"));
            Ok(RildReply { raw, ok, cme_error })
        }
        Err(ReadErr::Timeout) => {
            drop_stream(stream, metrics, true);
            metrics.inc("timeout");
            logs.push("WARN", "modem::rild", &format!("rild timeout on {cmd}"));
            Err(AppError::internal(format!("rild timeout on {cmd}")))
        }
        Err(ReadErr::Desync(msg)) => {
            drop_stream(stream, metrics, true);
            logs.push("WARN", "modem::rild", &format!("rild desync: {msg}"));
            Err(AppError::internal(format!("rild desync: {msg}")))
        }
    }
}

pub fn encode_rild_frame(cmd: &str) -> AppResult<Vec<u8>> {
    let mut payload = cmd.trim_end_matches(['\r', '\n']).as_bytes().to_vec();
    payload.push(b'\r');
    if payload.is_empty() || payload.len() > MAX_AT_FRAME_LEN {
        return Err(AppError::bad_request(format!(
            "AT frame length {} out of bounds",
            payload.len()
        )));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

enum ReadErr {
    Timeout,
    Desync(String),
}

async fn read_at_response(stream: &mut UnixStream, timeout: Duration) -> Result<String, ReadErr> {
    let mut acc = Vec::with_capacity(512);
    let mut buf = [0u8; 1024];
    tokio::time::timeout(timeout, async {
        loop {
            let n = stream
                .read(&mut buf)
                .await
                .map_err(|e| ReadErr::Desync(e.to_string()))?;
            if n == 0 {
                return Err(ReadErr::Desync("unexpected EOF".into()));
            }
            if buf[..n].contains(&0) {
                return Err(ReadErr::Desync("NUL byte in AT stream".into()));
            }
            acc.extend_from_slice(&buf[..n]);
            if acc.len() > MAX_RESPONSE_BYTES {
                return Err(ReadErr::Desync("AT response exceeded 64KB".into()));
            }
            let text = match std::str::from_utf8(&acc) {
                Ok(t) => t,
                Err(e) if e.error_len().is_none() => continue,
                Err(_) => return Err(ReadErr::Desync("non-UTF8 bytes".into())),
            };
            if is_at_response_complete(text) {
                return Ok(text.to_string());
            }
        }
    })
    .await
    .map_err(|_| ReadErr::Timeout)?
}

fn is_at_response_complete(text: &str) -> bool {
    if !text.ends_with("\r\n") {
        return false;
    }
    let last = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    last.eq_ignore_ascii_case("OK")
        || last.eq_ignore_ascii_case("ERROR")
        || last.to_ascii_uppercase().starts_with("+CME ERROR:")
        || last.to_ascii_uppercase().starts_with("+CMS ERROR:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    async fn read_req(s: &mut UnixStream) -> String {
        let mut hdr = [0u8; 4];
        s.read_exact(&mut hdr).await.unwrap();
        let mut body = vec![0u8; u32::from_be_bytes(hdr) as usize];
        s.read_exact(&mut body).await.unwrap();
        String::from_utf8_lossy(&body).trim().to_string()
    }

    #[tokio::test]
    async fn handles_missing_socket_denylist_and_desync_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("rild.sock");
        let client = RildClient::spawn(sock.clone(), LogRing::new());
        assert!(client
            .send(PriorityLane::User, "AT", Duration::from_millis(200))
            .await
            .is_err());
        assert!(!client.is_connected());
        assert!(matches!(
            client
                .send(
                    PriorityLane::User,
                    "AT+EGMR=1,7,\"0\"",
                    Duration::from_millis(200)
                )
                .await,
            Err(AppError::Forbidden(_))
        ));

        let listener = UnixListener::bind(&sock).unwrap();
        let srv = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let _ = read_req(&mut s1).await;
            s1.write_all(b"\x00DESYNC").await.unwrap();
            drop(s1);
            let (mut s2, _) = listener.accept().await.unwrap();
            let _ = read_req(&mut s2).await;
            s2.write_all(b"\r\n+CME ERROR: 100\r\n").await.unwrap();
            let _ = read_req(&mut s2).await;
            s2.write_all(b"\r\nOK\r\n").await.unwrap();
        });

        assert!(client
            .send(PriorityLane::User, "AT", Duration::from_millis(200))
            .await
            .is_err());
        let cme = client
            .send(
                PriorityLane::User,
                "AT+INVALID?",
                Duration::from_millis(200),
            )
            .await
            .unwrap();
        assert_eq!(cme.cme_error, Some(100));
        assert!(
            client
                .send(PriorityLane::User, "AT", Duration::from_millis(200))
                .await
                .unwrap()
                .ok
        );
        assert_eq!(client.error_counts().get("desync_reconnect"), Some(&1));
        assert_eq!(client.error_counts().get("cme_100"), Some(&1));
        srv.await.unwrap();
    }

    #[tokio::test]
    async fn esim_lock_holds_off_other_lanes() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("rild-lock.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let order = Arc::new(Mutex::new(Vec::new()));
        let order_srv = Arc::clone(&order);
        let srv = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            for _ in 0..2 {
                let cmd = read_req(&mut s).await;
                order_srv.lock().unwrap().push(cmd);
                s.write_all(b"\r\nOK\r\n").await.unwrap();
            }
        });

        let client = RildClient::spawn(sock, LogRing::new());
        let guard = client.acquire_esim_lock().await.unwrap();
        let c_user = client.clone();
        let user_task = tokio::spawn(async move {
            c_user
                .send(PriorityLane::User, "AT+USER", Duration::from_secs(1))
                .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        client
            .send(PriorityLane::Esim, "AT+ESIM", Duration::from_secs(1))
            .await
            .unwrap();
        drop(guard);
        user_task.await.unwrap().unwrap();
        srv.await.unwrap();
        assert_eq!(
            *order.lock().unwrap(),
            vec!["AT+ESIM".to_string(), "AT+USER".to_string()]
        );
    }

    #[tokio::test]
    async fn handles_split_multibyte_utf8_at_response() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("rild-utf8.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let srv = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let _ = read_req(&mut s).await;
            // Split the 2-byte UTF-8 'é' (0xC3, 0xA9) across two writes.
            s.write_all(b"\r\n+CUSD: 0,\"Caf\xC3").await.unwrap();
            tokio::time::sleep(Duration::from_millis(15)).await;
            s.write_all(b"\xA9\",15\r\nOK\r\n").await.unwrap();
        });
        let client = RildClient::spawn(sock, LogRing::new());
        let reply = client
            .send(PriorityLane::User, "AT+CUSD", Duration::from_secs(2))
            .await
            .unwrap();
        assert!(reply.ok);
        assert!(reply.raw.contains("Café"));
        srv.await.unwrap();
    }
}
