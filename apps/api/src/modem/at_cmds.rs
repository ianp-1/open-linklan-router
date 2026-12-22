use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OnceCell, RwLock};

use linklan_modem::denylist::is_at_denylisted;
use linklan_modem::parser::{
    decode_band_mask, encode_band_mask, encode_e5gopt, encode_erat, format_emmchlck_set,
    parse_cops_current, parse_cops_scan, parse_cusd, parse_e5gopt, parse_emmchlck,
    parse_epbseh_read,
};

use super::rf_auto::arbitrator::ArbitratorOwner;
use super::rf_auto::RfAutoEngine;
use super::rild::{PriorityLane, RildClient};
use super::{
    delete_fallback_apn, invoke_apn_bridge, invoke_sim_slot_bridge, is_user_at_denylisted,
    read_active_sim_slot, read_ipv6_dotted_by_apn, update_fallback_apn, EpbsehMasks,
    ModemTelemetrySnapshot, ATCI_SIM_PROP, SCAN_TIMEOUT, USER_TIMEOUT, USSD_TIMEOUT,
};
use crate::cache::TtlCache;
use crate::clock::{boottime_millis, now_rfc3339};
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::services::load_json_or_default;
use crate::shim_exec::BinRunner;
use crate::types::{
    ActionAcceptedResponse, AirplaneModeResponse, ApnListResponse, ApnProfile, AtCommandRequest,
    AtCommandResponse, CellLockRequest, CellLockState, MobileDataRequest, ModemBandsState,
    ModemResetDefaultsResponse, NrMode, NrModeRequest, NrModeResponse, PlmnScanResponse,
    PlmnSelectMode, PlmnSelectRequest, PlmnSelectResponse, SetModemBandsRequest, SimSlotStatus,
    UpdateApnRequest, UssdRequest, UssdResponse,
};

pub struct ModemService {
    pub(crate) rild: RildClient,
    pub(crate) runner: BinRunner,
    pub(crate) data_dir: PathBuf,
    pub(crate) logs: LogRing,
    pub(crate) snapshot: Arc<RwLock<ModemTelemetrySnapshot>>,
    pub(crate) rf_auto: Arc<RfAutoEngine>,
    pub(crate) clmutt_dir: Arc<RwLock<Option<PathBuf>>>,
    pub(crate) user_selected_sim_slot: Arc<AtomicU8>,
    telephony_sub_id: Arc<AtomicI32>,
    epbseh_cap: Arc<OnceCell<EpbsehMasks>>,
    bands_cache: Arc<TtlCache<ModemBandsState>>,
    sim_slot_cache: Arc<TtlCache<SimSlotStatus>>,
    apns_cache: Arc<TtlCache<ApnListResponse>>,
}

impl ModemService {
    pub fn new(rild_socket: PathBuf, runner: BinRunner, data_dir: PathBuf, logs: LogRing) -> Self {
        let rild = RildClient::spawn(rild_socket, logs.clone());
        let rf_auto = Arc::new(RfAutoEngine::new(
            rild.clone(),
            data_dir.clone(),
            logs.clone(),
        ));
        Self {
            rild,
            runner,
            data_dir,
            logs,
            snapshot: Arc::new(RwLock::new(ModemTelemetrySnapshot::default())),
            rf_auto,
            clmutt_dir: Arc::new(RwLock::new(None)),
            user_selected_sim_slot: Arc::new(AtomicU8::new(u8::MAX)),
            telephony_sub_id: Arc::new(AtomicI32::new(-1)),
            epbseh_cap: Arc::new(OnceCell::new()),
            bands_cache: Arc::new(TtlCache::new()),
            sim_slot_cache: Arc::new(TtlCache::new()),
            apns_cache: Arc::new(TtlCache::new()),
        }
    }

    pub fn rf_auto(&self) -> &Arc<RfAutoEngine> {
        &self.rf_auto
    }

    pub async fn set_clmutt_dir(&self, dir: PathBuf) {
        *self.clmutt_dir.write().await = Some(dir);
    }

    pub(crate) async fn set_nr_mode_cached(&self, nr_mode: NrMode, endc_deactivated: bool) {
        let mut snap = self.snapshot.write().await;
        snap.nr_mode = nr_mode;
        snap.endc_deactivated = endc_deactivated;
        snap.update_nr_restricted();
    }

    pub(crate) async fn set_endc_deactivated_cached(&self, endc_deactivated: bool) {
        let mut snap = self.snapshot.write().await;
        snap.endc_deactivated = endc_deactivated;
        snap.update_nr_restricted();
    }

    pub(crate) async fn set_ca_switch_cached(&self, enabled: bool) {
        self.snapshot.write().await.ca_switch_enabled = Some(enabled);
    }

    pub(crate) fn current_sub_id(&self) -> i32 {
        self.telephony_sub_id.load(Ordering::Acquire)
    }

    pub fn active_sub_and_slot(&self) -> (Option<u8>, i32) {
        let slot = self.snapshot.try_read().ok().map(|s| s.sim_slot);
        (slot, self.current_sub_id())
    }

    pub(crate) async fn epbseh_capabilities(&self) -> AppResult<&EpbsehMasks> {
        self.epbseh_cap
            .get_or_try_init(|| async {
                Ok(parse_epbseh_read(
                    &self
                        .send_at(PriorityLane::User, "AT+EPBSEH=?", USER_TIMEOUT)
                        .await?,
                )?)
            })
            .await
    }

    pub(crate) async fn set_epbseh_masks(
        &self,
        gsm: &str,
        umts: &str,
        lte: &str,
        nr: &str,
    ) -> AppResult<()> {
        let cmd = format!("AT+EPBSEH=\"{gsm}\",\"{umts}\",\"{lte}\",\"{nr}\"");
        self.send_at(PriorityLane::User, &cmd, USER_TIMEOUT)
            .await
            .map(|_| ())
    }

    pub(crate) async fn encode_and_set_epbseh(
        &self,
        cur: &EpbsehMasks,
        lte_bands: &[u32],
        nr_bands: &[u32],
    ) -> AppResult<()> {
        let lte_hex = encode_band_mask(lte_bands, (cur.lte_mask.len() / 8).max(2))?;
        let nr_hex = encode_band_mask(nr_bands, (cur.nr_mask.len() / 8).max(3))?;
        self.set_epbseh_masks(&cur.gsm_mask, &cur.umts_mask, &lte_hex, &nr_hex)
            .await
    }

    pub(crate) async fn capture_rf_baseline(
        &self,
    ) -> AppResult<(EpbsehMasks, EpbsehMasks, u8, bool)> {
        let cap = self.epbseh_capabilities().await?.clone();
        let cur = parse_epbseh_read(
            &self
                .send_at(PriorityLane::User, "AT+EPBSEH?", USER_TIMEOUT)
                .await?,
        )?;
        let fallback_e5gopt = encode_e5gopt(self.snapshot.read().await.nr_mode);
        let cur_e5gopt = self
            .send_at(PriorityLane::User, "AT+E5GOPT?", USER_TIMEOUT)
            .await
            .ok()
            .and_then(|r| parse_e5gopt(&r))
            .map(|(v, _)| v)
            .unwrap_or(fallback_e5gopt);
        let cur_lock = self
            .send_at(PriorityLane::User, "AT+EMMCHLCK?", USER_TIMEOUT)
            .await
            .ok()
            .and_then(|r| parse_emmchlck(&r).ok())
            .is_some_and(|st| st.locked);
        Ok((cap, cur, cur_e5gopt, cur_lock))
    }

    pub(crate) fn invalidate_bands(&self) {
        self.bands_cache.invalidate();
    }

    pub fn invalidate_sim_caches(&self) {
        self.sim_slot_cache.invalidate();
        self.apns_cache.invalidate();
        self.invalidate_bands();
    }

    pub fn rild_client(&self) -> RildClient {
        self.rild.clone()
    }

    pub(crate) async fn send_at(
        &self,
        lane: PriorityLane,
        cmd: &str,
        timeout: Duration,
    ) -> AppResult<String> {
        if is_at_denylisted(cmd) {
            return Err(AppError::forbidden(
                "blocked_by_denylist: AT command prohibited on LA7-5G",
            ));
        }
        let reply = self.rild.send(lane, cmd, timeout).await?;
        if !reply.ok {
            let code = reply.cme_error.unwrap_or(-1);
            return Err(AppError::internal(format!(
                "AT {cmd} failed (CME {code}): {}",
                reply.raw.trim()
            )));
        }
        Ok(reply.raw)
    }

    pub async fn snapshot(&self) -> ModemTelemetrySnapshot {
        let mut snap = self.snapshot.read().await.clone();
        snap.rild_connected = self.rild.is_connected();
        snap.error_counts = self.rild.error_counts();
        snap
    }

    pub async fn get_sim_slot(&self) -> AppResult<SimSlotStatus> {
        self.sim_slot_cache
            .get_or_try_load(Duration::from_secs(60), || self.get_sim_slot_uncached())
            .await
    }

    async fn get_sim_slot_uncached(&self) -> AppResult<SimSlotStatus> {
        let slot = read_active_sim_slot(&self.runner).await;
        let sim_state_csv = self.runner.getprop("gsm.sim.state").await;
        let (phys, euicc) = match parse_sim_presence_csv(&sim_state_csv) {
            Some(pair) => pair,
            None => {
                let iccid_ok = self
                    .rild
                    .send(PriorityLane::User, "AT+ICCID?", USER_TIMEOUT)
                    .await
                    .is_ok_and(|r| r.ok);
                match slot {
                    1 => (false, iccid_ok),
                    _ => (iccid_ok, false),
                }
            }
        };
        let bridge_sub = self.current_sub_id();
        let (label, sub_id) = match slot {
            0 => ("physical_sim_0".into(), bridge_sub),
            1 => ("euicc_1".into(), bridge_sub),
            _ => ("physical_sim_0".into(), -1),
        };
        self.snapshot.write().await.sim_slot = slot;
        Ok(SimSlotStatus {
            slot,
            active_slot_label: label,
            physical_sim_present: phys,
            euicc_present: euicc,
            telephony_sub_id: sub_id,
        })
    }

    pub async fn set_sim_slot(&self, slot: u8) -> AppResult<SimSlotStatus> {
        if slot > 1 {
            return Err(AppError::bad_request(format!(
                "sim slot must be 0 or 1, got {slot}"
            )));
        }
        self.runner
            .setprop(ATCI_SIM_PROP, &slot.to_string())
            .await?;
        self.user_selected_sim_slot.store(slot, Ordering::Release);
        match invoke_sim_slot_bridge(self, slot).await {
            Some(reply) => {
                if let Some(sub_id) = reply.telephony_sub_id {
                    self.telephony_sub_id.store(sub_id, Ordering::Release);
                }
            }
            None => {
                self.telephony_sub_id.store(-1, Ordering::Release);
                self.logs.push(
                    "WARN",
                    "modem",
                    &format!("ACTION_SET_SIM_SLOT bridge unavailable for slot {slot}; updated ATCI prop only"),
                );
            }
        }
        self.snapshot.write().await.sim_slot = slot;
        self.invalidate_sim_caches();
        self.get_sim_slot_uncached().await
    }

    pub async fn set_nr_mode(&self, req: NrModeRequest) -> AppResult<NrModeResponse> {
        let _permit = self
            .rf_auto
            .arbitrator()
            .try_acquire(ArbitratorOwner::Manual)?;
        let prev_e5gopt = self
            .send_at(PriorityLane::User, "AT+E5GOPT?", USER_TIMEOUT)
            .await
            .ok()
            .and_then(|r| parse_e5gopt(&r))
            .map(|(v, _)| v);
        let e5gopt = encode_e5gopt(req.nr_mode);
        let erat = encode_erat(req.nr_mode);
        let prev_mode = self.snapshot.read().await.nr_mode;
        let _ = self
            .rf_auto
            .arm_rollback("manual_set_nr_mode", None, prev_e5gopt, false);
        let needs_erat = matches!(req.nr_mode, NrMode::LteUmts | NrMode::UmtsOnly)
            || matches!(prev_mode, NrMode::LteUmts | NrMode::UmtsOnly);
        if needs_erat {
            self.send_at(PriorityLane::User, &format!("AT+ERAT={erat}"), USER_TIMEOUT)
                .await?;
        }
        self.send_at(
            PriorityLane::User,
            &format!("AT+E5GOPT={e5gopt}"),
            USER_TIMEOUT,
        )
        .await?;
        let mut snap = self.snapshot.write().await;
        snap.nr_mode = req.nr_mode;
        snap.update_nr_restricted();
        Ok(NrModeResponse {
            nr_mode: req.nr_mode,
            e5gopt_value: e5gopt,
        })
    }

    pub async fn set_airplane(&self, enabled: bool) -> AppResult<AirplaneModeResponse> {
        let cfun = if enabled { 4 } else { 1 };
        self.send_at(PriorityLane::User, &format!("AT+CFUN={cfun}"), USER_TIMEOUT)
            .await?;
        self.snapshot.write().await.airplane_mode = enabled;
        self.invalidate_bands();
        Ok(AirplaneModeResponse {
            enabled,
            cfun_value: cfun,
        })
    }

    pub async fn get_bands(&self) -> AppResult<ModemBandsState> {
        self.bands_cache
            .get_or_try_load(Duration::from_secs(15), || self.get_bands_uncached())
            .await
    }

    async fn get_bands_uncached(&self) -> AppResult<ModemBandsState> {
        let cap = self.epbseh_capabilities().await?;
        let cur = parse_epbseh_read(
            &self
                .send_at(PriorityLane::User, "AT+EPBSEH?", USER_TIMEOUT)
                .await?,
        )?;
        let cell_lock = parse_emmchlck(
            &self
                .send_at(PriorityLane::User, "AT+EMMCHLCK?", USER_TIMEOUT)
                .await?,
        )?;
        Ok(ModemBandsState {
            lte_bands: decode_band_mask(&cur.lte_mask, "B", &cap.lte_mask),
            nr_bands: decode_band_mask(&cur.nr_mask, "n", &cap.nr_mask),
            gsm_mask: cur.gsm_mask,
            umts_mask: cur.umts_mask,
            lte_mask: cur.lte_mask,
            nr_mask: cur.nr_mask,
            nr_cap_mask: cur.nr_cap_mask,
            cell_lock,
        })
    }

    pub async fn set_bands(&self, req: SetModemBandsRequest) -> AppResult<ModemBandsState> {
        if req.lte_bands.is_empty() && req.nr_bands.is_empty() {
            return Err(AppError::bad_request(
                "at least one LTE or NR band must remain enabled",
            ));
        }
        let _permit = self
            .rf_auto
            .arbitrator()
            .try_acquire(ArbitratorOwner::Manual)?;
        let cur = parse_epbseh_read(
            &self
                .send_at(PriorityLane::User, "AT+EPBSEH?", USER_TIMEOUT)
                .await?,
        )?;
        let _ = self.rf_auto.arm_rollback(
            "manual_set_bands",
            Some([
                cur.gsm_mask.clone(),
                cur.umts_mask.clone(),
                cur.lte_mask.clone(),
                cur.nr_mask.clone(),
            ]),
            None,
            false,
        );
        self.encode_and_set_epbseh(&cur, &req.lte_bands, &req.nr_bands)
            .await?;
        self.invalidate_bands();
        self.get_bands_uncached().await
    }

    pub async fn reset_bands(&self) -> AppResult<ModemBandsState> {
        let cap = self.epbseh_capabilities().await?;
        self.set_epbseh_masks(&cap.gsm_mask, &cap.umts_mask, &cap.lte_mask, &cap.nr_mask)
            .await?;
        self.invalidate_bands();
        self.get_bands_uncached().await
    }

    pub async fn reset_radio_defaults(&self) -> AppResult<ModemResetDefaultsResponse> {
        let airplane = self.set_airplane(false).await?;
        let roaming = self.snapshot.read().await.data_roaming_enabled;
        let data = self
            .set_mobile_data(MobileDataRequest {
                mobile_data_enabled: true,
                data_roaming_enabled: roaming,
            })
            .await?;
        let nr = self
            .set_nr_mode(NrModeRequest {
                nr_mode: NrMode::SaNsa,
            })
            .await?;
        let cell_lock = self.clear_cell_lock().await?;
        let bands = self.reset_bands().await?;
        Ok(ModemResetDefaultsResponse {
            ok: true,
            airplane_mode: airplane.enabled,
            mobile_data_enabled: data.mobile_data_enabled,
            nr_mode: nr.nr_mode,
            cell_lock,
            bands,
        })
    }

    pub async fn get_cell_lock(&self) -> AppResult<CellLockState> {
        Ok(parse_emmchlck(
            &self
                .send_at(PriorityLane::User, "AT+EMMCHLCK?", USER_TIMEOUT)
                .await?,
        )?)
    }

    pub async fn set_cell_lock(&self, req: CellLockRequest) -> AppResult<CellLockState> {
        let _permit = self
            .rf_auto
            .arbitrator()
            .try_acquire(ArbitratorOwner::Manual)?;
        let cmd = format_emmchlck_set(&req)?;
        let _ = self
            .rf_auto
            .arm_rollback("manual_set_cell_lock", None, None, true);
        self.send_at(PriorityLane::User, &cmd, USER_TIMEOUT).await?;
        self.invalidate_bands();
        self.get_cell_lock().await
    }

    pub async fn clear_cell_lock(&self) -> AppResult<CellLockState> {
        let _permit = self
            .rf_auto
            .arbitrator()
            .try_acquire(ArbitratorOwner::Manual)?;
        self.send_at(PriorityLane::User, "AT+EMMCHLCK=0", USER_TIMEOUT)
            .await?;
        self.rf_auto.disarm_rollback("cell_lock_cleared");
        self.invalidate_bands();
        self.get_cell_lock().await
    }

    pub async fn plmn_scan(&self) -> AppResult<PlmnScanResponse> {
        let raw = self
            .send_at(PriorityLane::User, "AT+COPS=?", SCAN_TIMEOUT)
            .await?;
        Ok(PlmnScanResponse {
            scanned_at: now_rfc3339(),
            networks: parse_cops_scan(&raw),
        })
    }

    pub async fn select_plmn(&self, req: PlmnSelectRequest) -> AppResult<PlmnSelectResponse> {
        let (cmd, selected_mcc_mnc) = match req.mode {
            PlmnSelectMode::Auto => ("AT+COPS=0".to_string(), None),
            PlmnSelectMode::Manual => {
                let mcc_mnc = req.mcc_mnc.as_deref().unwrap_or("").trim();
                if !(5..=6).contains(&mcc_mnc.len()) || !mcc_mnc.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(AppError::bad_request(
                        "manual PLMN select requires 5 or 6 digit mcc_mnc",
                    ));
                }
                let act = req.rat.as_deref().and_then(plmn_rat_to_act);
                let cmd = match act {
                    Some(a) => format!("AT+COPS=1,2,\"{mcc_mnc}\",{a}"),
                    None => format!("AT+COPS=1,2,\"{mcc_mnc}\""),
                };
                (cmd, Some(mcc_mnc.to_string()))
            }
        };
        self.send_at(PriorityLane::User, &cmd, SCAN_TIMEOUT).await?;
        let operator = self
            .rild
            .send(PriorityLane::User, "AT+COPS?", USER_TIMEOUT)
            .await
            .ok()
            .filter(|r| r.ok)
            .and_then(|r| parse_cops_current(&r.raw))
            .map(|(op, _)| op)
            .filter(|s| !s.is_empty())
            .or_else(|| selected_mcc_mnc.clone())
            .unwrap_or_default();
        if !operator.is_empty() {
            self.snapshot.write().await.carrier_name = operator.clone();
        }
        Ok(PlmnSelectResponse {
            ok: true,
            mode: req.mode,
            operator,
            mcc_mnc: selected_mcc_mnc,
        })
    }

    pub async fn send_ussd(&self, req: UssdRequest) -> AppResult<UssdResponse> {
        let code = req.code.trim();
        if code.is_empty() || code.contains(['\r', '\n', '"']) {
            return Err(AppError::bad_request("invalid USSD code"));
        }
        Ok(parse_cusd(
            &self
                .send_at(
                    PriorityLane::User,
                    &format!("AT+CUSD=1,\"{code}\",15"),
                    USSD_TIMEOUT,
                )
                .await?,
        )?)
    }

    pub async fn get_apns(&self) -> AppResult<ApnListResponse> {
        self.apns_cache
            .get_or_try_load(Duration::from_secs(30), || self.get_apns_uncached())
            .await
    }

    async fn get_apns_uncached(&self) -> AppResult<ApnListResponse> {
        let ipv6_map = read_ipv6_dotted_by_apn(self).await;
        let mut resp =
            match invoke_apn_bridge(self, "com.openlinklan.bootstub.ACTION_GET_APNS", None).await {
                Some(r) => r,
                None => ApnListResponse {
                    active_sub_id: self.current_sub_id(),
                    apns: fallback_apns(&self.data_dir),
                },
            };
        for apn in &mut resp.apns {
            if apn.mtu == Some(0) {
                apn.mtu = None;
            }
            if apn.ipv6_dotted_raw.is_none() {
                apn.ipv6_dotted_raw = ipv6_map.get(&apn.apn).cloned();
            }
        }
        Ok(resp)
    }

    pub async fn update_apn(&self, req: UpdateApnRequest) -> AppResult<ApnListResponse> {
        if req.apn.trim().is_empty() || req.name.trim().is_empty() {
            return Err(AppError::bad_request("APN name and apn must be non-empty"));
        }
        if req.auth_type.is_some_and(|a| a > 3) {
            return Err(AppError::bad_request("auth_type must be in 0..=3"));
        }
        if req.port == Some(0) {
            return Err(AppError::bad_request("port must be in 1..=65535"));
        }
        let json = serde_json::to_string(&req)?;
        let resp =
            match invoke_apn_bridge(self, "com.openlinklan.bootstub.ACTION_PUT_APN", Some(&json))
                .await
            {
                Some(r) => r,
                None => {
                    let serving_plmn = self.snapshot.read().await.serving_plmn.clone();
                    update_fallback_apn(
                        &self.data_dir,
                        req,
                        self.current_sub_id(),
                        serving_plmn.as_deref(),
                    )?
                }
            };
        self.apns_cache.set(resp.clone());
        Ok(resp)
    }

    pub async fn delete_apn(&self, id: i64) -> AppResult<ApnListResponse> {
        if id <= 0 {
            return Err(AppError::bad_request("APN id must be positive"));
        }
        let json = serde_json::json!({ "id": id }).to_string();
        let resp = match invoke_apn_bridge(
            self,
            "com.openlinklan.bootstub.ACTION_DELETE_APN",
            Some(&json),
        )
        .await
        {
            Some(r) => r,
            None => delete_fallback_apn(&self.data_dir, id, self.current_sub_id())?,
        };
        self.apns_cache.invalidate();
        self.apns_cache.set(resp.clone());
        Ok(resp)
    }

    pub async fn set_mobile_data(&self, req: MobileDataRequest) -> AppResult<MobileDataRequest> {
        let (d, r) = (
            req.mobile_data_enabled.to_string(),
            req.data_roaming_enabled.to_string(),
        );
        let _ = self
            .runner
            .run(
                "am",
                [
                    "broadcast",
                    "-n",
                    "com.openlinklan.bootstub/.ControlReceiver",
                    "-a",
                    "com.openlinklan.bootstub.ACTION_SET_DATA",
                    "--ez",
                    "mobile_data",
                    &d,
                    "--ez",
                    "data_roaming",
                    &r,
                ],
            )
            .await;
        let mut snap = self.snapshot.write().await;
        (snap.mobile_data_enabled, snap.data_roaming_enabled) =
            (req.mobile_data_enabled, req.data_roaming_enabled);
        Ok(req)
    }

    pub async fn reset_modem(&self) -> AppResult<ActionAcceptedResponse> {
        self.send_at(PriorityLane::User, "AT+CFUN=0", USER_TIMEOUT)
            .await?;
        self.send_at(PriorityLane::User, "AT+CFUN=1", USER_TIMEOUT)
            .await?;
        self.snapshot.write().await.airplane_mode = false;
        self.invalidate_sim_caches();
        Ok(ActionAcceptedResponse {
            ok: true,
            delay_s: None,
            message: "modem radio reset complete".into(),
        })
    }

    pub async fn exec_at(&self, req: AtCommandRequest) -> AppResult<AtCommandResponse> {
        let cmd = req.command.trim().to_string();
        if is_user_at_denylisted(&cmd) {
            return Err(AppError::forbidden(
                "blocked_by_denylist: AT command violates LA7-5G safety policy",
            ));
        }
        let started = boottime_millis();
        let reply = self
            .rild
            .send(PriorityLane::User, &cmd, USER_TIMEOUT)
            .await?;
        self.invalidate_bands();
        Ok(AtCommandResponse {
            command: cmd,
            response: reply.raw.trim().into(),
            ok: reply.ok,
            cme_error: reply.cme_error,
            blocked_by_denylist: false,
            duration_ms: (boottime_millis().saturating_sub(started)) as u64,
        })
    }
}

pub(crate) fn plmn_rat_to_act(rat: &str) -> Option<u8> {
    match rat.trim().to_ascii_uppercase().as_str() {
        "5G_NR" | "5G NR" | "NR" => Some(11),
        "5G_NSA" | "5G NSA" => Some(13),
        "LTE" | "4G" => Some(7),
        "UMTS" | "3G" => Some(2),
        "GSM" | "2G" => Some(0),
        _ => None,
    }
}

pub(crate) fn parse_sim_presence_csv(csv: &str) -> Option<(bool, bool)> {
    let trimmed = csv.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split(',');
    let s0 = parts.next().unwrap_or("");
    let s1 = parts.next().unwrap_or("");
    Some((is_sim_state_present(s0), is_sim_state_present(s1)))
}

fn is_sim_state_present(state: &str) -> bool {
    let s = state.trim();
    !s.is_empty()
        && !s.eq_ignore_ascii_case("ABSENT")
        && !s.eq_ignore_ascii_case("UNKNOWN")
        && !s.eq_ignore_ascii_case("NOT_READY")
}

pub(crate) fn fallback_apns(data_dir: &std::path::Path) -> Vec<ApnProfile> {
    load_json_or_default(&data_dir.join("state/apns.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_apns_is_empty_without_persisted_state_and_uses_live_plmn() {
        let dir = tempfile::tempdir().unwrap();
        assert!(fallback_apns(dir.path()).is_empty());

        let created = update_fallback_apn(
            dir.path(),
            UpdateApnRequest {
                id: None,
                name: "Primary".into(),
                apn: "fast.example".into(),
                protocol: "IPV4V6".into(),
                roaming_protocol: "IPV4V6".into(),
                apn_type: "default".into(),
                mtu: None,
                user: None,
                password: None,
                auth_type: None,
                proxy: None,
                port: None,
                mcc: None,
                mnc: None,
            },
            -1,
            Some("310260"),
        )
        .unwrap();
        assert_eq!(created.active_sub_id, -1);
        assert_eq!(created.apns.len(), 1);
        assert_eq!(created.apns[0].numeric, "310260");
        assert_eq!(created.apns[0].mcc, "310");
        assert_eq!(created.apns[0].mnc, "260");

        let no_plmn = update_fallback_apn(
            dir.path(),
            UpdateApnRequest {
                id: None,
                name: "Secondary".into(),
                apn: "backup.example".into(),
                protocol: "IPV4V6".into(),
                roaming_protocol: "IPV4V6".into(),
                apn_type: "default".into(),
                mtu: None,
                user: None,
                password: None,
                auth_type: None,
                proxy: None,
                port: None,
                mcc: None,
                mnc: None,
            },
            7,
            None,
        )
        .unwrap();
        assert_eq!(no_plmn.active_sub_id, 7);
        assert_eq!(no_plmn.apns[1].numeric, "");
        assert_eq!(no_plmn.apns[1].mcc, "");
        assert_eq!(no_plmn.apns[1].mnc, "");
    }
}
