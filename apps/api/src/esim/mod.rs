pub mod apdu;
pub mod auto_sim;
#[cfg(test)]
mod concurrency_tests;
pub mod direct;
pub mod euicc_info;
pub mod metadata;
pub mod notifications;
pub mod phone_proxy;
pub mod sgp22;
#[cfg(test)]
mod sgp22_flow_tests;
#[cfg(test)]
mod sgp22_test_harness;
#[cfg(test)]
mod sgp22_tests;
pub mod smdp;

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use linklan_modem::ber::{encode_iccid_bcd, encode_tlv, RawNotification};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use self::apdu::EuiccApdu;
use self::direct::{
    cancelled_download_resp, emit_esim_progress, get_euicc_apdu, query_profiles_on_channel,
    run_direct_download_impl, send_isdr_tlv,
};
use self::notifications::flush_with_apdu_impl;
use self::sgp22::{check_es10c_result, iccid_eq, Slot1RoutingGuard, ATCI_SIM_PROP};
use self::smdp::parse_activation_code;
use crate::cache::TtlCache;
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::modem::{read_active_sim_slot, RildClient};
use crate::redact::{LogRedactor, LogRing};
use crate::services::push_bounded;
use crate::shim_exec::BinRunner;
use crate::types::{
    EsimActionResponse, EsimDownloadAcceptedResponse, EsimDownloadCancelResponse,
    EsimDownloadPhase, EsimDownloadRequest, EsimNotification, EsimNotificationFlushResponse,
    EsimNotificationsResponse, EsimProfile, EsimProfileState, EuiccInfo,
};

pub struct EsimConfig {
    pub data_dir: PathBuf,
    pub ca_der: Option<PathBuf>,
    pub smdp_url: Option<String>,
}

pub(crate) const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Debug, Default)]
pub(crate) struct DownloadLockState {
    pub active_key: Option<String>,
    pub active_mode: Option<&'static str>,
    pub session_counter: u64,
    pub phone_proxy_ch: Option<u8>,
    pub proxy_tx_bytes: Option<Vec<u8>>,
    pub proxy_restore_slot: Option<String>,
    pub idempotency_cache: VecDeque<(String, EsimDownloadAcceptedResponse)>,
    pub delete_idempotency_cache: VecDeque<(String, String, EsimActionResponse)>,
}

impl DownloadLockState {
    pub(crate) fn is_busy(&self) -> bool {
        self.active_key.is_some() || self.active_mode.is_some() || self.phone_proxy_ch.is_some()
    }
}

const EUICC_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
struct HardwareCacheState {
    epoch: u64,
    eid: Option<(u8, String)>,
    bf2d_taglist_unsupported: bool,
}

struct RefreshFlagGuard(Arc<AtomicBool>);
impl Drop for RefreshFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
struct EuiccSnapshotLoader {
    apdu: EuiccApdu,
    runner: BinRunner,
    lock: Arc<AsyncMutex<DownloadLockState>>,
    isdr_apdu_lock: Arc<AsyncMutex<()>>,
    snapshot_cache: Arc<TtlCache<(EuiccInfo, Vec<RawNotification>)>>,
    hw_cache: Arc<StdMutex<HardwareCacheState>>,
    refresh_in_flight: Arc<AtomicBool>,
    flush_notify: Arc<Notify>,
    flush_pending: Arc<AtomicBool>,
}

pub(crate) async fn check_isdr_access(
    lock: &AsyncMutex<DownloadLockState>,
    require_idle: bool,
) -> AppResult<bool> {
    let st = lock.lock().await;
    if require_idle {
        if st.is_busy() {
            return Err(AppError::conflict(
                "eUICC ISD-R busy with active eSIM operation",
            ));
        }
        return Ok(false);
    }
    if st.phone_proxy_ch.is_some()
        || matches!(st.active_mode, Some("PhoneProxy" | "PhoneProxyLoading"))
    {
        return Err(AppError::conflict(
            "eUICC ISD-R busy with active phone-proxy session",
        ));
    }
    Ok(st.active_key.is_some())
}

fn read_hw_state(hw_cache: &StdMutex<HardwareCacheState>, slot: u8) -> (u64, Option<String>, bool) {
    let guard = hw_cache.lock().unwrap_or_else(|e| e.into_inner());
    let eid = guard
        .eid
        .as_ref()
        .filter(|(s, e)| *s == slot && !e.is_empty())
        .map(|(_, e)| e.clone());
    (guard.epoch, eid, guard.bf2d_taglist_unsupported)
}

fn record_hw_state(
    hw_cache: &StdMutex<HardwareCacheState>,
    start_epoch: u64,
    slot: u8,
    eid: &str,
    mark_taglist_unsupported: bool,
) {
    let mut guard = hw_cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.epoch != start_epoch {
        return;
    }
    if !eid.is_empty() {
        guard.eid = Some((slot, eid.to_string()));
    }
    if mark_taglist_unsupported {
        guard.bf2d_taglist_unsupported = true;
    }
}

impl EuiccSnapshotLoader {
    async fn fetch_and_cache_eid(
        &self,
        require_idle: bool,
    ) -> AppResult<(EuiccInfo, Vec<RawNotification>)> {
        let _isdr_guard = self.isdr_apdu_lock.lock().await;
        let routing_guard = Slot1RoutingGuard::acquire(&self.runner).await;
        let out = async {
            let locked_now = check_isdr_access(&self.lock, require_idle).await?;
            let slot = read_active_sim_slot(&self.runner).await;
            let (hw_epoch, known_eid, taglist_unsupported) = read_hw_state(&self.hw_cache, slot);
            let (snap, newly_unsupported) = get_euicc_apdu(
                &self.apdu,
                slot,
                locked_now,
                known_eid.as_deref(),
                taglist_unsupported,
            )
            .await?;
            record_hw_state(
                &self.hw_cache,
                hw_epoch,
                slot,
                &snap.0.eid,
                newly_unsupported,
            );
            Ok(snap)
        }
        .await;
        routing_guard.restore().await;
        out
    }

    async fn load_fresh(&self, require_idle: bool) -> AppResult<(EuiccInfo, Vec<RawNotification>)> {
        let res = self
            .snapshot_cache
            .get_or_try_load(EUICC_CACHE_TTL, || self.fetch_and_cache_eid(require_idle))
            .await;
        if let Ok(ref snap) = res {
            if !snap.1.is_empty() && !self.flush_pending.swap(true, Ordering::AcqRel) {
                self.flush_notify.notify_one();
            }
        }
        res
    }

    async fn refresh_once(&self) {
        if self.refresh_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let _flag = RefreshFlagGuard(Arc::clone(&self.refresh_in_flight));
        let _ = self.load_fresh(true).await;
    }

    fn spawn_background_refresh(&self) {
        let loader = self.clone();
        tokio::spawn(async move {
            loader.refresh_once().await;
        });
    }
}

pub struct EsimService {
    pub(crate) apdu: EuiccApdu,
    pub(crate) runner: BinRunner,
    pub(crate) data_dir: PathBuf,
    pub(crate) ca_der: Option<PathBuf>,
    pub(crate) smdp_url: Option<String>,
    pub(crate) events: Arc<EventHub>,
    pub(crate) logs: LogRing,
    pub(crate) lock: Arc<AsyncMutex<DownloadLockState>>,
    pub(crate) isdr_apdu_lock: Arc<AsyncMutex<()>>,
    pub(crate) smdp_client: AsyncMutex<Option<smdp::SmdpClient>>,
    pub(crate) notif_attempts: AsyncMutex<BTreeMap<u64, (u32, Option<String>)>>,
    pub(crate) snapshot_cache: Arc<TtlCache<(EuiccInfo, Vec<RawNotification>)>>,
    hw_cache: Arc<StdMutex<HardwareCacheState>>,
    refresh_in_flight: Arc<AtomicBool>,
    pub(crate) direct_cancel: Arc<AtomicBool>,
    pub(crate) flush_notify: Arc<Notify>,
    pub(crate) flush_pending: Arc<AtomicBool>,
    pub auto_sim: auto_sim::AutoSimEngine,
}

impl EsimService {
    pub fn new(
        rild: RildClient,
        runner: BinRunner,
        cfg: EsimConfig,
        events: Arc<EventHub>,
        logs: LogRing,
    ) -> Self {
        let meta_store = metadata::EsimMetadataStore::new(&cfg.data_dir);
        let auto_sim = auto_sim::AutoSimEngine::new(meta_store, logs.clone());
        Self {
            apdu: EuiccApdu::new(rild),
            runner,
            data_dir: cfg.data_dir,
            ca_der: cfg.ca_der,
            smdp_url: cfg.smdp_url,
            events,
            logs,
            lock: Arc::new(AsyncMutex::new(DownloadLockState::default())),
            isdr_apdu_lock: Arc::new(AsyncMutex::new(())),
            smdp_client: AsyncMutex::new(None),
            notif_attempts: AsyncMutex::new(BTreeMap::new()),
            snapshot_cache: Arc::new(TtlCache::new()),
            hw_cache: Arc::new(StdMutex::new(HardwareCacheState::default())),
            refresh_in_flight: Arc::new(AtomicBool::new(false)),
            direct_cancel: Arc::new(AtomicBool::new(false)),
            flush_notify: Arc::new(Notify::new()),
            flush_pending: Arc::new(AtomicBool::new(true)),
            auto_sim,
        }
    }

    fn snapshot_loader(&self) -> EuiccSnapshotLoader {
        EuiccSnapshotLoader {
            apdu: self.apdu.clone(),
            runner: self.runner.clone(),
            lock: Arc::clone(&self.lock),
            isdr_apdu_lock: Arc::clone(&self.isdr_apdu_lock),
            snapshot_cache: Arc::clone(&self.snapshot_cache),
            hw_cache: Arc::clone(&self.hw_cache),
            refresh_in_flight: Arc::clone(&self.refresh_in_flight),
            flush_notify: Arc::clone(&self.flush_notify),
            flush_pending: Arc::clone(&self.flush_pending),
        }
    }

    pub fn schedule_notification_flush(&self) {
        self.flush_pending.store(true, Ordering::Release);
        self.flush_notify.notify_one();
    }

    pub fn spawn_notification_worker(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        notifications::spawn_notification_worker(Arc::clone(self))
    }

    pub fn invalidate_cache(&self) {
        self.snapshot_cache.invalidate();
    }

    pub async fn reset_smdp_client(&self) {
        *self.smdp_client.lock().await = None;
    }

    pub fn invalidate_hardware_cache(&self) {
        self.invalidate_cache();
        let mut guard = self.hw_cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.epoch = guard.epoch.wrapping_add(1);
        guard.eid = None;
        guard.bf2d_taglist_unsupported = false;
    }

    pub async fn warm_cache(&self) {
        self.snapshot_loader().refresh_once().await;
    }

    pub async fn startup_sweep(&self) {
        let _ = self.apdu.sweep_stale_channels().await;
    }

    pub(crate) async fn active_slot(&self) -> u8 {
        read_active_sim_slot(&self.runner).await
    }

    async fn ensure_isdr_idle(&self) -> AppResult<()> {
        check_isdr_access(&self.lock, true).await.map(|_| ())
    }

    async fn release_download_lock(&self, key: &str, cached: Option<EsimDownloadAcceptedResponse>) {
        let mut st = self.lock.lock().await;
        if st.active_key.as_deref() == Some(key) {
            (st.active_key, st.active_mode) = (None, None);
        }
        if let Some(resp) = cached {
            push_bounded(&mut st.idempotency_cache, 16, (key.to_string(), resp));
        }
    }

    async fn release_delete_lock(
        &self,
        lock_key: &str,
        idem_key: Option<&str>,
        iccid: &str,
        cached: Option<EsimActionResponse>,
    ) {
        let mut st = self.lock.lock().await;
        if st.active_key.as_deref() == Some(lock_key) {
            (st.active_key, st.active_mode) = (None, None);
        }
        if let (Some(k), Some(resp)) = (idem_key, cached) {
            push_bounded(
                &mut st.delete_idempotency_cache,
                16,
                (k.to_string(), iccid.to_string(), resp),
            );
        }
    }

    pub(crate) async fn acquire_slot1(&self) -> Slot1Session<'_> {
        let isdr = self.isdr_apdu_lock.lock().await;
        let guard = Slot1RoutingGuard::acquire(&self.runner).await;
        Slot1Session { guard, _isdr: isdr }
    }

    pub(crate) async fn restore_slot_prop(&self, prior: Option<String>) {
        if let Some(prev) = prior {
            let _ = self.runner.setprop(ATCI_SIM_PROP, &prev).await;
        }
    }

    pub(crate) async fn clear_proxy_lock(&self) -> Option<String> {
        let mut st = self.lock.lock().await;
        st.active_key = None;
        st.active_mode = None;
        st.phone_proxy_ch = None;
        st.proxy_tx_bytes = None;
        st.proxy_restore_slot.take()
    }

    async fn load_euicc_snapshot(
        &self,
        require_idle: bool,
    ) -> AppResult<(EuiccInfo, Vec<RawNotification>)> {
        let locked = check_isdr_access(&self.lock, require_idle).await?;
        if let Some(mut snap) = self.snapshot_cache.get_fresh(EUICC_CACHE_TTL) {
            snap.0.single_flight_locked = locked;
            return Ok(snap);
        }
        if let Some(mut snap) = self.snapshot_cache.get_stale() {
            snap.0.single_flight_locked = locked;
            if !locked {
                self.snapshot_loader().spawn_background_refresh();
            }
            return Ok(snap);
        }
        let mut snap = self.snapshot_loader().load_fresh(require_idle).await?;
        snap.0.single_flight_locked = locked;
        Ok(snap)
    }

    pub async fn get_euicc(&self) -> AppResult<EuiccInfo> {
        Ok(self.load_euicc_snapshot(false).await?.0)
    }

    pub async fn enable_profile(&self, iccid: &str) -> AppResult<EsimActionResponse> {
        self.set_profile_enabled(iccid, true).await
    }

    pub async fn disable_profile(&self, iccid: &str) -> AppResult<EsimActionResponse> {
        self.set_profile_enabled(iccid, false).await
    }

    async fn set_profile_enabled(
        &self,
        iccid: &str,
        enable: bool,
    ) -> AppResult<EsimActionResponse> {
        let iccid = iccid.trim().to_string();
        let (tag, op, msg) = if enable {
            (0xBF31, "enable profile", "profile enabled")
        } else {
            (0xBF32, "disable profile", "profile disabled")
        };
        let s = self.acquire_slot1().await;
        let out = async {
            self.ensure_isdr_idle().await?;
            let mut body = encode_tlv(0xA0, &encode_tlv(0x5A, &encode_iccid_bcd(&iccid)?));
            body.extend_from_slice(&encode_tlv(0x81, &[0xFF]));
            let resp = send_isdr_tlv(&self.apdu, &encode_tlv(tag, &body)).await?;
            check_es10c_result(&resp, tag, op)?;
            self.invalidate_cache();
            Ok(EsimActionResponse {
                ok: true,
                iccid,
                refresh_required: true,
                message: msg.into(),
            })
        }
        .await;
        s.release().await;
        if out.is_ok() {
            self.schedule_notification_flush();
        }
        out
    }

    pub async fn delete_profile(
        &self,
        iccid: &str,
        idem_key: Option<&str>,
    ) -> AppResult<EsimActionResponse> {
        let iccid = iccid.trim().to_string();
        let key_opt = idem_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string);
        let lock_key = {
            let mut st = self.lock.lock().await;
            if st.is_busy() {
                return Err(AppError::conflict(
                    "eUICC ISD-R busy with active eSIM operation",
                ));
            }
            if let Some(ref k) = key_opt {
                if let Some((_, cached_iccid, resp)) = st
                    .delete_idempotency_cache
                    .iter()
                    .find(|(ck, _, _)| ck == k)
                {
                    if iccid_eq(cached_iccid, &iccid) {
                        return Ok(resp.clone());
                    }
                    return Err(AppError::conflict(
                        "Idempotency-Key already used for different profile",
                    ));
                }
            }
            let lk = key_opt.clone().unwrap_or_else(|| format!("delete:{iccid}"));
            st.active_key = Some(lk.clone());
            st.active_mode = Some("Delete");
            lk
        };

        let s = self.acquire_slot1().await;
        let res: AppResult<EsimActionResponse> = async {
            let bcd = encode_iccid_bcd(&iccid)?;
            let slot = self.active_slot().await;
            let (hw_epoch, _, taglist_unsupported) = read_hw_state(&self.hw_cache, slot);
            let mut op_final = Err(AppError::internal("unreachable"));
            {
                let _apdu_guard = self.apdu.lock().await?;
                for attempt in 0..2 {
                    let ch_guard = self.apdu.open_isdr_channel_guarded().await?;
                    let ch = ch_guard.channel();
                    let mut sent_delete = false;
                    let op_res = async {
                        let (profiles, newly_unsupported) =
                            query_profiles_on_channel(&self.apdu, ch, slot, taglist_unsupported)
                                .await?;
                        record_hw_state(&self.hw_cache, hw_epoch, slot, "", newly_unsupported);
                        if profiles.iter().any(|p| {
                            iccid_eq(&p.iccid, &iccid) && p.state == EsimProfileState::Enabled
                        }) {
                            return Err(AppError::conflict(
                                "cannot delete currently enabled eSIM profile",
                            ));
                        }
                        sent_delete = true;
                        let resp = self
                            .apdu
                            .transmit_es10x(ch, &encode_tlv(0xBF33, &encode_tlv(0x5A, &bcd)))
                            .await?;
                        check_es10c_result(&resp, 0xBF33, "delete profile")?;
                        Ok(())
                    }
                    .await;
                    ch_guard.close().await;
                    match op_res {
                        Err(e)
                            if attempt == 0
                                && !sent_delete
                                && EuiccApdu::is_wedged_channel_error(&e) =>
                        {
                            self.apdu.sweep_channels_locked().await;
                            continue;
                        }
                        other => {
                            op_final = other;
                            break;
                        }
                    }
                }
            }
            op_final?;
            self.invalidate_cache();
            Ok(EsimActionResponse {
                ok: true,
                iccid: iccid.clone(),
                refresh_required: false,
                message: "profile deleted".into(),
            })
        }
        .await;
        s.release().await;

        match res {
            Ok(resp) => {
                self.release_delete_lock(&lock_key, key_opt.as_deref(), &iccid, Some(resp.clone()))
                    .await;
                self.schedule_notification_flush();
                Ok(resp)
            }
            Err(e) => {
                self.release_delete_lock(&lock_key, key_opt.as_deref(), &iccid, None)
                    .await;
                Err(e)
            }
        }
    }

    pub async fn set_nickname(&self, iccid: &str, nickname: &str) -> AppResult<EsimProfile> {
        let (iccid, nickname) = (iccid.trim().to_string(), nickname.trim().to_string());
        let s = self.acquire_slot1().await;
        let patched = async {
            self.ensure_isdr_idle().await?;
            let mut body = encode_tlv(0x5A, &encode_iccid_bcd(&iccid)?);
            body.extend_from_slice(&encode_tlv(0x90, nickname.as_bytes()));
            let resp = send_isdr_tlv(&self.apdu, &encode_tlv(0xBF29, &body)).await?;
            check_es10c_result(&resp, 0xBF29, "set nickname")?;
            Ok::<_, AppError>(self.snapshot_cache.update_in_place(|snap| {
                let profile = snap
                    .0
                    .profiles
                    .iter_mut()
                    .find(|p| iccid_eq(&p.iccid, &iccid))?;
                profile.nickname = (!nickname.is_empty()).then_some(nickname.clone());
                Some(profile.clone())
            }))
        }
        .await;
        s.release().await;
        if let Some(updated) = patched? {
            return Ok(updated);
        }
        self.invalidate_cache();
        self.get_euicc()
            .await?
            .profiles
            .into_iter()
            .find(|p| iccid_eq(&p.iccid, &iccid))
            .ok_or_else(|| AppError::not_found("profile not found"))
    }

    pub async fn download_profile(
        &self,
        req: EsimDownloadRequest,
        idem_key: &str,
    ) -> AppResult<EsimDownloadAcceptedResponse> {
        let key = idem_key.trim().to_string();
        let ac = parse_activation_code(&req.activation_code)?;
        let session_id = {
            let mut st = self.lock.lock().await;
            if st.is_busy() {
                return Err(AppError::conflict(
                    "eSIM download or proxy operation already active",
                ));
            }
            if let Some((_, cached)) = st.idempotency_cache.iter().find(|(k, _)| k == &key) {
                return Ok(cached.clone());
            }
            st.active_key = Some(key.clone());
            st.active_mode = Some("Direct");
            self.direct_cancel.store(false, Ordering::Release);
            st.session_counter += 1;
            format!("esim-{}", st.session_counter)
        };

        let res = run_direct_download_impl(self, &self.apdu, &session_id, &req, &ac).await;
        let was_cancelled = self.direct_cancel.swap(false, Ordering::AcqRel);
        self.invalidate_cache();
        match res {
            Ok(resp) if resp.phase != EsimDownloadPhase::Cancelled => {
                self.release_download_lock(&key, Some(resp.clone())).await;
                self.schedule_notification_flush();
                if resp.phase == EsimDownloadPhase::Complete {
                    emit_esim_progress(
                        &self.events,
                        &session_id,
                        EsimDownloadPhase::Complete,
                        5,
                        "Profile installed",
                        resp.iccid_masked.clone(),
                        None,
                    );
                }
                Ok(resp)
            }
            Ok(resp) => {
                self.release_download_lock(&key, None).await;
                emit_esim_progress(
                    &self.events,
                    &session_id,
                    EsimDownloadPhase::Cancelled,
                    0,
                    "Download cancelled",
                    None,
                    None,
                );
                Ok(resp)
            }
            Err(_) if was_cancelled => {
                self.release_download_lock(&key, None).await;
                emit_esim_progress(
                    &self.events,
                    &session_id,
                    EsimDownloadPhase::Cancelled,
                    0,
                    "Download cancelled",
                    None,
                    None,
                );
                Ok(cancelled_download_resp(&session_id))
            }
            Err(err) => {
                self.release_download_lock(&key, None).await;
                emit_esim_progress(
                    &self.events,
                    &session_id,
                    EsimDownloadPhase::Error,
                    0,
                    "Download failed",
                    None,
                    Some(err.to_string()),
                );
                Err(err)
            }
        }
    }

    pub async fn cancel_direct_download(&self) -> AppResult<EsimDownloadCancelResponse> {
        let st = self.lock.lock().await;
        if st.active_mode != Some("Direct") {
            return Ok(EsimDownloadCancelResponse {
                cancelled: false,
                message: "no active direct download".into(),
            });
        }
        self.direct_cancel.store(true, Ordering::Release);
        Ok(EsimDownloadCancelResponse {
            cancelled: true,
            message: "direct download cancellation requested".into(),
        })
    }

    pub async fn list_notifications(&self) -> AppResult<EsimNotificationsResponse> {
        let (info, list) = self.load_euicc_snapshot(true).await?;
        let att = self.notif_attempts.lock().await;
        let notifications = list
            .into_iter()
            .map(|n| {
                let (attempts, last_error) = att.get(&n.seq_number).cloned().unwrap_or((0, None));
                EsimNotification {
                    seq_number: n.seq_number,
                    profile_management_operation: n.op,
                    notification_address: n.address,
                    iccid_masked: LogRedactor::mask_iccid(&n.iccid),
                    event_tag: n.event_tag,
                    pending: true,
                    attempts,
                    last_error,
                }
            })
            .collect();
        Ok(EsimNotificationsResponse {
            slot: info.slot,
            notifications,
        })
    }

    pub async fn flush_notifications(&self) -> AppResult<EsimNotificationFlushResponse> {
        let s = self.acquire_slot1().await;
        let out = async {
            self.ensure_isdr_idle().await?;
            let res = flush_with_apdu_impl(self, &self.apdu).await;
            self.invalidate_cache();
            res
        }
        .await;
        s.release().await;
        out
    }
}

pub(crate) struct Slot1Session<'a> {
    guard: Slot1RoutingGuard,
    _isdr: tokio::sync::MutexGuard<'a, ()>,
}

impl Slot1Session<'_> {
    pub(crate) async fn release(self) {
        self.guard.restore().await;
    }
}
