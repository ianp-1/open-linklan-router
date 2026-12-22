use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use crate::shim_exec::BinRunner;
use crate::types::{EthernetRole, WanHealth, WanMode, WanProbeConfig, WanSource};

use super::captive::{fetch_connectivity, ConnectivitySnapshot};
use super::policy::{ProbeOutcomeKind, WanPolicyState};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Returns `true` when cellular is the sole healthy, non-captive, non-failover uplink and no
/// backup WAN (Ethernet WAN or Wi-Fi STA) is connected or configured as an active failover target.
///
/// In this state periodic external TCP probes (`1.1.1.1:443` / `9.9.9.9:443`) are paused so the
/// 5G/LTE modem can settle into RRC_IDLE / DRX instead of waking every 15s.
pub fn is_sole_cellular_idle(state: &WanPolicyState) -> bool {
    if state.active_wan != Some(WanSource::Cellular) || !state.cellular.link_up {
        return false;
    }
    if state.cellular.health != WanHealth::Healthy || state.cellular.captive {
        return false;
    }
    if state.is_active_captive()
        || state.assist_expires_boot_s.is_some()
        || state.doh_captive_bypass
    {
        return false;
    }
    if state.failover_active() || state.cooldown_until_boot_s.is_some() {
        return false;
    }
    if state.cellular.fail_streak > 0
        || state.cellular.ok_streak > 0
        || state.cellular.quality_degraded
        || state.cellular.quality_fail_streak > 0
        || state.cellular.quality_ok_streak > 0
    {
        return false;
    }
    let eth_backup = state.is_source_allowed(WanSource::Ethernet)
        && (state.eth_plugged || state.ethernet.link_up);
    let wifi_backup = state.is_source_allowed(WanSource::Wifi)
        && (state.wifi.link_up
            || state.manual_scan
            || (state.wlan0_enabled && state.wifi_saved)
            || (state.mode == WanMode::AutoFailover
                && state.auto_join_saved_wifi
                && state.wifi_saved));
    !eth_backup && !wifi_backup
}

/// Decides whether `source` should execute an active external probe on this refresh cycle.
///
/// Explicit refreshes (`explicit == true`) and non-cellular sources always probe when their link
/// is up. Periodic cellular probes pause while [`is_sole_cellular_idle`] holds.
pub fn should_run_active_probe(state: &WanPolicyState, source: WanSource, explicit: bool) -> bool {
    let active_ok = match source {
        WanSource::Ethernet => state.ethernet_role == EthernetRole::Wan && state.ethernet.link_up,
        WanSource::Wifi => state.wlan0_enabled && state.wifi.link_up,
        WanSource::Cellular => state.cellular.link_up,
    };
    if !active_ok {
        return false;
    }
    if explicit || source != WanSource::Cellular {
        return true;
    }
    !is_sole_cellular_idle(state)
}

pub fn resolved_probe_targets(cfg: &WanProbeConfig) -> (Vec<SocketAddr>, Duration) {
    let mut targets: Vec<SocketAddr> = cfg
        .targets
        .iter()
        .filter_map(|raw| raw.trim().parse::<SocketAddrV4>().ok())
        .filter(|addr| addr.port() > 0)
        .map(SocketAddr::V4)
        .collect();
    if targets.is_empty() {
        targets = vec![
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 443)),
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(9, 9, 9, 9), 443)),
        ];
    }
    let timeout = Duration::from_millis(u64::from(cfg.timeout_ms.clamp(
        WanProbeConfig::MIN_TIMEOUT_MS,
        WanProbeConfig::MAX_TIMEOUT_MS,
    )));
    (targets, timeout)
}

pub trait WanProber: Send + Sync {
    fn probe<'a>(&'a self, source: WanSource, iface: &'a str) -> BoxFuture<'a, ProbeOutcomeKind>;

    fn probe_with_connectivity<'a>(
        &'a self,
        source: WanSource,
        iface: &'a str,
        _connectivity: Option<&'a ConnectivitySnapshot>,
    ) -> BoxFuture<'a, ProbeOutcomeKind> {
        self.probe(source, iface)
    }
}

pub fn default_prober(
    runner: BinRunner,
    data_dir: PathBuf,
    probe_config: Arc<StdRwLock<WanProbeConfig>>,
) -> Arc<dyn WanProber> {
    if runner.bin_dir() == std::path::Path::new("/system/bin") {
        Arc::new(DeviceWanProber {
            runner,
            data_dir,
            probe_config,
        })
    } else {
        Arc::new(ConnectivityWanProber { runner, data_dir })
    }
}

/// Deterministic prober for `sim-la7` and unit tests: consults `ACTION_GET_CONNECTIVITY` /
/// `dumpsys connectivity` so tests never touch external networks.
#[derive(Clone)]
pub struct ConnectivityWanProber {
    runner: BinRunner,
    data_dir: PathBuf,
}

impl ConnectivityWanProber {
    pub fn new(runner: BinRunner, data_dir: PathBuf) -> Self {
        Self { runner, data_dir }
    }

    pub fn probe_from_snapshot(snap: &ConnectivitySnapshot, iface: &str) -> ProbeOutcomeKind {
        let Some(net) = snap.find_iface(iface) else {
            return ProbeOutcomeKind::NoInternet;
        };
        if net.captive_portal {
            ProbeOutcomeKind::CaptivePortal {
                url: net.portal_url.clone(),
            }
        } else if net.validated {
            ProbeOutcomeKind::Reachable { rtt_ms: 15 }
        } else {
            ProbeOutcomeKind::NoInternet
        }
    }
}

impl WanProber for ConnectivityWanProber {
    fn probe<'a>(&'a self, source: WanSource, iface: &'a str) -> BoxFuture<'a, ProbeOutcomeKind> {
        self.probe_with_connectivity(source, iface, None)
    }

    fn probe_with_connectivity<'a>(
        &'a self,
        _source: WanSource,
        iface: &'a str,
        connectivity: Option<&'a ConnectivitySnapshot>,
    ) -> BoxFuture<'a, ProbeOutcomeKind> {
        if let Some(snap) = connectivity {
            let outcome = Self::probe_from_snapshot(snap, iface);
            return Box::pin(std::future::ready(outcome));
        }
        let iface = iface.to_string();
        Box::pin(async move {
            let snap = fetch_connectivity(&self.runner, &self.data_dir).await;
            Self::probe_from_snapshot(&snap, &iface)
        })
    }
}

/// Hardware prober for LA7-5G: checks Android connectivity captive flags and performs an
/// interface-bound (`SO_BINDTODEVICE`) TCP probe on Linux without crossing interfaces.
#[derive(Clone)]
pub struct DeviceWanProber {
    runner: BinRunner,
    data_dir: PathBuf,
    probe_config: Arc<StdRwLock<WanProbeConfig>>,
}

impl DeviceWanProber {
    fn captive_from_snapshot(snap: &ConnectivitySnapshot, iface: &str) -> Option<ProbeOutcomeKind> {
        let net = snap.find_iface(iface)?;
        net.captive_portal.then(|| ProbeOutcomeKind::CaptivePortal {
            url: net.portal_url.clone(),
        })
    }

    fn current_targets_and_timeout(&self) -> (Vec<SocketAddr>, Duration) {
        let cfg = self
            .probe_config
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        resolved_probe_targets(&cfg)
    }
}

impl WanProber for DeviceWanProber {
    fn probe<'a>(&'a self, source: WanSource, iface: &'a str) -> BoxFuture<'a, ProbeOutcomeKind> {
        self.probe_with_connectivity(source, iface, None)
    }

    fn probe_with_connectivity<'a>(
        &'a self,
        _source: WanSource,
        iface: &'a str,
        connectivity: Option<&'a ConnectivitySnapshot>,
    ) -> BoxFuture<'a, ProbeOutcomeKind> {
        let iface = iface.to_string();
        let (targets, timeout) = self.current_targets_and_timeout();
        Box::pin(async move {
            let owned;
            let snap = match connectivity {
                Some(s) => s,
                None => {
                    owned = fetch_connectivity(&self.runner, &self.data_dir).await;
                    &owned
                }
            };
            if let Some(captive) = Self::captive_from_snapshot(snap, &iface) {
                return captive;
            }
            probe_bound_tcp(&iface, &targets, timeout).await
        })
    }
}

#[cfg(target_os = "linux")]
async fn probe_bound_tcp(
    iface: &str,
    targets: &[SocketAddr],
    timeout: Duration,
) -> ProbeOutcomeKind {
    use std::time::Instant;

    for &target in targets {
        let started = Instant::now();
        if tcp_connect_bound_iface(iface, target, timeout).await {
            let rtt_ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
            return ProbeOutcomeKind::Reachable { rtt_ms };
        }
    }
    ProbeOutcomeKind::NoInternet
}

#[cfg(not(target_os = "linux"))]
async fn probe_bound_tcp(
    _iface: &str,
    _targets: &[SocketAddr],
    _timeout: Duration,
) -> ProbeOutcomeKind {
    ProbeOutcomeKind::NoInternet
}

#[cfg(target_os = "linux")]
async fn tcp_connect_bound_iface(
    iface: &str,
    addr: std::net::SocketAddr,
    timeout: Duration,
) -> bool {
    use std::os::unix::io::FromRawFd;

    let std_stream = match open_bound_nonblocking_tcp(iface, addr) {
        Some(fd) => {
            // SAFETY: `open_bound_nonblocking_tcp` returns a freshly created, uniquely owned fd.
            unsafe { std::net::TcpStream::from_raw_fd(fd) }
        }
        None => return false,
    };

    let Ok(sock) = tokio::net::TcpStream::from_std(std_stream) else {
        return false;
    };
    tokio::time::timeout(timeout, sock.writable())
        .await
        .is_ok_and(|res| {
            res.is_ok() && sock.take_error().ok().flatten().is_none() && sock.peer_addr().is_ok()
        })
}

#[cfg(target_os = "linux")]
fn open_bound_nonblocking_tcp(iface: &str, addr: std::net::SocketAddr) -> Option<i32> {
    use std::ffi::CString;

    let c_iface = CString::new(iface).ok()?;
    let (domain, sockaddr_bytes): (i32, Vec<u8>) = match addr {
        std::net::SocketAddr::V4(v4) => {
            let sa = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: v4.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(v4.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            // SAFETY: `sa` is initialized POD of exact size `sockaddr_in`.
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    (&sa as *const libc::sockaddr_in).cast::<u8>(),
                    std::mem::size_of::<libc::sockaddr_in>(),
                )
                .to_vec()
            };
            (libc::AF_INET, bytes)
        }
        std::net::SocketAddr::V6(_) => return None,
    };

    // SAFETY: valid POSIX socket + setsockopt + connect calls; fd closed on any failure.
    unsafe {
        let fd = libc::socket(
            domain,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        );
        if fd < 0 {
            return None;
        }
        let iface_bytes = c_iface.as_bytes_with_nul();
        let rc_bind = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            iface_bytes.as_ptr().cast(),
            iface_bytes.len() as libc::socklen_t,
        );
        if rc_bind != 0 {
            libc::close(fd);
            return None;
        }
        let rc_conn = libc::connect(
            fd,
            sockaddr_bytes.as_ptr().cast::<libc::sockaddr>(),
            sockaddr_bytes.len() as libc::socklen_t,
        );
        if rc_conn == 0 {
            return Some(fd);
        }
        let err = std::io::Error::last_os_error().raw_os_error();
        if err == Some(libc::EINPROGRESS) {
            return Some(fd);
        }
        libc::close(fd);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn connectivity_prober_reports_reachable_captive_and_no_internet() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let dumpsys = r#"#!/bin/sh
cat <<'EOF'
Active default network: 101
NetworkAgentInfo{ ni{[type: WIFI[]]}  network{101}  lp{{InterfaceName: wlan0 DnsAddresses: [ /192.0.2.53 ]}}  nc{[ Transports: WIFI Capabilities: INTERNET&CAPTIVE_PORTAL ]}  Score{60} RedirectUrl: http://portal.example.net/login }
NetworkAgentInfo{ ni{[type: MOBILE[LTE]]}  network{102}  lp{{InterfaceName: ccmni0 DnsAddresses: [ /192.0.2.10 ]}}  nc{[ Transports: CELLULAR Capabilities: INTERNET ]}  Score{50} }
NetworkAgentInfo{ ni{[type: ETHERNET[]]}  network{103}  lp{{InterfaceName: eth0 DnsAddresses: [ /198.51.100.1 ]}}  nc{[ Transports: ETHERNET Capabilities: INTERNET&VALIDATED ]}  Score{70} }
EOF
"#;
        crate::test_support::write_sh_stubs(&bin, &[("dumpsys", dumpsys)]);
        let prober = ConnectivityWanProber::new(BinRunner::new(&bin), dir.path().to_path_buf());

        assert_eq!(
            prober.probe(WanSource::Wifi, "wlan0").await,
            ProbeOutcomeKind::CaptivePortal {
                url: Some("http://portal.example.net/login".into())
            }
        );
        assert_eq!(
            prober.probe(WanSource::Cellular, "ccmni0").await,
            ProbeOutcomeKind::NoInternet
        );
        assert_eq!(
            prober.probe(WanSource::Ethernet, "eth0").await,
            ProbeOutcomeKind::Reachable { rtt_ms: 15 }
        );
        assert_eq!(
            prober.probe(WanSource::Cellular, "ccmni1").await,
            ProbeOutcomeKind::NoInternet
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn connectivity_prober_reuses_snapshot_without_spawning() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let calls = dir.path().join("calls.log");
        let dumpsys = format!(
            "#!/bin/sh\necho called >> \"{}\"\nexit 1\n",
            calls.display()
        );
        crate::test_support::write_sh_stubs(&bin, &[("dumpsys", &dumpsys)]);
        let prober = ConnectivityWanProber::new(BinRunner::new(&bin), dir.path().to_path_buf());
        let snap = super::super::captive::ConnectivitySnapshot {
            active_iface: Some("eth0".into()),
            networks: vec![super::super::captive::ConnectivityNetwork {
                iface: "eth0".into(),
                validated: true,
                ..Default::default()
            }],
        };

        assert_eq!(
            prober
                .probe_with_connectivity(WanSource::Ethernet, "eth0", Some(&snap))
                .await,
            ProbeOutcomeKind::Reachable { rtt_ms: 15 }
        );
        assert!(
            !calls.exists(),
            "probe_with_connectivity(Some) must not spawn dumpsys/am"
        );
    }

    #[test]
    fn resolved_probe_targets_uses_shared_config_and_clamps_fallbacks() {
        let cfg = WanProbeConfig {
            targets: vec!["8.8.8.8:443".into(), "bad".into(), "1.0.0.1:0".into()],
            interval_s: 20,
            timeout_ms: 1200,
            fail_threshold: 2,
            recover_threshold: 1,
            ..WanProbeConfig::default()
        };
        let (targets, timeout) = resolved_probe_targets(&cfg);
        assert_eq!(targets, vec!["8.8.8.8:443".parse::<SocketAddr>().unwrap()]);
        assert_eq!(timeout, Duration::from_millis(1200));

        let shared = Arc::new(StdRwLock::new(WanProbeConfig {
            targets: vec![],
            timeout_ms: 50,
            ..WanProbeConfig::default()
        }));
        let prober = DeviceWanProber {
            runner: BinRunner::new("/nonexistent"),
            data_dir: PathBuf::from("/nonexistent"),
            probe_config: Arc::clone(&shared),
        };
        let (fallback, clamped) = prober.current_targets_and_timeout();
        assert_eq!(fallback.len(), 2);
        assert_eq!(clamped, Duration::from_millis(500));

        *shared.write().unwrap() = WanProbeConfig {
            targets: vec!["9.9.9.10:53".into()],
            timeout_ms: 25_000,
            ..WanProbeConfig::default()
        };
        let (updated, updated_timeout) = prober.current_targets_and_timeout();
        assert_eq!(updated, vec!["9.9.9.10:53".parse::<SocketAddr>().unwrap()]);
        assert_eq!(updated_timeout, Duration::from_millis(10_000));
    }

    fn healthy_sole_cellular_state() -> WanPolicyState {
        let mut st = WanPolicyState::from_config(&crate::types::WanConfig::default());
        st.cellular.link_up = true;
        st.cellular.health = WanHealth::Healthy;
        st.active_wan = Some(WanSource::Cellular);
        st
    }

    #[test]
    fn sole_cellular_idle_pauses_periodic_probes_and_keeps_explicit_or_multi_wan_active() {
        let base = healthy_sole_cellular_state();
        assert!(is_sole_cellular_idle(&base));
        assert!(!should_run_active_probe(&base, WanSource::Cellular, false));
        assert!(should_run_active_probe(&base, WanSource::Cellular, true));

        // Ethernet in LAN tether mode is not a WAN failover target, so probing stays paused.
        let mut eth_lan = base.clone();
        eth_lan.ethernet_role = EthernetRole::LanTether;
        eth_lan.eth_plugged = true;
        assert!(is_sole_cellular_idle(&eth_lan));
        assert!(!should_run_active_probe(
            &eth_lan,
            WanSource::Cellular,
            false
        ));

        // CellularOnly mode ignores plugged Ethernet and saved Wi-Fi as failover targets.
        let mut cell_only = base.clone();
        cell_only.mode = WanMode::CellularOnly;
        cell_only.eth_plugged = true;
        cell_only.wifi_saved = true;
        assert!(is_sole_cellular_idle(&cell_only));

        // Plugged Ethernet WAN enables multi-WAN probing.
        let mut eth_wan = base.clone();
        eth_wan.eth_plugged = true;
        assert!(!is_sole_cellular_idle(&eth_wan));
        assert!(should_run_active_probe(
            &eth_wan,
            WanSource::Cellular,
            false
        ));

        // Saved Wi-Fi with auto_join in AutoFailover acts as failover target -> keep probing.
        let mut wifi_backup = base.clone();
        wifi_backup.wifi_saved = true;
        wifi_backup.auto_join_saved_wifi = true;
        assert!(!is_sole_cellular_idle(&wifi_backup));
        assert!(should_run_active_probe(
            &wifi_backup,
            WanSource::Cellular,
            false
        ));

        // Saved Wi-Fi with auto_join disabled and link down is not an active failover target.
        let mut wifi_disabled = base.clone();
        wifi_disabled.wifi_saved = true;
        wifi_disabled.auto_join_saved_wifi = false;
        assert!(is_sole_cellular_idle(&wifi_disabled));

        // Failover active (higher-priority Ethernet preferred) -> keep probing.
        let mut failover = base.clone();
        failover.priority = [WanSource::Ethernet, WanSource::Cellular, WanSource::Wifi];
        assert!(failover.failover_active());
        assert!(!is_sole_cellular_idle(&failover));
        assert!(should_run_active_probe(
            &failover,
            WanSource::Cellular,
            false
        ));

        // Cooldown / recovery / unhealthy / captive portal -> keep probing.
        let mut cooldown = base.clone();
        cooldown.cooldown_until_boot_s = Some(100);
        assert!(!is_sole_cellular_idle(&cooldown));

        let mut recovering = base.clone();
        recovering.cellular.health = WanHealth::NoInternet;
        assert!(!is_sole_cellular_idle(&recovering));

        let mut fail_streak = base.clone();
        fail_streak.cellular.fail_streak = 1;
        assert!(!is_sole_cellular_idle(&fail_streak));

        let mut degraded = base.clone();
        degraded.cellular.quality_degraded = true;
        assert!(!is_sole_cellular_idle(&degraded));

        let mut captive = base.clone();
        captive.cellular.captive = true;
        assert!(!is_sole_cellular_idle(&captive));

        let mut captive_assist = base;
        captive_assist.assist_expires_boot_s = Some(500);
        assert!(!is_sole_cellular_idle(&captive_assist));
    }
}
