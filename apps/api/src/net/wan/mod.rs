pub mod captive;
mod effects;
pub mod ethernet;
pub mod mac;
mod overrides;
pub use linklan_net::wan_policy as policy;
pub mod probe;
pub mod wifi_sta;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch, Mutex, RwLock};

use crate::clock::{boottime_secs, now_rfc3339};
use crate::config::AgentConfig;
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    CaptivePortalAssistRequest, CaptivePortalPhase, EthernetIpConfig, EthernetRole,
    EthernetRoleUpdateRequest, SseEvent, SseWanStateData, WanActiveSource, WanMacUpdateRequest,
    WanMode, WanPolicyUpdateRequest, WanProbeConfig, WanSource, WanStatus, WifiConcurrencyMode,
    WifiWanConnectRequest, WifiWanProfilesResponse, WifiWanScanResponse, WifiWanStatus,
};

use self::captive::{fetch_connectivity, ConnectivityNetwork};
use self::effects::{
    execute_effects, get_hooks, publish_status, publish_status_with, read_probe_config,
};
use self::ethernet::{probe_iface_ipv4, read_ethernet_sysfs};
use self::overrides::{
    apply_startup_overrides, build_wan_status, handle_set_ethernet_ip, handle_set_wan_mac,
    maybe_auto_enable_rndis, maybe_reapply_eth_on_hotplug, WanRuntimeOverrides,
};
use self::policy::{
    reduce, validate_policy_request, ActiveWanSnapshot, LinkUpInfo, WanEvent, WanPolicyState,
    WIFI_SCORE_DEMOTE, WIFI_SCORE_PROMOTE,
};
use self::probe::{default_prober, should_run_active_probe, BoxFuture, WanProber};
use self::wifi_sta::{WifiLinkInfo, WifiStaController};

pub type BoolHook = Arc<dyn Fn(bool) -> BoxFuture<'static, ()> + Send + Sync>;
pub type LanIfacesHook = Arc<dyn Fn(Vec<String>) -> BoxFuture<'static, ()> + Send + Sync>;
pub type WanChangedHook = Arc<dyn Fn(ActiveWanSnapshot) -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Clone, Default)]
pub struct WanHooks {
    pub on_doh_bypass: Option<BoolHook>,
    pub on_softap_enabled: Option<BoolHook>,
    pub on_lan_ifaces_changed: Option<LanIfacesHook>,
    pub on_wan_changed: Option<WanChangedHook>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterWanFields {
    pub active_wan: WanActiveSource,
    pub wan_failover_active: bool,
    pub captive_portal_active: bool,
    pub ethernet_role: EthernetRole,
    pub wifi_wan_ssid: Option<String>,
}

enum WanCommand {
    UpdatePolicy {
        req: WanPolicyUpdateRequest,
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    SetEthernetRole {
        req: EthernetRoleUpdateRequest,
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    SetEthernetIp {
        req: EthernetIpConfig,
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    SetWanMac {
        req: WanMacUpdateRequest,
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    TriggerScan {
        reply: oneshot::Sender<AppResult<WifiWanScanResponse>>,
    },
    ConnectWifi {
        req: WifiWanConnectRequest,
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    DisconnectWifi {
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    DeleteProfile {
        id: String,
        reply: oneshot::Sender<AppResult<WifiWanProfilesResponse>>,
    },
    SetCaptiveAssist {
        req: CaptivePortalAssistRequest,
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
    ProbeNow {
        reply: oneshot::Sender<AppResult<WanStatus>>,
    },
}

struct WanInner {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    data_dir: PathBuf,
    sysfs_root: PathBuf,
    logs: LogRing,
    wifi: WifiStaController,
    hooks: StdRwLock<WanHooks>,
    prober: StdRwLock<Arc<dyn WanProber>>,
    probe_config: Arc<StdRwLock<WanProbeConfig>>,
    overrides: StdRwLock<WanRuntimeOverrides>,
    probe_interval_tx: watch::Sender<u64>,
    snapshot_tx: watch::Sender<ActiveWanSnapshot>,
    status_tx: watch::Sender<WanStatus>,
    cmd_rx: Mutex<Option<mpsc::Receiver<WanCommand>>>,
    spawned: AtomicBool,
}

#[derive(Clone)]
pub struct WanManager {
    inner: Arc<WanInner>,
    cmd_tx: mpsc::Sender<WanCommand>,
}

impl WanManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        sysfs_root: PathBuf,
        hostapd_ctrl_dir: PathBuf,
        logs: LogRing,
    ) -> Self {
        let initial_cfg = config.try_read().map(|c| c.wan.clone()).unwrap_or_default();
        let initial_probe = initial_cfg.probe.clone();
        let initial_interval_ms = u64::from(initial_probe.interval_s.clamp(
            WanProbeConfig::MIN_INTERVAL_S,
            WanProbeConfig::MAX_INTERVAL_S,
        )) * 1000;
        let probe_config = Arc::new(StdRwLock::new(initial_probe));
        let (probe_interval_tx, _) = watch::channel(initial_interval_ms);
        let initial_state = WanPolicyState::from_config(&initial_cfg);
        let initial_snap = ActiveWanSnapshot::from_state(&initial_state);
        let hw = read_ethernet_sysfs(&sysfs_root);
        let initial_ov = WanRuntimeOverrides::from_config(&initial_cfg);
        let empty_wifi = WifiWanStatus {
            radio_enabled: false,
            connected_ssid: None,
            band: None,
            freq_mhz: None,
            rssi_dbm: None,
            link_speed_mbps: None,
            score: None,
            concurrency: WifiConcurrencyMode::Idle,
            ap_channel: None,
            ap_drifted: false,
            mac_clone: initial_ov.wifi_mac_clone.clone(),
        };
        let initial_status = build_wan_status(
            &initial_state,
            &hw,
            empty_wifi,
            read_probe_config(&probe_config),
            &initial_ov,
            boottime_secs(),
        );
        let prober = default_prober(runner.clone(), data_dir.clone(), Arc::clone(&probe_config));
        let wifi = WifiStaController::new(
            runner.clone(),
            data_dir.clone(),
            hostapd_ctrl_dir,
            logs.clone(),
        );
        let (snapshot_tx, _) = watch::channel(initial_snap);
        let (status_tx, _) = watch::channel(initial_status);
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let config_path = data_dir.join("config.toml");

        Self {
            inner: Arc::new(WanInner {
                runner,
                config,
                config_path,
                data_dir,
                sysfs_root,
                logs,
                wifi,
                hooks: StdRwLock::new(WanHooks::default()),
                prober: StdRwLock::new(prober),
                probe_config,
                overrides: StdRwLock::new(initial_ov),
                probe_interval_tx,
                snapshot_tx,
                status_tx,
                cmd_rx: Mutex::new(Some(cmd_rx)),
                spawned: AtomicBool::new(false),
            }),
            cmd_tx,
        }
    }

    pub fn set_hooks(&self, hooks: WanHooks) {
        if let Ok(mut g) = self.inner.hooks.write() {
            *g = hooks;
        }
    }

    pub fn set_prober(&self, prober: Arc<dyn WanProber>) {
        if let Ok(mut g) = self.inner.prober.write() {
            *g = prober;
        }
    }

    pub fn set_probe_interval(&self, interval: Duration) {
        let ms = interval.as_millis().clamp(100, u64::MAX as u128) as u64;
        self.inner.probe_interval_tx.send_replace(ms);
    }

    pub fn spawn_actor(&self) {
        if self
            .inner
            .spawned
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let Some(mut rx) = inner.cmd_rx.lock().await.take() else {
                return;
            };
            let initial_cfg = inner.config.read().await.wan.clone();
            let mut state = WanPolicyState::from_config(&initial_cfg);
            let mut ov = WanRuntimeOverrides::from_config(&initial_cfg);
            let initial_wifi = inner.wifi.read_status().await;
            state.wlan0_enabled = initial_wifi.radio_enabled;
            let saved = inner.wifi.has_saved_profiles().await;
            let _ = step(
                &inner,
                &mut state,
                WanEvent::SetWifiSaved {
                    saved,
                    now_boot_s: boottime_secs(),
                },
            )
            .await;
            if !state.doh_captive_bypass {
                if let Some(cb) = get_hooks(&inner).on_doh_bypass {
                    cb(false).await;
                }
            }
            let start_hw = read_ethernet_sysfs(&inner.sysfs_root);
            apply_startup_overrides(&inner, &mut ov, state.ethernet_role, &start_hw).await;
            refresh_and_probe(&inner, &mut state, &mut ov, false).await;

            let mut interval_rx = inner.probe_interval_tx.subscribe();
            let mut current_interval_ms = *interval_rx.borrow_and_update();
            let mut interval = tokio::time::interval(Duration::from_millis(current_interval_ms));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval.tick().await;
            loop {
                tokio::select! {
                    biased;
                    maybe_cmd = rx.recv() => {
                        match maybe_cmd {
                            Some(cmd) => handle_command(&inner, &mut state, &mut ov, cmd).await,
                            None => break,
                        }
                    }
                    changed = interval_rx.changed() => {
                        if changed.is_ok() {
                            let next_ms = *interval_rx.borrow_and_update();
                            if next_ms != current_interval_ms {
                                current_interval_ms = next_ms;
                                interval = tokio::time::interval(Duration::from_millis(next_ms));
                                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                                interval.tick().await;
                            }
                        }
                    }
                    _ = interval.tick() => {
                        refresh_and_probe(&inner, &mut state, &mut ov, false).await;
                    }
                }
            }
        });
    }

    pub fn prober(&self) -> Arc<dyn WanProber> {
        self.inner
            .prober
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn subscribe_snapshot(&self) -> watch::Receiver<ActiveWanSnapshot> {
        self.inner.snapshot_tx.subscribe()
    }
    pub fn snapshot(&self) -> ActiveWanSnapshot {
        self.inner.snapshot_tx.borrow().clone()
    }

    pub fn status_fields(&self) -> RouterWanFields {
        let st = self.inner.status_tx.borrow();
        RouterWanFields {
            active_wan: st.active_wan,
            wan_failover_active: st.failover_active,
            captive_portal_active: st.captive_portal.state != CaptivePortalPhase::Clear,
            ethernet_role: st.ethernet.role,
            wifi_wan_ssid: st.wifi.connected_ssid.clone(),
        }
    }

    pub fn to_sse_event(&self) -> SseEvent {
        let snap = self.inner.snapshot_tx.borrow();
        let st = self.inner.status_tx.borrow();
        SseEvent::WanState(SseWanStateData {
            timestamp: now_rfc3339(),
            active_wan: WanActiveSource::from(snap.active_source),
            active_iface: snap.active_iface.clone(),
            mode: snap.mode,
            failover_active: snap.failover_active,
            ethernet_role: snap.ethernet_role,
            captive_state: snap.captive.phase(),
            assist_remaining_s: snap.captive.remaining_s(boottime_secs()),
            wifi_radio_enabled: st.wifi.radio_enabled,
            wifi_wan_ssid: st.wifi.connected_ssid.clone(),
            wifi_concurrency: st.wifi.concurrency,
            quiet_ap: snap.ap_quiet,
        })
    }

    pub async fn get_status(&self) -> AppResult<WanStatus> {
        Ok(self.inner.status_tx.borrow().clone())
    }
    pub async fn get_scan(&self) -> AppResult<WifiWanScanResponse> {
        let radio_enabled = self.inner.status_tx.borrow().wifi.radio_enabled;
        Ok(self.inner.wifi.get_cached_scan(radio_enabled).await)
    }
    pub async fn list_profiles(&self) -> AppResult<WifiWanProfilesResponse> {
        Ok(self.inner.wifi.list_profiles().await)
    }
    pub async fn update_policy(&self, req: WanPolicyUpdateRequest) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::UpdatePolicy { req, reply })
            .await
    }
    pub async fn set_ethernet_role(&self, req: EthernetRoleUpdateRequest) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::SetEthernetRole { req, reply })
            .await
    }
    pub async fn set_ethernet_ip(&self, req: EthernetIpConfig) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::SetEthernetIp { req, reply })
            .await
    }
    pub async fn set_wan_mac(&self, req: WanMacUpdateRequest) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::SetWanMac { req, reply })
            .await
    }
    pub async fn trigger_scan(&self) -> AppResult<WifiWanScanResponse> {
        self.call(|reply| WanCommand::TriggerScan { reply }).await
    }
    pub async fn connect_wifi(&self, req: WifiWanConnectRequest) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::ConnectWifi { req, reply })
            .await
    }
    pub async fn disconnect_wifi(&self) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::DisconnectWifi { reply })
            .await
    }
    pub async fn delete_profile(&self, id: &str) -> AppResult<WifiWanProfilesResponse> {
        let id = id.to_string();
        self.call(|reply| WanCommand::DeleteProfile { id, reply })
            .await
    }
    pub async fn set_captive_assist(
        &self,
        req: CaptivePortalAssistRequest,
    ) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::SetCaptiveAssist { req, reply })
            .await
    }
    pub async fn trigger_probe_now(&self) -> AppResult<WanStatus> {
        self.call(|reply| WanCommand::ProbeNow { reply }).await
    }

    async fn call<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<AppResult<T>>) -> WanCommand,
    ) -> AppResult<T> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(build(tx))
            .await
            .map_err(|_| AppError::internal("wan actor unavailable"))?;
        rx.await
            .map_err(|_| AppError::internal("wan actor dropped reply"))?
    }
}

async fn step(
    inner: &Arc<WanInner>,
    state: &mut WanPolicyState,
    ev: WanEvent,
) -> Option<AppResult<WifiWanScanResponse>> {
    let (next, effects) = reduce(state, ev);
    *state = next;
    execute_effects(inner, state, effects).await
}

async fn set_manual_scan(
    inner: &Arc<WanInner>,
    state: &mut WanPolicyState,
    active: bool,
) -> Option<AppResult<WifiWanScanResponse>> {
    step(
        inner,
        state,
        WanEvent::SetManualScan {
            active,
            now_boot_s: boottime_secs(),
        },
    )
    .await
}

async fn handle_command(
    inner: &Arc<WanInner>,
    state: &mut WanPolicyState,
    ov: &mut WanRuntimeOverrides,
    cmd: WanCommand,
) {
    let now = boottime_secs();
    match cmd {
        WanCommand::UpdatePolicy { req, reply } => {
            let res = match validate_policy_request(&req, state.ethernet_role) {
                Ok((priority, next_probe)) => {
                    let (fail_threshold, recover_threshold) = match &next_probe {
                        Some(p) => {
                            if let Ok(mut g) = inner.probe_config.write() {
                                *g = p.clone();
                            }
                            inner
                                .probe_interval_tx
                                .send_replace(u64::from(p.interval_s) * 1000);
                            (Some(p.fail_threshold), Some(p.recover_threshold))
                        }
                        None => (None, None),
                    };
                    let ev = WanEvent::SetPolicy {
                        mode: req.mode,
                        priority,
                        auto_join_saved_wifi: req.auto_join_saved_wifi,
                        fail_threshold,
                        recover_threshold,
                        now_boot_s: now,
                    };
                    let _ = step(inner, state, ev).await;
                    if let Some(p) = next_probe {
                        let _ = step(
                            inner,
                            state,
                            WanEvent::SetQualityThresholds {
                                max_rtt_ms: p.max_rtt_ms,
                                max_loss_pct: p.max_loss_pct,
                                quality_degrade_enabled: p.quality_degrade_enabled,
                                now_boot_s: now,
                            },
                        )
                        .await;
                    }
                    Ok(publish_status(inner, state).await)
                }
                Err(e) => Err(e.into()),
            };
            let _ = reply.send(res);
        }
        WanCommand::SetEthernetRole { req, reply } => {
            if req.role == EthernetRole::LanTether && state.mode == WanMode::EthernetOnly {
                let _ = reply.send(Err(AppError::conflict(
                    "cannot switch ethernet to lan_tether while mode is ethernet_only",
                )));
                return;
            }
            let _ = step(
                inner,
                state,
                WanEvent::SetEthernetRole {
                    role: req.role,
                    quiet_ap: req.quiet_ap,
                    now_boot_s: now,
                },
            )
            .await;
            let _ = reply.send(Ok(publish_status(inner, state).await));
        }
        WanCommand::SetEthernetIp { req, reply } => {
            let res = match handle_set_ethernet_ip(inner, state, ov, req).await {
                Ok(()) => Ok(publish_status(inner, state).await),
                Err(e) => Err(e),
            };
            let _ = reply.send(res);
        }
        WanCommand::SetWanMac { req, reply } => {
            let res = match handle_set_wan_mac(inner, state, ov, req).await {
                Ok(()) => {
                    refresh_and_probe(inner, state, ov, true).await;
                    Ok(publish_status(inner, state).await)
                }
                Err(e) => Err(e),
            };
            let _ = reply.send(res);
        }
        WanCommand::TriggerScan { reply } => {
            if inner.wifi.is_connecting() {
                let _ = reply.send(Err(AppError::conflict(
                    "Wi-Fi connect in progress; scan rejected",
                )));
                return;
            }
            let was_off = !state.wlan0_enabled;
            let res = match set_manual_scan(inner, state, true).await {
                Some(r) => r,
                None => inner.wifi.scan(was_off).await,
            };
            let _ = set_manual_scan(inner, state, false).await;
            let _ = publish_status(inner, state).await;
            let _ = reply.send(res);
        }
        WanCommand::ConnectWifi { req, reply } => {
            let save_req = req.save_profile;
            let _ = set_manual_scan(inner, state, true).await;
            let initial_score = if state.active_wan == Some(WanSource::Wifi)
                || state.mode == WanMode::WifiOnly
                || state.priority[0] == WanSource::Wifi
            {
                WIFI_SCORE_PROMOTE
            } else {
                WIFI_SCORE_DEMOTE
            };
            let auto_rand =
                ov.wifi_mac_clone.is_none() && inner.wifi.should_auto_randomize_mac(&req).await;
            if auto_rand {
                let _ = mac::snapshot_factory_mac(&inner.data_dir, &inner.sysfs_root, "wlan0");
                let rand_mac = mac::generate_random_unicast_mac();
                if let Err(e) =
                    mac::apply_iface_mac(&inner.runner, "wlan0", &rand_mac, false, &inner.wifi)
                        .await
                {
                    inner.logs.push(
                        "WARN",
                        "net::wan",
                        &format!("wlan0 auto-randomize MAC failed: {e}"),
                    );
                }
            }
            let disable_mac_rand = ov.wifi_mac_clone.is_some() || auto_rand;
            let connect_res = inner
                .wifi
                .connect(req, initial_score, disable_mac_rand)
                .await;
            let res = if let Err(e) = connect_res {
                let _ = set_manual_scan(inner, state, false).await;
                Err(e)
            } else {
                let saved = save_req.unwrap_or(true) || inner.wifi.has_saved_profiles().await;
                let _ = step(
                    inner,
                    state,
                    WanEvent::SetWifiSaved {
                        saved,
                        now_boot_s: boottime_secs(),
                    },
                )
                .await;
                let _ = set_manual_scan(inner, state, false).await;
                refresh_and_probe(inner, state, ov, true).await;
                Ok(publish_status(inner, state).await)
            };
            let _ = reply.send(res);
        }
        WanCommand::DisconnectWifi { reply } => {
            let _ = inner.wifi.disconnect().await;
            let _ = step(
                inner,
                state,
                WanEvent::LinkDown {
                    source: WanSource::Wifi,
                    now_boot_s: now,
                },
            )
            .await;
            let _ = set_manual_scan(inner, state, false).await;
            let _ = reply.send(Ok(publish_status(inner, state).await));
        }
        WanCommand::DeleteProfile { id, reply } => {
            let res = inner.wifi.forget_profile(&id).await;
            if res.is_ok() {
                let saved = inner.wifi.has_saved_profiles().await;
                let _ = step(
                    inner,
                    state,
                    WanEvent::SetWifiSaved {
                        saved,
                        now_boot_s: boottime_secs(),
                    },
                )
                .await;
                let _ = publish_status(inner, state).await;
            }
            let _ = reply.send(res);
        }
        WanCommand::SetCaptiveAssist { req, reply } => {
            if req.enabled && !state.is_active_captive() {
                let _ = reply.send(Err(AppError::conflict(
                    "active WAN is not reporting a captive portal",
                )));
                return;
            }
            let _ = step(
                inner,
                state,
                WanEvent::SetCaptiveAssist {
                    enabled: req.enabled,
                    ttl_s: req.ttl_s,
                    now_boot_s: now,
                },
            )
            .await;
            let _ = reply.send(Ok(publish_status(inner, state).await));
        }
        WanCommand::ProbeNow { reply } => {
            refresh_and_probe(inner, state, ov, true).await;
            let _ = reply.send(Ok(publish_status(inner, state).await));
        }
    }
}

fn link_up_ev(
    source: WanSource,
    iface: &str,
    ip: Option<String>,
    net: Option<&ConnectivityNetwork>,
    now: u64,
) -> WanEvent {
    WanEvent::LinkUp {
        source,
        info: LinkUpInfo {
            iface: Some(iface.to_string()),
            ip,
            dns_servers: net.map(|n| n.dns_servers.clone()).unwrap_or_default(),
            has_http_proxy: net.is_some_and(|n| n.has_http_proxy),
            validated: net.is_some_and(|n| n.validated),
            captive_portal: net.is_some_and(|n| n.captive_portal),
            portal_url: net.and_then(|n| n.portal_url.clone()),
        },
        now_boot_s: now,
    }
}

async fn refresh_and_probe(
    inner: &Arc<WanInner>,
    state: &mut WanPolicyState,
    ov: &mut WanRuntimeOverrides,
    explicit: bool,
) {
    let now = boottime_secs();
    let _ = step(inner, state, WanEvent::Tick { now_boot_s: now }).await;
    let hw = read_ethernet_sysfs(&inner.sysfs_root);
    maybe_reapply_eth_on_hotplug(inner, ov, state.ethernet_role, &hw).await;
    maybe_auto_enable_rndis(inner, ov, &hw).await;
    let conn = fetch_connectivity(&inner.runner, &inner.data_dir).await;
    let wifi_link = if state.wlan0_enabled {
        inner.wifi.read_status().await
    } else {
        WifiLinkInfo::default()
    };

    let _ = step(
        inner,
        state,
        WanEvent::EthPlugged {
            plugged: hw.carrier,
            now_boot_s: now,
        },
    )
    .await;
    let _ = step(
        inner,
        state,
        WanEvent::RndisChanged {
            up: hw.rndis_up,
            now_boot_s: now,
        },
    )
    .await;

    if state.ethernet_role == EthernetRole::Wan && hw.carrier {
        let net = conn.find_iface("eth0");
        let ip = probe_iface_ipv4(&inner.runner, "eth0").await;
        let ev = if net.is_some() || ip.is_some() {
            link_up_ev(WanSource::Ethernet, "eth0", ip, net, now)
        } else {
            WanEvent::LinkDown {
                source: WanSource::Ethernet,
                now_boot_s: now,
            }
        };
        let _ = step(inner, state, ev).await;
    }

    if state.wlan0_enabled && state.wifi_saved {
        let ev = if wifi_link.connected_ssid.is_some() {
            let ip = probe_iface_ipv4(&inner.runner, "wlan0").await;
            link_up_ev(WanSource::Wifi, "wlan0", ip, conn.find_iface("wlan0"), now)
        } else {
            WanEvent::LinkDown {
                source: WanSource::Wifi,
                now_boot_s: now,
            }
        };
        let _ = step(inner, state, ev).await;
    }

    let cell_net = conn
        .networks
        .iter()
        .find(|n| n.iface.starts_with("ccmni") && n.is_default)
        .or_else(|| {
            conn.networks
                .iter()
                .find(|n| n.iface.starts_with("ccmni") && n.validated)
        })
        .or_else(|| conn.networks.iter().find(|n| n.iface.starts_with("ccmni")));
    let cell_ev = if let Some(net) = cell_net {
        let ip = probe_iface_ipv4(&inner.runner, &net.iface).await;
        link_up_ev(WanSource::Cellular, &net.iface, ip, Some(net), now)
    } else {
        WanEvent::LinkDown {
            source: WanSource::Cellular,
            now_boot_s: now,
        }
    };
    let _ = step(inner, state, cell_ev).await;

    if let Some(prober) = inner.prober.read().ok().map(|p| Arc::clone(&*p)) {
        for src in [WanSource::Ethernet, WanSource::Wifi, WanSource::Cellular] {
            if !should_run_active_probe(state, src, explicit) {
                continue;
            }
            let iface = state.source(src).iface.clone();
            let outcome = prober
                .probe_with_connectivity(src, &iface, Some(&conn))
                .await;
            let ev = WanEvent::ProbeResult {
                source: src,
                outcome,
                at_rfc3339: now_rfc3339(),
                now_boot_s: boottime_secs(),
            };
            let _ = step(inner, state, ev).await;
        }
    }
    let _ = publish_status_with(inner, state, &hw, &wifi_link).await;
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
