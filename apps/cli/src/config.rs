use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::time::timeout;

use crate::error::{CliError, CliResult};

pub const DEFAULT_AGENT_PORT: u16 = 9090;
pub const DEFAULT_USB_HOST: &str = "192.168.42.1";
pub const DEFAULT_WIFI_HOST: &str = "192.168.43.1";
pub const DEFAULT_USB_URL: &str = "http://192.168.42.1:9090";
pub const DEFAULT_WIFI_URL: &str = "http://192.168.43.1:9090";
pub const DEFAULT_SIM_URL: &str = "http://127.0.0.1:19090";
pub const LAN_RACE_BUDGET_MS: u64 = 300;
pub const TAILSCALE_BUDGET_MS: u64 = 1500;
pub const DISCOVER_PROBE_TIMEOUT_MS: u64 = 1200;
pub const TAILSCALE_STATUS_TIMEOUT_MS: u64 = 800;
pub const TRANSPORT_CACHE_TTL_SECS: u64 = 60;

fn env_nonempty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn default_usb_url() -> String {
    env_nonempty("LINKLAN_USB_URL")
        .map(|u| normalize_base_url(&u))
        .unwrap_or_else(|| DEFAULT_USB_URL.to_string())
}

pub fn default_wifi_url() -> String {
    env_nonempty("LINKLAN_WIFI_URL")
        .map(|u| normalize_base_url(&u))
        .unwrap_or_else(|| DEFAULT_WIFI_URL.to_string())
}

pub fn default_tailscale_url() -> Option<String> {
    env_nonempty("LINKLAN_TAILSCALE_URL")
        .map(|u| normalize_base_url(&u))
        .or_else(|| env_nonempty("LINKLAN_TAILSCALE_HOST").map(|h| normalize_host_url(&h)))
}

fn sim_discovery_urls() -> Vec<String> {
    if let Some(env_sim) = env_nonempty("LINKLAN_SIM_URL") {
        return vec![normalize_base_url(&env_sim)];
    }
    if let Some(url) = load_sim_marker().and_then(|m| m.url) {
        return vec![normalize_base_url(&url)];
    }
    let mut urls = vec![DEFAULT_SIM_URL.to_string()];
    let loopback = format!("http://127.0.0.1:{DEFAULT_AGENT_PORT}");
    if loopback != DEFAULT_SIM_URL {
        urls.push(loopback);
    }
    urls
}

pub fn default_sim_url() -> String {
    sim_discovery_urls()
        .into_iter()
        .next()
        .unwrap_or_else(|| DEFAULT_SIM_URL.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    Usb,
    Wifi,
    Tailscale,
    Sim,
    Direct,
}

impl TransportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usb => "usb",
            Self::Wifi => "wifi",
            Self::Tailscale => "tailscale",
            Self::Sim => "sim",
            Self::Direct => "direct",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "usb" => Some(Self::Usb),
            "wifi" | "ap" | "softap" => Some(Self::Wifi),
            "tailscale" | "ts" => Some(Self::Tailscale),
            "sim" | "sim-la7" => Some(Self::Sim),
            "direct" => Some(Self::Direct),
            _ => None,
        }
    }

    pub fn is_lan(self) -> bool {
        matches!(self, Self::Usb | Self::Wifi | Self::Sim)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileConfig {
    #[serde(default = "default_transports")]
    pub transports: Vec<TransportKind>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub urls: BTreeMap<String, String>,
    #[serde(default)]
    pub tailscale_host: Option<String>,
    #[serde(default)]
    pub read_only: bool,
}

pub fn default_transports() -> Vec<TransportKind> {
    vec![
        TransportKind::Usb,
        TransportKind::Wifi,
        TransportKind::Tailscale,
    ]
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            transports: default_transports(),
            url: None,
            urls: BTreeMap::new(),
            tailscale_host: None,
            read_only: false,
        }
    }
}

impl ProfileConfig {
    pub fn sim_default() -> Self {
        Self {
            transports: vec![TransportKind::Sim],
            ..Self::default()
        }
    }

    pub fn transport_url(&self, kind: TransportKind) -> String {
        if let Some(custom) = self.urls.get(kind.as_str()) {
            return normalize_base_url(custom);
        }
        match kind {
            TransportKind::Usb => default_usb_url(),
            TransportKind::Wifi => default_wifi_url(),
            TransportKind::Tailscale => self
                .tailscale_host
                .as_deref()
                .map(normalize_host_url)
                .or_else(default_tailscale_url)
                .unwrap_or_default(),
            TransportKind::Sim => default_sim_url(),
            TransportKind::Direct => self
                .url
                .as_deref()
                .map(normalize_base_url)
                .unwrap_or_else(default_usb_url),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigFile {
    #[serde(default)]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ProfileConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialsFile {
    #[serde(default)]
    pub tokens: BTreeMap<String, StoredCredential>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredCredential {
    pub token: String,
    #[serde(default)]
    pub token_id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TransportCacheFile {
    #[serde(default)]
    entries: BTreeMap<String, CachedTransport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedTransport {
    transport: TransportKind,
    url: String,
    cached_at_unix_s: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimMarker {
    #[serde(alias = "base_url")]
    pub url: Option<String>,
    #[serde(alias = "lcd_token")]
    pub token: Option<String>,
    pub lcd_token_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedTarget {
    pub profile_name: String,
    pub base_url: String,
    pub transport: TransportKind,
    pub token: Option<String>,
    pub read_only: bool,
    pub token_source: TokenSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    Env,
    EnvFile,
    CredentialsFile,
    SimFallback,
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredTarget {
    pub transport: TransportKind,
    pub url: String,
    pub reachable: bool,
    pub status_code: Option<u16>,
    pub is_linklan: bool,
    pub rtt_ms: Option<u64>,
    pub note: Option<String>,
}

fn resolve_app_dir(
    override_env: &str,
    xdg_env: &str,
    _win_env: &str,
    _win_suffix: Option<&str>,
    unix_dotdir: &str,
) -> PathBuf {
    if let Some(explicit) = env_nonempty(override_env) {
        return PathBuf::from(explicit);
    }
    if let Some(xdg) = env_nonempty(xdg_env) {
        return PathBuf::from(xdg).join("linklan");
    }
    #[cfg(windows)]
    if let Some(win) = env_nonempty(_win_env) {
        let base = PathBuf::from(win).join("linklan");
        return match _win_suffix {
            Some(sub) => base.join(sub),
            None => base,
        };
    }
    env_nonempty("HOME")
        .or_else(|| env_nonempty("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(unix_dotdir)
        .join("linklan")
}

pub fn config_dir() -> PathBuf {
    resolve_app_dir(
        "LINKLAN_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "APPDATA",
        None,
        ".config",
    )
}

pub fn cache_dir() -> PathBuf {
    resolve_app_dir(
        "LINKLAN_CACHE_DIR",
        "XDG_CACHE_HOME",
        "LOCALAPPDATA",
        Some("cache"),
        ".cache",
    )
}

pub fn config_file_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn credentials_file_path() -> PathBuf {
    config_dir().join("credentials.json")
}

pub fn transport_cache_path() -> PathBuf {
    cache_dir().join("transport-cache.json")
}

pub fn load_config() -> CliResult<ConfigFile> {
    let path = config_file_path();
    if !path.exists() {
        return Ok(ConfigFile::default());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| CliError::Server(format!("failed to read {}: {e}", path.display())))?;
    toml::from_str(&raw)
        .map_err(|e| CliError::Usage(format!("invalid config {}: {e}", path.display())))
}

pub fn save_config(cfg: &ConfigFile) -> CliResult<()> {
    let encoded = toml::to_string_pretty(cfg)
        .map_err(|e| CliError::Server(format!("failed to serialize config: {e}")))?;
    write_atomic(&config_file_path(), encoded.as_bytes(), false)
}

pub fn load_credentials() -> CliResult<CredentialsFile> {
    let path = credentials_file_path();
    if !path.exists() {
        return Ok(CredentialsFile::default());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| CliError::Server(format!("failed to read {}: {e}", path.display())))?;
    serde_json::from_str(&raw)
        .map_err(|e| CliError::Usage(format!("invalid credentials {}: {e}", path.display())))
}

fn save_credentials(creds: &CredentialsFile) -> CliResult<PathBuf> {
    let path = credentials_file_path();
    let encoded = serde_json::to_vec_pretty(creds)
        .map_err(|e| CliError::Server(format!("failed to serialize credentials: {e}")))?;
    write_atomic(&path, &encoded, true)?;
    Ok(path)
}

pub fn save_token(
    profile: &str,
    token: &str,
    token_id: Option<String>,
    label: Option<String>,
) -> CliResult<PathBuf> {
    let mut creds = load_credentials()?;
    creds.tokens.insert(
        profile.to_string(),
        StoredCredential {
            token: token.trim().to_string(),
            token_id,
            label,
            updated_at: Some(now_unix_secs().to_string()),
        },
    );
    save_credentials(&creds)
}

pub fn remove_token(profile: &str) -> CliResult<bool> {
    let mut creds = load_credentials()?;
    let removed = creds.tokens.remove(profile).is_some();
    if removed {
        save_credentials(&creds)?;
    }
    Ok(removed)
}

pub fn effective_profile_name(cli_profile: Option<&str>, cfg: &ConfigFile) -> String {
    cli_profile
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| env_nonempty("LINKLAN_PROFILE"))
        .or_else(|| cfg.active_profile.clone().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "default".to_string())
}

pub fn effective_profile(name: &str, cfg: &ConfigFile) -> ProfileConfig {
    cfg.profiles.get(name).cloned().unwrap_or_else(|| {
        if name == "sim" {
            ProfileConfig::sim_default()
        } else {
            ProfileConfig::default()
        }
    })
}

pub fn resolve_token(profile_name: &str) -> CliResult<(Option<String>, TokenSource)> {
    if let Some(tok) = env_nonempty("LINKLAN_TOKEN") {
        return Ok((Some(tok), TokenSource::Env));
    }
    if let Some(tok_file) = env_nonempty("LINKLAN_TOKEN_FILE") {
        let contents = fs::read_to_string(&tok_file).map_err(|e| {
            CliError::Auth(format!(
                "failed to read LINKLAN_TOKEN_FILE '{tok_file}': {e}"
            ))
        })?;
        if !contents.trim().is_empty() {
            return Ok((Some(contents.trim().to_string()), TokenSource::EnvFile));
        }
    }
    if let Some(entry) = load_credentials()?.tokens.get(profile_name) {
        if !entry.token.trim().is_empty() {
            return Ok((Some(entry.token.clone()), TokenSource::CredentialsFile));
        }
    }
    if profile_name == "sim" {
        if let Some(marker) = load_sim_marker() {
            let tok = marker.token.filter(|s| !s.trim().is_empty()).or_else(|| {
                marker
                    .lcd_token_path
                    .and_then(|p| fs::read_to_string(p).ok())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });
            if let Some(t) = tok {
                return Ok((Some(t), TokenSource::SimFallback));
            }
        }
    }
    Ok((None, TokenSource::None))
}

pub async fn resolve_target(
    cli_url: Option<&str>,
    cli_profile: Option<&str>,
    bypass_cache: bool,
) -> CliResult<ResolvedTarget> {
    let cfg = load_config()?;
    let profile_name = effective_profile_name(cli_profile, &cfg);
    let profile = effective_profile(&profile_name, &cfg);
    let (token, token_source) = resolve_token(&profile_name)?;

    let finish = |transport, base_url| ResolvedTarget {
        profile_name: profile_name.clone(),
        base_url,
        transport,
        token: token.clone(),
        read_only: profile.read_only,
        token_source,
    };

    if let Some(url) = cli_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| env_nonempty("LINKLAN_URL"))
        .or_else(|| profile.url.clone())
    {
        let base_url = normalize_base_url(&url);
        let transport = infer_transport_from_url(&base_url);
        return Ok(finish(transport, base_url));
    }

    if profile.transports.len() == 1 {
        let transport = profile.transports[0];
        let base_url = profile.transport_url(transport);
        if base_url.is_empty() {
            return Err(CliError::Usage(
                "no Tailscale URL/host configured; set LINKLAN_TAILSCALE_URL, LINKLAN_TAILSCALE_HOST, or tailscale_host in your profile".into(),
            ));
        }
        return Ok(finish(transport, base_url));
    }

    if !bypass_cache {
        if let Some((transport, url)) = read_cached_transport(&profile_name) {
            return Ok(finish(transport, url));
        }
    }

    let (transport, base_url) = race_transports(&profile).await;
    write_cached_transport(&profile_name, transport, &base_url);
    Ok(finish(transport, base_url))
}

async fn race_transports(profile: &ProfileConfig) -> (TransportKind, String) {
    let (lan, wan): (Vec<_>, Vec<_>) = profile
        .transports
        .iter()
        .copied()
        .map(|t| (t, profile.transport_url(t)))
        .filter(|(_, url)| !url.is_empty())
        .partition(|(t, _)| t.is_lan());

    if let Some(w) = probe_first_winner(&lan, Duration::from_millis(LAN_RACE_BUDGET_MS)).await {
        return w;
    }
    if !wan.is_empty() {
        let mut combined = wan;
        combined.extend(lan);
        if let Some(w) =
            probe_first_winner(&combined, Duration::from_millis(TAILSCALE_BUDGET_MS)).await
        {
            return w;
        }
    }
    let fallback = profile
        .transports
        .iter()
        .copied()
        .find(|&t| !profile.transport_url(t).is_empty())
        .unwrap_or(TransportKind::Usb);
    (fallback, profile.transport_url(fallback))
}

async fn probe_first_winner(
    candidates: &[(TransportKind, String)],
    budget: Duration,
) -> Option<(TransportKind, String)> {
    if candidates.is_empty() {
        return None;
    }
    let http = probe_http_client(budget);
    let mut set = tokio::task::JoinSet::new();
    for (kind, url) in candidates.iter().cloned() {
        let client = http.clone();
        set.spawn(async move {
            probe_health_endpoint(&client, &url)
                .await
                .map(|_| (kind, url))
        });
    }
    let deadline = tokio::time::Instant::now() + budget;
    while let Ok(Some(res)) = timeout(
        deadline.saturating_duration_since(tokio::time::Instant::now()),
        set.join_next(),
    )
    .await
    {
        if let Ok(Some(winner)) = res {
            set.abort_all();
            return Some(winner);
        }
    }
    set.abort_all();
    None
}

pub async fn discover_targets() -> Vec<DiscoveredTarget> {
    let mut candidates = vec![
        (TransportKind::Usb, default_usb_url()),
        (TransportKind::Wifi, default_wifi_url()),
    ];
    candidates.extend(
        sim_discovery_urls()
            .into_iter()
            .map(|u| (TransportKind::Sim, u)),
    );
    candidates.extend(
        discover_tailscale_peer_urls()
            .await
            .into_iter()
            .map(|u| (TransportKind::Tailscale, u)),
    );

    let http = probe_http_client(Duration::from_millis(DISCOVER_PROBE_TIMEOUT_MS));
    let handles: Vec<_> = candidates
        .into_iter()
        .map(|(transport, url)| {
            let client = http.clone();
            tokio::spawn(async move {
                let start = tokio::time::Instant::now();
                match probe_health_endpoint(&client, &url).await {
                    Some((status, is_linklan, note)) => DiscoveredTarget {
                        transport,
                        url,
                        reachable: true,
                        status_code: Some(status),
                        is_linklan,
                        rtt_ms: Some(start.elapsed().as_millis() as u64),
                        note,
                    },
                    None => DiscoveredTarget {
                        transport,
                        url,
                        reachable: false,
                        status_code: None,
                        is_linklan: false,
                        rtt_ms: None,
                        note: None,
                    },
                }
            })
        })
        .collect();

    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(item) = h.await {
            out.push(item);
        }
    }
    out
}

async fn discover_tailscale_peer_urls() -> Vec<String> {
    let mut urls = Vec::new();
    let out = timeout(
        Duration::from_millis(TAILSCALE_STATUS_TIMEOUT_MS),
        tokio::process::Command::new("tailscale")
            .args(["status", "--json"])
            .output(),
    )
    .await;
    if let Ok(Ok(output)) = out {
        if output.status.success() {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                if let Some(peers) = val.get("Peer").and_then(|v| v.as_object()) {
                    for peer in peers.values() {
                        let host = peer
                            .get("HostName")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !host.contains("la7") && !host.contains("linklan") {
                            continue;
                        }
                        if let Some(ip) = peer
                            .get("TailscaleIPs")
                            .and_then(|v| v.as_array())
                            .and_then(|a| a.first())
                            .and_then(|v| v.as_str())
                        {
                            urls.push(format!("http://{ip}:{DEFAULT_AGENT_PORT}"));
                        }
                        let dns = peer
                            .get("DNSName")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim_end_matches('.');
                        if !dns.is_empty() {
                            urls.push(format!("http://{dns}:{DEFAULT_AGENT_PORT}"));
                        }
                    }
                }
            }
        }
    }
    if let Some(custom) = default_tailscale_url() {
        if !urls.contains(&custom) {
            urls.push(custom);
        }
    }
    urls
}

async fn probe_health_endpoint(
    client: &reqwest::Client,
    base_url: &str,
) -> Option<(u16, bool, Option<String>)> {
    let url = format!("{}/api/health", base_url.trim_end_matches('/'));
    let resp = client.get(&url).send().await.ok()?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if status == 421 {
        return Some((
            status,
            true,
            Some("421 Misdirected Request (Host allowlist rejected hostname; try Tailscale IP or set tailscale_magic_dns_suffix)".into()),
        ));
    }
    let is_linklan = match status {
        200 => serde_json::from_str::<linklan_types::HealthStatus>(&text).is_ok(),
        401 => serde_json::from_str::<linklan_types::ApiError>(&text).is_ok(),
        _ => false,
    };
    let note = (status == 401 && is_linklan).then(|| "auth required".to_string());
    Some((status, is_linklan, note))
}

fn probe_http_client(timeout_dur: Duration) -> reqwest::Client {
    crate::client::ensure_rustls_provider();
    reqwest::Client::builder()
        .timeout(timeout_dur)
        .connect_timeout(timeout_dur)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

pub fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

fn normalize_host_url(host: &str) -> String {
    let trimmed = host.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.contains(':') {
        format!("http://{trimmed}")
    } else {
        format!("http://{trimmed}:{DEFAULT_AGENT_PORT}")
    }
}

pub fn infer_transport_from_url(url: &str) -> TransportKind {
    let Ok(parsed) = url::Url::parse(url) else {
        return TransportKind::Direct;
    };
    match parsed.host_str() {
        Some(DEFAULT_USB_HOST) => TransportKind::Usb,
        Some(DEFAULT_WIFI_HOST) => TransportKind::Wifi,
        Some("127.0.0.1" | "localhost" | "::1") => TransportKind::Sim,
        Some(h) if h.starts_with("100.") || h.ends_with(".ts.net") || h.contains(".ts.") => {
            TransportKind::Tailscale
        }
        _ => TransportKind::Direct,
    }
}

pub fn load_sim_marker() -> Option<SimMarker> {
    let mut dir = env::current_dir().ok()?;
    for _ in 0..5 {
        let candidate = dir.join(".linklan-sim.json");
        if let Ok(raw) = fs::read_to_string(&candidate) {
            if let Ok(parsed) = serde_json::from_str::<SimMarker>(&raw) {
                return Some(parsed);
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn read_cached_transport(profile: &str) -> Option<(TransportKind, String)> {
    let raw = fs::read_to_string(transport_cache_path()).ok()?;
    let cache: TransportCacheFile = serde_json::from_str(&raw).ok()?;
    let entry = cache.entries.get(profile)?;
    (now_unix_secs().saturating_sub(entry.cached_at_unix_s) <= TRANSPORT_CACHE_TTL_SECS)
        .then(|| (entry.transport, entry.url.clone()))
}

fn mutate_transport_cache(f: impl FnOnce(&mut TransportCacheFile) -> bool) {
    let path = transport_cache_path();
    let mut cache: TransportCacheFile = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if f(&mut cache) {
        if let Ok(bytes) = serde_json::to_vec_pretty(&cache) {
            let _ = write_atomic(&path, &bytes, false);
        }
    }
}

pub fn write_cached_transport(profile: &str, transport: TransportKind, url: &str) {
    mutate_transport_cache(|cache| {
        cache.entries.insert(
            profile.to_string(),
            CachedTransport {
                transport,
                url: url.to_string(),
                cached_at_unix_s: now_unix_secs(),
            },
        );
        true
    });
}

pub fn clear_cached_transport(profile: &str) {
    mutate_transport_cache(|cache| cache.entries.remove(profile).is_some());
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn write_atomic(path: &Path, data: &[u8], secret: bool) -> CliResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            CliError::Server(format!("failed to create dir {}: {e}", parent.display()))
        })?;
        #[cfg(unix)]
        if secret {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mode = if secret { 0o600 } else { 0o644 };
        let mut f = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(mode)
            .open(&tmp)
            .map_err(|e| CliError::Server(format!("failed to create {}: {e}", tmp.display())))?;
        f.write_all(data)
            .map_err(|e| CliError::Server(format!("failed to write {}: {e}", tmp.display())))?;
        f.sync_all().ok();
    }
    #[cfg(not(unix))]
    {
        let _ = secret;
        fs::write(&tmp, data)
            .map_err(|e| CliError::Server(format!("failed to write {}: {e}", tmp.display())))?;
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        CliError::Server(format!("failed to rename to {}: {e}", path.display()))
    })
}
