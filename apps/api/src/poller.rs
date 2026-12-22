use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use linklan_agent::clock::now_rfc3339;
use linklan_agent::esim::EsimService;
use linklan_agent::events::{publish_power_event, EventHub};
use linklan_agent::lifecycle::{BoxFuture, ShutdownSignal, Subsystem};
use linklan_agent::modem::{ModemService, ModemTelemetrySnapshot};
use linklan_agent::net::wan::policy::ActiveWanSnapshot;
use linklan_agent::net::NetManager;
use linklan_agent::redact::LogRing;
use linklan_agent::services::ServicesManager;
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::TelemetryHistoryStore;
use linklan_agent::types::{
    CaptivePortalPhase, ClientConnection, CooldownStage, EthernetRole, RouterAlertKind,
    SignalQuality, SseClientsData, SseEvent, SseTelemetryData, TelemetrySample,
};

use crate::poller_tier3::{
    compute_next_sleep, rf_fast_poll_interval, rf_slow_poll_interval, run_tier3_slow_tick,
    PollCadenceInput,
};

pub struct PollersSubsystem {
    net: Arc<NetManager>,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl PollersSubsystem {
    pub fn new(net: Arc<NetManager>, handles: Vec<JoinHandle<()>>) -> Self {
        Self {
            net,
            handles: Mutex::new(handles),
        }
    }
}

impl Subsystem for PollersSubsystem {
    fn name(&self) -> &'static str {
        "pollers"
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.net.abort_reconciler();
            let handles = std::mem::take(&mut *self.handles.lock().await);
            for mut h in handles {
                if tokio::time::timeout(Duration::from_millis(500), &mut h)
                    .await
                    .is_err()
                {
                    h.abort();
                    let _ = h.await;
                }
            }
        })
    }

    fn health_snapshot(&self) -> serde_json::Value {
        let active_tasks = self
            .handles
            .try_lock()
            .map(|h| h.iter().filter(|j| !j.is_finished()).count())
            .unwrap_or(0);
        serde_json::json!({ "active_tasks": active_tasks })
    }
}

pub fn spawn_gated_loop<F, Fut>(
    events: Arc<EventHub>,
    period: Duration,
    seed_first: bool,
    mut shutdown: ShutdownSignal,
    mut step: F,
) -> JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    tokio::spawn(async move {
        if shutdown.is_triggered() {
            return;
        }
        if seed_first {
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = step() => {}
            }
        }
        let mut tick = tokio::time::interval(period);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            if shutdown.is_triggered() {
                return;
            }
            if events.subscriber_count() == 0 {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = events.wait_for_subscriber() => {}
                }
                if events.subscriber_count() == 0 {
                    continue;
                }
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = step() => {}
                }
                tick.reset();
            }
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                _ = tick.tick() => {}
            }
            if events.subscriber_count() == 0 {
                continue;
            }
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = step() => {}
            }
        }
    })
}

pub fn spawn_wan_listener(
    events: Arc<EventHub>,
    esim: Arc<EsimService>,
    sysfs: Arc<SysfsAdapter>,
    net: Arc<NetManager>,
    services: Arc<ServicesManager>,
    mut shutdown: ShutdownSignal,
) -> JoinHandle<()> {
    let mut rx = net.wan.subscribe_snapshot();
    let init = rx.borrow().clone();
    sysfs.set_eth_is_lan(init.ethernet_role == EthernetRole::LanTether);
    let mut last_gen = init.generation;
    let mut prev_captive = init.captive.phase();
    let mut prev_source = init.active_source;
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = shutdown.wait() => break,
                res = rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                    let snap = rx.borrow_and_update().clone();
                    sysfs.set_eth_is_lan(snap.ethernet_role == EthernetRole::LanTether);
                    if snap.generation != last_gen {
                        last_gen = snap.generation;
                        esim.reset_smdp_client().await;
                    }
                    let cur_captive = snap.captive.phase();
                    if cur_captive == CaptivePortalPhase::Detected && prev_captive != CaptivePortalPhase::Detected {
                        services
                            .alerts
                            .emit(
                                RouterAlertKind::CaptivePortal,
                                "warn",
                                "Captive Portal Detected",
                                "Active WAN requires captive-portal login.",
                            )
                            .await;
                    }
                    prev_captive = cur_captive;
                    if snap.active_source != prev_source {
                        if snap.failover_active && prev_source.is_some() {
                            services
                                .alerts
                                .emit(
                                    RouterAlertKind::WanFailover,
                                    "warn",
                                    "WAN Failover Active",
                                    &format!(
                                        "Active WAN switched {:?} -> {:?}",
                                        prev_source, snap.active_source
                                    ),
                                )
                                .await;
                        }
                        prev_source = snap.active_source;
                    }
                    if events.subscriber_count() > 0 {
                        events.publish(net.wan.to_sse_event());
                    }
                }
            }
        }
    })
}

#[derive(Default)]
struct EventMarkerTracker {
    initialized: bool,
    primary_band: String,
    serving_pci: Option<u32>,
    ca_summary: String,
    throttled: bool,
}

impl EventMarkerTracker {
    fn next_marker(
        &mut self,
        snap: &ModemTelemetrySnapshot,
        pending_auto: Option<String>,
    ) -> Option<String> {
        let now_throttled = snap.thermal_throttle.is_throttled();
        if !self.initialized {
            self.initialized = true;
            self.primary_band = snap.primary_band.clone();
            self.serving_pci = snap.serving_pci;
            self.ca_summary = snap.ca_summary.clone();
            self.throttled = now_throttled;
            return pending_auto;
        }

        let mut marker = pending_auto;
        if marker.is_none()
            && !snap.primary_band.is_empty()
            && !self.primary_band.is_empty()
            && snap.primary_band != self.primary_band
        {
            marker = Some(format!("band:{}->{}", self.primary_band, snap.primary_band));
        } else if marker.is_none()
            && snap.serving_pci.is_some()
            && self.serving_pci.is_some()
            && snap.serving_pci != self.serving_pci
        {
            marker = Some(format!(
                "pci:{}->{}",
                self.serving_pci.unwrap_or(0),
                snap.serving_pci.unwrap_or(0)
            ));
        } else if marker.is_none()
            && !snap.ca_summary.is_empty()
            && !self.ca_summary.is_empty()
            && snap.ca_summary != self.ca_summary
        {
            marker = Some(format!("ca:{}->{}", self.ca_summary, snap.ca_summary));
        } else if marker.is_none() && now_throttled != self.throttled {
            marker = Some(if now_throttled {
                format!(
                    "thermal:throttle_lte{}dB_nr{}dB",
                    snap.thermal_throttle.tx_backoff_lte_db, snap.thermal_throttle.tx_backoff_nr_db
                )
            } else {
                "thermal:cleared".to_string()
            });
        }

        self.primary_band = snap.primary_band.clone();
        self.serving_pci = snap.serving_pci;
        self.ca_summary = snap.ca_summary.clone();
        self.throttled = now_throttled;
        marker
    }
}

pub struct TelemetryPollerDeps {
    pub events: Arc<EventHub>,
    pub rf_history: Arc<TelemetryHistoryStore>,
    pub modem: Arc<ModemService>,
    pub esim: Arc<EsimService>,
    pub sysfs: Arc<SysfsAdapter>,
    pub net: Arc<NetManager>,
    pub services: Arc<ServicesManager>,
    pub logs: LogRing,
}

pub fn spawn_telemetry_poller(
    deps: TelemetryPollerDeps,
    shutdown: ShutdownSignal,
) -> [JoinHandle<()>; 4] {
    let h_pub = spawn_telemetry_publisher(
        Arc::clone(&deps.events),
        Arc::clone(&deps.modem),
        Arc::clone(&deps.sysfs),
        shutdown.clone(),
    );
    let h_fast = spawn_adaptive_rf_fast_loop(
        Arc::clone(&deps.events),
        Arc::clone(&deps.modem),
        Arc::clone(&deps.sysfs),
        Arc::clone(&deps.net),
        Arc::clone(&deps.services),
        shutdown.clone(),
    );
    let h_slow = spawn_always_on_rf_slow_loop(
        Arc::clone(&deps.events),
        Arc::clone(&deps.modem),
        Arc::clone(&deps.esim),
        Arc::clone(&deps.sysfs),
        Arc::clone(&deps.net),
        Arc::clone(&deps.services),
        Arc::clone(&deps.rf_history),
        deps.logs,
        shutdown.clone(),
    );
    let events_c = Arc::clone(&deps.events);
    let net_c = Arc::clone(&deps.net);
    let h_clients = spawn_gated_loop(
        Arc::clone(&deps.events),
        Duration::from_secs(2),
        false,
        shutdown,
        move || {
            let events = Arc::clone(&events_c);
            let net = Arc::clone(&net_c);
            async move { publish_clients(&events, net.as_ref()).await }
        },
    );
    [h_pub, h_fast, h_slow, h_clients]
}

fn spawn_telemetry_publisher(
    events: Arc<EventHub>,
    modem: Arc<ModemService>,
    sysfs: Arc<SysfsAdapter>,
    mut shutdown: ShutdownSignal,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut tracker = EventMarkerTracker::default();
        loop {
            if shutdown.is_triggered() {
                return;
            }
            if events.subscriber_count() == 0 {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = events.wait_for_subscriber() => {}
                }
                if events.subscriber_count() == 0 {
                    continue;
                }
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = publish_telemetry_and_power(&events, modem.as_ref(), sysfs.as_ref(), &mut tracker) => {}
                }
            }
            let period = if modem.rf_auto().is_signal_finder_active() {
                Duration::from_millis(500)
            } else {
                Duration::from_secs(1)
            };
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = tokio::time::sleep(period) => {}
            }
            if events.subscriber_count() == 0 {
                continue;
            }
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = publish_telemetry_and_power(&events, modem.as_ref(), sysfs.as_ref(), &mut tracker) => {}
            }
        }
    })
}

async fn wait_wan_change(rx: &mut watch::Receiver<ActiveWanSnapshot>) {
    if rx.changed().await.is_ok() {
        let _ = rx.borrow_and_update();
    } else {
        std::future::pending::<()>().await;
    }
}

/// Always-on RF fast poller:
/// - 2 Hz (500ms) while Signal Finder is active (auto-expires at <= 120s)
/// - 1 Hz (1s) when SSE subscribers are connected
/// - 10s when idle with elevated thermal stage
/// - 60s on AC/USB or 300s on battery discharging when idle + Normal thermal,
///   waking immediately on subscriber connect, Signal Finder, or WAN change.
fn spawn_adaptive_rf_fast_loop(
    events: Arc<EventHub>,
    modem: Arc<ModemService>,
    sysfs: Arc<SysfsAdapter>,
    net: Arc<NetManager>,
    services: Arc<ServicesManager>,
    mut shutdown: ShutdownSignal,
) -> JoinHandle<()> {
    let mut wan_rx = net.wan.subscribe_snapshot();
    let _ = wan_rx.borrow_and_update();
    tokio::spawn(async move {
        if shutdown.is_triggered() {
            return;
        }
        tokio::select! {
            biased;
            () = shutdown.wait() => return,
            () = modem.poll_fast() => {}
        }
        loop {
            if shutdown.is_triggered() {
                return;
            }
            let sf_active = modem.rf_auto().is_signal_finder_active();
            let subs = events.subscriber_count();
            let (thermal_stage, _) = services.thermal.status_summary();
            let charging_state =
                if subs == 0 && !sf_active && thermal_stage == CooldownStage::Normal {
                    sysfs.get_charging().await.ok().map(|c| c.charging_state)
                } else {
                    None
                };
            let period = rf_fast_poll_interval(PollCadenceInput {
                sse_subscribers: subs,
                signal_finder_active: sf_active,
                thermal_stage,
                charging_state,
            });
            if sf_active {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = tokio::time::sleep(period) => {}
                }
            } else if subs > 0 {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = modem.rf_auto().wait_for_signal_finder() => {}
                    () = tokio::time::sleep(period) => {}
                }
            } else {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = events.wait_for_subscriber() => {}
                    () = modem.rf_auto().wait_for_signal_finder() => {}
                    () = wait_wan_change(&mut wan_rx) => {}
                    () = tokio::time::sleep(period) => {}
                }
            }
            if shutdown.is_triggered() {
                return;
            }
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = modem.poll_fast() => {}
            }
        }
    })
}

/// Adaptive slow modem, autonomous RF, Desk top-up, and thermal governor loop:
/// - 10s while SSE subscribers are connected, Signal Finder is active, or thermal stage != Normal
/// - 60s on AC/USB or 300s on battery discharging when idle (preserving 5-minute rf_history
///   buckets and waking immediately on subscriber connect, Signal Finder, or WAN change).
#[allow(clippy::too_many_arguments)]
fn spawn_always_on_rf_slow_loop(
    events: Arc<EventHub>,
    modem: Arc<ModemService>,
    esim: Arc<EsimService>,
    sysfs: Arc<SysfsAdapter>,
    net: Arc<NetManager>,
    services: Arc<ServicesManager>,
    rf_history: Arc<TelemetryHistoryStore>,
    logs: LogRing,
    mut shutdown: ShutdownSignal,
) -> JoinHandle<()> {
    let mut wan_rx = net.wan.subscribe_snapshot();
    let _ = wan_rx.borrow_and_update();
    tokio::spawn(async move {
        if shutdown.is_triggered() {
            return;
        }
        tokio::select! {
            biased;
            () = shutdown.wait() => return,
            () = async {
                modem.poll_slow().await;
                services.thermal.tick(modem.as_ref()).await;
            } => {}
        }
        let mut slow_count: u64 = 0;
        let mut known_clients: Option<HashSet<String>> = None;
        let mut last_monthly_bytes: u64 = 0;
        let mut last_discharging: Option<bool> = None;
        let mut last_tick_elapsed = Duration::ZERO;
        loop {
            if shutdown.is_triggered() {
                return;
            }
            let subs = events.subscriber_count();
            let sf_active = modem.rf_auto().is_signal_finder_active();
            let (thermal_stage, _) = services.thermal.status_summary();
            let idle_normal = subs == 0 && !sf_active && thermal_stage == CooldownStage::Normal;
            let charging_state = if idle_normal {
                sysfs.get_charging().await.ok().map(|c| c.charging_state)
            } else {
                None
            };
            let period = rf_slow_poll_interval(PollCadenceInput {
                sse_subscribers: subs,
                signal_finder_active: sf_active,
                thermal_stage,
                charging_state,
            });
            let sleep_for = compute_next_sleep(period, last_tick_elapsed);
            if idle_normal {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = events.wait_for_subscriber() => {}
                    () = modem.rf_auto().wait_for_signal_finder() => {}
                    () = wait_wan_change(&mut wan_rx) => {}
                    () = tokio::time::sleep(sleep_for) => {}
                }
            } else {
                tokio::select! {
                    biased;
                    () = shutdown.wait() => return,
                    () = wait_wan_change(&mut wan_rx) => {}
                    () = tokio::time::sleep(sleep_for) => {}
                }
            }
            if shutdown.is_triggered() {
                return;
            }
            let tick_started = tokio::time::Instant::now();
            slow_count = slow_count.wrapping_add(1);
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = async {
                    modem.poll_slow().await;
                    let (dl, ul) = sysfs.read_net_rates().await;
                    let rx_tx = sysfs.read_cellular_rx_tx_bytes().await;
                    modem
                        .rf_auto()
                        .tick(
                            modem.as_ref(),
                            dl,
                            ul,
                            rx_tx.map(|(r, _)| r),
                            rx_tx.map(|(_, t)| t),
                        )
                        .await;
                    match sysfs.reconcile_top_up().await {
                        Ok(Some(reason)) => logs.push(
                            "INFO",
                            "power",
                            &format!("travel top-up completed (reason={reason:?}); restored desk cap"),
                        ),
                        Ok(None) => {}
                        Err(e) => logs.push(
                            "WARN",
                            "power",
                            &format!("top-up reconcile failed: {e}"),
                        ),
                    }
                    services.thermal.tick(modem.as_ref()).await;
                    run_tier3_slow_tick(
                        slow_count,
                        period,
                        &modem,
                        &esim,
                        &sysfs,
                        &net,
                        &services,
                        &rf_history,
                        &logs,
                        dl,
                        ul,
                        &mut known_clients,
                        &mut last_monthly_bytes,
                        &mut last_discharging,
                    )
                    .await;
                } => {}
            }
            last_tick_elapsed = tick_started.elapsed();
        }
    })
}

async fn publish_telemetry_and_power(
    events: &EventHub,
    modem: &ModemService,
    sysfs: &SysfsAdapter,
    tracker: &mut EventMarkerTracker,
) {
    let snap = modem.snapshot().await;
    let (dl_mbps, ul_mbps) = sysfs.read_net_rates().await;
    let sq = SignalQuality::from_rsrp(snap.rsrp);
    let ts = now_rfc3339();
    let pending_marker = modem.rf_auto().take_pending_event_marker();
    let event_marker = tracker.next_marker(&snap, pending_marker);

    events.record_sample(TelemetrySample {
        timestamp: ts.clone(),
        dl_mbps,
        ul_mbps,
        rsrp: snap.rsrp,
        sinr: snap.sinr,
        signal_quality: sq,
        ca_summary: snap.ca_summary.clone(),
        primary_band: snap.primary_band.clone(),
        event_marker: event_marker.clone(),
    });

    events.publish(SseEvent::Telemetry(SseTelemetryData {
        timestamp: ts.clone(),
        dl_mbps,
        ul_mbps,
        rsrp: snap.rsrp,
        sinr: snap.sinr,
        rsrq: snap.rsrq,
        rssi: snap.rssi,
        signal_quality: sq,
        ca_summary: snap.ca_summary,
        primary_band: snap.primary_band,
        carrier_name: snap.carrier_name,
        network_mode: snap.network_mode,
        event_marker,
        rf_score: Some(snap.rf_score),
        ca_bandwidth_mhz: Some(snap.ca_bandwidth_mhz),
        serving_pci: snap.serving_pci,
        serving_arfcn: snap.serving_arfcn,
        serving_rat: snap.serving_rat,
        lte_rsrp: snap
            .lte_anchor
            .as_ref()
            .map(|l| l.rsrp)
            .or_else(|| snap.lte_rsrp.map(f64::from)),
        lte_sinr: snap.lte_sinr,
        nr_rsrp: snap
            .nr_leg
            .as_ref()
            .map(|n| n.rsrp)
            .or_else(|| snap.nr_rsrp.map(f64::from)),
        nr_sinr: snap.nr_sinr,
    }));

    // Keep sysfs blocking calls sequential to uphold MaxBlockingThreads <= 4.
    if let Ok(chg) = sysfs.get_enriched_charging().await {
        publish_power_event(events, sysfs, &chg, ts).await;
    }
}

async fn publish_clients(events: &EventHub, net: &NetManager) {
    if let Ok(cli) = net.clients.list_clients().await {
        let usb_count = cli
            .clients
            .iter()
            .filter(|c| c.connection == ClientConnection::UsbRndis)
            .count();
        let wifi_count = cli.clients.len().saturating_sub(usb_count);
        events.publish(SseEvent::Clients(SseClientsData {
            timestamp: now_rfc3339(),
            total_count: cli.total_count,
            wifi_count,
            usb_count,
            clients: cli.clients,
        }));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use clap::Parser;
    use tokio::net::UnixListener;

    use linklan_agent::config::{AgentConfig, CliArgs};
    use linklan_agent::lifecycle::ShutdownController;
    use linklan_agent::redact::LogRing;
    use linklan_agent::shim_exec::BinRunner;

    use super::*;

    #[tokio::test]
    async fn telemetry_publisher_keeps_1hz_cadence_during_stalled_modem_polls_and_stops_when_idle()
    {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("rild.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        // Accept connections and hold them open without replying to stall poll_fast/poll_slow.
        let rild_task = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                held.push(stream);
            }
        });

        let args = CliArgs::parse_from([
            "linklan-agent",
            "--data-dir",
            tmp.path().to_str().unwrap(),
            "--bin-dir",
            tmp.path().join("bin").to_str().unwrap(),
            "--rild-socket",
            sock.to_str().unwrap(),
            "--sysfs-root",
            tmp.path().join("sys").to_str().unwrap(),
            "--doh-listen",
            "127.0.0.1:0",
        ]);
        let runner = BinRunner::new(&args.bin_dir);
        let config = Arc::new(tokio::sync::RwLock::new(AgentConfig::default()));
        let events = Arc::new(EventHub::new());
        let logs = LogRing::new();
        let modem = Arc::new(ModemService::new(
            sock,
            runner.clone(),
            args.data_dir.clone(),
            logs.clone(),
        ));
        let sysfs = Arc::new(SysfsAdapter::new(&args.sysfs_root));
        let net = Arc::new(NetManager::new(
            &args,
            Arc::clone(&config),
            runner.clone(),
            logs.clone(),
        ));
        let esim = Arc::new(EsimService::new(
            modem.rild_client(),
            runner.clone(),
            linklan_agent::esim::EsimConfig {
                data_dir: args.data_dir.clone(),
                ca_der: None,
                smdp_url: None,
            },
            Arc::clone(&events),
            logs.clone(),
        ));
        let rf_history = Arc::new(TelemetryHistoryStore::new(&args.data_dir));
        let services = Arc::new(ServicesManager::new(
            &args,
            Arc::clone(&config),
            runner,
            Arc::clone(&events),
            Arc::clone(&sysfs),
            logs.clone(),
        ));
        let shutdown = ShutdownController::new();

        let handles = spawn_telemetry_poller(
            TelemetryPollerDeps {
                events: Arc::clone(&events),
                rf_history,
                modem,
                esim,
                sysfs,
                net,
                services,
                logs,
            },
            shutdown.signal(),
        );

        let (mut sub, _) = events.subscribe(None);
        let mut telemetry_count = 0usize;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(2500);
        while telemetry_count < 2 {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for >= 2 Telemetry frames"
            );
            if let Ok(Ok(seq)) = tokio::time::timeout(rem, sub.rx.recv()).await {
                if matches!(seq.event, SseEvent::Telemetry(_)) {
                    telemetry_count += 1;
                }
            }
        }

        drop(sub);
        assert_eq!(events.subscriber_count(), 0);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let samples_after_drop = events.history().samples.len();
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(
            events.history().samples.len(),
            samples_after_drop,
            "publisher must stop polling when subscriber_count returns to 0"
        );

        shutdown.trigger();
        for h in handles {
            tokio::time::timeout(Duration::from_secs(1), h)
                .await
                .expect("poller task must exit cleanly on shutdown signal")
                .unwrap();
        }
        rild_task.abort();
    }

    #[test]
    fn event_marker_tracker_detects_band_pci_ca_and_thermal_transitions() {
        let mut tr = EventMarkerTracker::default();
        let mut snap = ModemTelemetrySnapshot::default();
        snap.primary_band = "B7".into();
        snap.serving_pci = Some(101);
        snap.ca_summary = "B7 + n78".into();

        assert_eq!(tr.next_marker(&snap, None), None);

        snap.primary_band = "B3".into();
        assert_eq!(tr.next_marker(&snap, None).as_deref(), Some("band:B7->B3"));

        snap.serving_pci = Some(205);
        assert_eq!(tr.next_marker(&snap, None).as_deref(), Some("pci:101->205"));

        snap.ca_summary = "B3".into();
        assert_eq!(
            tr.next_marker(&snap, None).as_deref(),
            Some("ca:B7 + n78->B3")
        );

        snap.thermal_throttle.tx_backoff_nr_db = 4;
        assert_eq!(
            tr.next_marker(&snap, None).as_deref(),
            Some("thermal:throttle_lte0dB_nr4dB")
        );

        assert_eq!(
            tr.next_marker(&snap, Some("self_heal:L1_endc_pause".into()))
                .as_deref(),
            Some("self_heal:L1_endc_pause")
        );
    }
}
