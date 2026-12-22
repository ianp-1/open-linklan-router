use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::net_plane::{
    validate_owner_id, ClientRouteEntry, VpnBackend, VpnStatus, WireGuardBackend, WireGuardConfig,
    WG_BYPASS_FWMARK, WG_BYPASS_PREF, WG_DEFAULT_ID, WG_DEFAULT_IFACE,
};
use crate::types::{
    ClientRouteRequest, ClientVpnPolicyEntry, ClientVpnPolicyRequest, VpnKillSwitchRequest,
    VpnListResponse, WireGuardConfigStatus, WireGuardImportConfRequest, WireGuardProfileSummary,
    WireGuardProfileUpsertRequest, WireGuardProfilesResponse, WireGuardUpdateRequest,
};

use super::auth::Authed;
use super::HttpContext;

const DEFAULT_WG_MTU: u16 = 1420;
const WG_PROFILES_STORE_KEY: &str = "wireguard-profiles";

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct StoredWireGuardConfig {
    enabled: bool,
    auto_start: bool,
    endpoint: String,
    interface_address: String,
    peer_public_key: String,
    private_key: Option<String>,
    preshared_key: Option<String>,
    allowed_ips: Vec<String>,
    mtu: Option<u16>,
    persistent_keepalive: Option<u16>,
    active_profile_id: Option<String>,
}

impl fmt::Debug for StoredWireGuardConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredWireGuardConfig")
            .field("enabled", &self.enabled)
            .field("auto_start", &self.auto_start)
            .field("endpoint", &self.endpoint)
            .field("interface_address", &self.interface_address)
            .field("peer_public_key", &self.peer_public_key)
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "preshared_key",
                &self.preshared_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("allowed_ips", &self.allowed_ips)
            .field("mtu", &self.mtu)
            .field("persistent_keepalive", &self.persistent_keepalive)
            .field("active_profile_id", &self.active_profile_id)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredWireGuardProfile {
    id: String,
    name: String,
    endpoint: String,
    interface_address: String,
    peer_public_key: String,
    private_key: String,
    #[serde(default)]
    preshared_key: Option<String>,
    allowed_ips: Vec<String>,
    #[serde(default)]
    dns: Vec<String>,
    mtu: u16,
    #[serde(default)]
    persistent_keepalive: Option<u16>,
}

impl fmt::Debug for StoredWireGuardProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredWireGuardProfile")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("endpoint", &self.endpoint)
            .field("private_key", &"[REDACTED]")
            .field(
                "preshared_key",
                &self.preshared_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct StoredWireGuardProfiles {
    active_profile_id: Option<String>,
    profiles: Vec<StoredWireGuardProfile>,
}

impl StoredWireGuardProfile {
    fn to_wg_config(&self) -> WireGuardConfig {
        WireGuardConfig {
            interface_name: WG_DEFAULT_IFACE.to_string(),
            private_key: self.private_key.clone(),
            addresses: vec![self.interface_address.clone()],
            dns: self.dns.clone(),
            mtu: self.mtu,
            peer_public_key: self.peer_public_key.clone(),
            preshared_key: self.preshared_key.clone().filter(|k| !k.is_empty()),
            endpoint: self.endpoint.clone(),
            allowed_ips: self.allowed_ips.clone(),
            persistent_keepalive: self.persistent_keepalive,
        }
    }

    fn to_stored_active(&self) -> StoredWireGuardConfig {
        StoredWireGuardConfig {
            enabled: true,
            auto_start: false,
            endpoint: self.endpoint.clone(),
            interface_address: self.interface_address.clone(),
            peer_public_key: self.peer_public_key.clone(),
            private_key: Some(self.private_key.clone()),
            preshared_key: self.preshared_key.clone(),
            allowed_ips: self.allowed_ips.clone(),
            mtu: Some(self.mtu),
            persistent_keepalive: self.persistent_keepalive,
            active_profile_id: Some(self.id.clone()),
        }
    }

    fn to_summary(&self, active_id: Option<&str>) -> WireGuardProfileSummary {
        WireGuardProfileSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            active: active_id == Some(self.id.as_str()),
            endpoint: self.endpoint.clone(),
            interface_address: self.interface_address.clone(),
            peer_public_key: self.peer_public_key.clone(),
            allowed_ips: self.allowed_ips.clone(),
            dns: self.dns.clone(),
            mtu: self.mtu,
            persistent_keepalive: self.persistent_keepalive,
            private_key_configured: !self.private_key.is_empty(),
            preshared_key_configured: self.preshared_key.as_deref().is_some_and(|k| !k.is_empty()),
        }
    }
}

impl StoredWireGuardConfig {
    fn has_private_key(&self) -> bool {
        self.private_key.as_deref().is_some_and(|k| !k.is_empty())
    }

    fn has_preshared_key(&self) -> bool {
        self.preshared_key.as_deref().is_some_and(|k| !k.is_empty())
    }

    fn is_configured(&self) -> bool {
        self.has_private_key()
            && !self.endpoint.is_empty()
            && !self.interface_address.is_empty()
            && !self.peer_public_key.is_empty()
            && !self.allowed_ips.is_empty()
    }

    fn to_wg_config(&self) -> AppResult<WireGuardConfig> {
        let private_key = self
            .private_key
            .clone()
            .filter(|k| !k.is_empty())
            .ok_or_else(|| AppError::bad_request("wireguard private_key is not configured"))?;
        Ok(WireGuardConfig {
            interface_name: WG_DEFAULT_IFACE.to_string(),
            private_key,
            addresses: vec![self.interface_address.clone()],
            dns: Vec::new(),
            mtu: self.mtu.unwrap_or(DEFAULT_WG_MTU),
            peer_public_key: self.peer_public_key.clone(),
            preshared_key: self.preshared_key.clone().filter(|k| !k.is_empty()),
            endpoint: self.endpoint.clone(),
            allowed_ips: self.allowed_ips.clone(),
            persistent_keepalive: self.persistent_keepalive,
        })
    }

    fn default_status(&self) -> VpnStatus {
        VpnStatus {
            id: WG_DEFAULT_ID.to_string(),
            kind: "wireguard".to_string(),
            running: false,
            connected: false,
            tunnel_iface: WG_DEFAULT_IFACE.to_string(),
            bypass_pref: WG_BYPASS_PREF,
            bypass_fwmark: WG_BYPASS_FWMARK.to_string(),
            endpoint: (!self.endpoint.is_empty()).then(|| self.endpoint.clone()),
            last_error: None,
        }
    }

    fn into_api_status(self, status: VpnStatus, kill_switch: bool) -> WireGuardConfigStatus {
        let private_key_configured = self.has_private_key();
        let preshared_key_configured = self.has_preshared_key();
        WireGuardConfigStatus {
            enabled: self.enabled,
            auto_start: self.auto_start,
            endpoint: self.endpoint,
            interface_address: self.interface_address,
            peer_public_key: self.peer_public_key,
            allowed_ips: self.allowed_ips,
            mtu: self.mtu,
            persistent_keepalive: self.persistent_keepalive,
            private_key_configured,
            preshared_key_configured,
            status,
            kill_switch: Some(kill_switch),
            active_profile_id: self.active_profile_id,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct ClientRouteDeleteQuery {
    pub ip: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ClientRouteDeleteBody {
    pub ip: String,
    #[serde(default)]
    pub table: Option<String>,
}

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/vpn", get(list_vpn))
        .route("/api/vpn/kill-switch", put(put_kill_switch))
        .route("/api/vpn/wireguard", get(get_wireguard).put(put_wireguard))
        .route("/api/vpn/wireguard/up", post(post_wireguard_up))
        .route("/api/vpn/wireguard/down", post(post_wireguard_down))
        .route(
            "/api/vpn/wireguard/profiles",
            get(get_wg_profiles).post(post_wg_profile),
        )
        .route(
            "/api/vpn/wireguard/profiles/{id}",
            delete(delete_wg_profile),
        )
        .route("/api/vpn/wireguard/import-conf", post(post_wg_import_conf))
        .route(
            "/api/vpn/client-routes",
            put(put_client_route).delete(delete_client_route),
        )
        .route("/api/vpn/client-policy", put(put_client_policy))
}

async fn load_stored_wg(ctx: &HttpContext) -> AppResult<StoredWireGuardConfig> {
    ctx.app
        .config_store
        .load_plugin_config::<StoredWireGuardConfig>(WG_DEFAULT_ID)
        .await
}

async fn load_wg_profiles(ctx: &HttpContext) -> AppResult<StoredWireGuardProfiles> {
    ctx.app
        .config_store
        .load_plugin_config::<StoredWireGuardProfiles>(WG_PROFILES_STORE_KEY)
        .await
}

fn build_wg_backend(ctx: &HttpContext, cfg: WireGuardConfig) -> AppResult<Arc<WireGuardBackend>> {
    Ok(Arc::new(WireGuardBackend::new(
        WG_DEFAULT_ID,
        cfg,
        ctx.app.runner.clone(),
        ctx.app.net.routing.clone(),
        ctx.app.args.data_dir.clone(),
    )?))
}

async fn apply_kill_switch_setting(ctx: &HttpContext, enabled: bool) -> AppResult<bool> {
    ctx.app.net.routing.set_kill_switch(enabled).await?;
    let mut cfg = ctx.app.config.write().await;
    let mut next = cfg.clone();
    next.vpn_kill_switch = enabled;
    let path = ctx.app.args.data_dir.join("config.toml");
    let to_save = next.clone();
    tokio::task::spawn_blocking(move || to_save.save_atomic(&path))
        .await
        .map_err(|e| AppError::internal(format!("kill_switch config save join: {e}")))??;
    *cfg = next;
    Ok(enabled)
}

async fn activate_wg_profile(ctx: &HttpContext, profile: &StoredWireGuardProfile) -> AppResult<()> {
    let wg_cfg = profile.to_wg_config();
    wg_cfg.validate()?;
    let backend = build_wg_backend(ctx, wg_cfg)?;
    let stored = profile.to_stored_active();
    ctx.app
        .config_store
        .save_plugin_config(WG_DEFAULT_ID, &stored)
        .await?;
    if let Some(prev) = ctx.app.net.vpn.get(WG_DEFAULT_ID) {
        let _ = prev.stop().await;
        ctx.app.net.vpn.unregister(WG_DEFAULT_ID);
    }
    let dyn_backend: Arc<dyn VpnBackend> = backend;
    ctx.app.net.vpn.register(dyn_backend)?;
    Ok(())
}

fn build_profiles_response(
    store: &StoredWireGuardProfiles,
    kill_switch: bool,
) -> WireGuardProfilesResponse {
    let active_id = store.active_profile_id.as_deref();
    WireGuardProfilesResponse {
        active_profile_id: store.active_profile_id.clone(),
        kill_switch,
        profiles: store
            .profiles
            .iter()
            .map(|p| p.to_summary(active_id))
            .collect(),
    }
}

fn slugify_profile_id(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.trim().to_ascii_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if (c == '-' || c == '_' || c.is_whitespace()) && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 28 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() || !trimmed.as_bytes()[0].is_ascii_alphanumeric() {
        "wg-profile".to_string()
    } else {
        trimmed
    }
}

pub async fn list_vpn(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<VpnListResponse>> {
    let (backends, net_plane, kill_switch, policies) = tokio::join!(
        ctx.app.net.vpn.statuses(),
        ctx.app.net.routing.inspect_net_plane(),
        ctx.app.net.routing.kill_switch_enabled(),
        ctx.app.net.vpn_policies.list(),
    );
    Ok(Json(VpnListResponse {
        backends,
        client_routes: net_plane.client_routes,
        kill_switch: Some(kill_switch),
        client_policies: Some(policies),
    }))
}

pub async fn put_kill_switch(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<VpnKillSwitchRequest>,
) -> AppResult<Json<VpnListResponse>> {
    apply_kill_switch_setting(&ctx, req.enabled).await?;
    list_vpn(_auth, State(ctx)).await
}

pub async fn get_wireguard(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<WireGuardConfigStatus>> {
    let stored = load_stored_wg(&ctx).await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    let status = match ctx.app.net.vpn.get(WG_DEFAULT_ID) {
        Some(backend) => backend.status().await?,
        None => stored.default_status(),
    };
    Ok(Json(stored.into_api_status(status, ks)))
}

pub async fn put_wireguard(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<WireGuardUpdateRequest>,
) -> AppResult<Json<WireGuardConfigStatus>> {
    let existing = load_stored_wg(&ctx).await?;
    let private_key = match req.private_key {
        Some(k) => Some(k),
        None => existing.private_key,
    };
    let preshared_key = match req.preshared_key {
        Some(k) if k.is_empty() => None,
        Some(k) => Some(k),
        None => existing.preshared_key,
    };
    if let Some(ks) = req.kill_switch {
        apply_kill_switch_setting(&ctx, ks).await?;
    }
    let stored = StoredWireGuardConfig {
        enabled: req.enabled,
        auto_start: req.auto_start,
        endpoint: req.endpoint,
        interface_address: req.interface_address,
        peer_public_key: req.peer_public_key,
        private_key,
        preshared_key,
        allowed_ips: req.allowed_ips,
        mtu: req.mtu,
        persistent_keepalive: req.persistent_keepalive,
        active_profile_id: existing.active_profile_id,
    };
    let wg_cfg = stored.to_wg_config()?;
    wg_cfg.validate()?;
    let backend = build_wg_backend(&ctx, wg_cfg)?;
    ctx.app
        .config_store
        .save_plugin_config(WG_DEFAULT_ID, &stored)
        .await?;

    if let Some(prev) = ctx.app.net.vpn.get(WG_DEFAULT_ID) {
        let _ = prev.stop().await;
        ctx.app.net.vpn.unregister(WG_DEFAULT_ID);
    }
    let dyn_backend: Arc<dyn VpnBackend> = backend.clone();
    ctx.app.net.vpn.register(dyn_backend)?;
    let status = backend.status().await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(stored.into_api_status(status, ks)))
}

pub async fn post_wireguard_up(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<WireGuardConfigStatus>> {
    let stored = load_stored_wg(&ctx).await?;
    let backend =
        match ctx.app.net.vpn.get(WG_DEFAULT_ID) {
            Some(existing) => existing,
            None => {
                if !stored.is_configured() {
                    return Err(AppError::bad_request("wireguard is not configured"));
                }
                let wg_cfg = stored.to_wg_config()?;
                let created: Arc<dyn VpnBackend> = build_wg_backend(&ctx, wg_cfg)?;
                match ctx.app.net.vpn.register(created.clone()) {
                    Ok(()) => created,
                    Err(_) => ctx.app.net.vpn.get(WG_DEFAULT_ID).ok_or_else(|| {
                        AppError::conflict("failed to register wireguard backend")
                    })?,
                }
            }
        };
    let status = backend.start().await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(stored.into_api_status(status, ks)))
}

pub async fn post_wireguard_down(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<WireGuardConfigStatus>> {
    let stored = load_stored_wg(&ctx).await?;
    let status = match ctx.app.net.vpn.get(WG_DEFAULT_ID) {
        Some(backend) => backend.stop().await?,
        None => stored.default_status(),
    };
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(stored.into_api_status(status, ks)))
}

pub async fn get_wg_profiles(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<WireGuardProfilesResponse>> {
    let store = load_wg_profiles(&ctx).await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(build_profiles_response(&store, ks)))
}

pub async fn post_wg_profile(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<WireGuardProfileUpsertRequest>,
) -> AppResult<Json<WireGuardProfilesResponse>> {
    let mut store = load_wg_profiles(&ctx).await?;
    let name = req.name.trim().to_string();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::bad_request("profile name must be 1..=64 chars"));
    }
    let id = match req.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => {
            validate_owner_id(v)?;
            v.to_string()
        }
        None => slugify_profile_id(&name),
    };
    let existing = store.profiles.iter().find(|p| p.id == id).cloned();
    let private_key = match req.private_key.filter(|k| !k.is_empty()) {
        Some(k) => k,
        None => existing
            .as_ref()
            .map(|e| e.private_key.clone())
            .ok_or_else(|| AppError::bad_request("private_key is required for new profile"))?,
    };
    let preshared_key = match req.preshared_key {
        Some(k) if k.is_empty() => None,
        Some(k) => Some(k),
        None => existing.and_then(|e| e.preshared_key),
    };
    let profile = StoredWireGuardProfile {
        id: id.clone(),
        name,
        endpoint: req.endpoint,
        interface_address: req.interface_address,
        peer_public_key: req.peer_public_key,
        private_key,
        preshared_key,
        allowed_ips: req.allowed_ips,
        dns: req.dns,
        mtu: req.mtu.unwrap_or(DEFAULT_WG_MTU),
        persistent_keepalive: req.persistent_keepalive,
    };
    profile.to_wg_config().validate()?;

    if let Some(slot) = store.profiles.iter_mut().find(|p| p.id == id) {
        *slot = profile.clone();
    } else {
        store.profiles.push(profile.clone());
    }
    if req.activate || store.active_profile_id.is_none() {
        activate_wg_profile(&ctx, &profile).await?;
        store.active_profile_id = Some(id);
    }
    ctx.app
        .config_store
        .save_plugin_config(WG_PROFILES_STORE_KEY, &store)
        .await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(build_profiles_response(&store, ks)))
}

pub async fn delete_wg_profile(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<WireGuardProfilesResponse>> {
    validate_owner_id(&id)?;
    let mut store = load_wg_profiles(&ctx).await?;
    let before = store.profiles.len();
    store.profiles.retain(|p| p.id != id);
    if store.profiles.len() == before {
        return Err(AppError::not_found(format!(
            "wireguard profile '{id}' not found"
        )));
    }
    if store.active_profile_id.as_deref() == Some(id.as_str()) {
        if let Some(prev) = ctx.app.net.vpn.get(WG_DEFAULT_ID) {
            let _ = prev.stop().await;
        }
        store.active_profile_id = None;
    }
    ctx.app
        .config_store
        .save_plugin_config(WG_PROFILES_STORE_KEY, &store)
        .await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(build_profiles_response(&store, ks)))
}

pub async fn post_wg_import_conf(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<WireGuardImportConfRequest>,
) -> AppResult<Json<WireGuardProfilesResponse>> {
    let parsed = WireGuardConfig::parse_wg_conf(&req.conf, WG_DEFAULT_IFACE)?;
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("WG {}", parsed.endpoint));
    let id = match req.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => {
            validate_owner_id(v)?;
            v.to_string()
        }
        None => slugify_profile_id(&name),
    };
    let interface_address = parsed
        .addresses
        .first()
        .cloned()
        .ok_or_else(|| AppError::bad_request("wireguard conf missing Interface Address"))?;
    let profile = StoredWireGuardProfile {
        id: id.clone(),
        name,
        endpoint: parsed.endpoint,
        interface_address,
        peer_public_key: parsed.peer_public_key,
        private_key: parsed.private_key,
        preshared_key: parsed.preshared_key,
        allowed_ips: parsed.allowed_ips,
        dns: parsed.dns,
        mtu: parsed.mtu,
        persistent_keepalive: parsed.persistent_keepalive,
    };
    let mut store = load_wg_profiles(&ctx).await?;
    if let Some(slot) = store.profiles.iter_mut().find(|p| p.id == id) {
        *slot = profile.clone();
    } else {
        store.profiles.push(profile.clone());
    }
    if req.activate || store.active_profile_id.is_none() {
        activate_wg_profile(&ctx, &profile).await?;
        store.active_profile_id = Some(id);
    }
    ctx.app
        .config_store
        .save_plugin_config(WG_PROFILES_STORE_KEY, &store)
        .await?;
    let ks = ctx.app.net.routing.kill_switch_enabled().await;
    Ok(Json(build_profiles_response(&store, ks)))
}

pub async fn put_client_route(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<ClientRouteRequest>,
) -> AppResult<Json<ClientRouteEntry>> {
    let pref = ctx
        .app
        .net
        .routing
        .set_client_route(&req.ip, &req.table)
        .await?;
    let ip = req
        .ip
        .trim()
        .parse::<IpAddr>()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| req.ip.trim().to_string());
    Ok(Json(ClientRouteEntry {
        ip,
        table: req.table,
        pref,
    }))
}

pub async fn delete_client_route(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Query(query): Query<ClientRouteDeleteQuery>,
    body: Option<Json<ClientRouteDeleteBody>>,
) -> AppResult<StatusCode> {
    let (ip, expected_table) = match (query.ip, body) {
        (Some(ip), _) => (ip, None),
        (None, Some(Json(b))) => (b.ip, b.table),
        (None, None) => (String::new(), None),
    };
    let ip = ip.trim().to_string();
    if ip.is_empty() {
        return Err(AppError::bad_request("missing client ip"));
    }
    if let Some(tbl) = expected_table
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !tbl
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(AppError::bad_request("invalid routing table name"));
        }
    }
    ctx.app.net.routing.clear_client_route(&ip).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn put_client_policy(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<ClientVpnPolicyRequest>,
) -> AppResult<Json<ClientVpnPolicyEntry>> {
    let resolved = ctx
        .app
        .net
        .clients
        .resolve_client_target(req.client_id.as_deref(), req.mac.as_deref())
        .await;

    let (client_id, mac, ip) = match resolved {
        Some((id, m, resolved_ip)) => (id, Some(m), req.ip.or(resolved_ip)),
        None => {
            let cid = req
                .client_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    req.mac
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|m| m.to_ascii_lowercase())
                })
                .or_else(|| {
                    req.ip
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .ok_or_else(|| AppError::bad_request("client_id, mac, or ip is required"))?;
            (cid, req.mac, req.ip)
        }
    };

    let entry = ctx
        .app
        .net
        .vpn_policies
        .set_policy(&ctx.app.net.routing, client_id, mac, ip, req.policy)
        .await?;
    Ok(Json(entry))
}
