use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::StatusCode;
use axum::routing::{any, get, post};
use axum::{Json, Router};

use crate::error::AppResult;
use crate::plugins::{
    proxy_plugin_request, PluginConfigView, PluginDetail, DEFAULT_MAX_BODY_BYTES,
};
use crate::types::{
    PluginConfigUpdateRequest, PluginInstallRequest, PluginLogsResponse, PluginsListResponse,
};

use super::auth::Authed;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/plugins", get(list_plugins).post(install_plugin))
        .route(
            "/api/plugins/{id}",
            get(get_plugin).delete(uninstall_plugin),
        )
        .route("/api/plugins/{id}/start", post(start_plugin))
        .route("/api/plugins/{id}/stop", post(stop_plugin))
        .route("/api/plugins/{id}/restart", post(restart_plugin))
        .route("/api/plugins/{id}/logs", get(get_plugin_logs))
        .route(
            "/api/plugins/{id}/config",
            get(get_plugin_config).put(put_plugin_config),
        )
        .route(
            "/plugins/{id}",
            any(proxy_plugin_root).layer(DefaultBodyLimit::max(DEFAULT_MAX_BODY_BYTES)),
        )
        .route(
            "/plugins/{id}/{*rest}",
            any(proxy_plugin_subpath).layer(DefaultBodyLimit::max(DEFAULT_MAX_BODY_BYTES)),
        )
}

pub async fn list_plugins(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<PluginsListResponse>> {
    let plugins = ctx.app.plugins.list();
    let total_rss_bytes = plugins
        .iter()
        .filter_map(|p| p.status.rss_bytes)
        .fold(0u64, u64::saturating_add);
    Ok(Json(PluginsListResponse {
        plugins,
        total_rss_bytes,
    }))
}

pub async fn install_plugin(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<PluginInstallRequest>,
) -> AppResult<(StatusCode, Json<PluginDetail>)> {
    let manifest = ctx.app.plugins.install_manifest(&req.manifest_toml).await?;
    let detail = ctx.app.plugins.get(&manifest.id)?;
    Ok((StatusCode::CREATED, Json(detail)))
}

pub async fn get_plugin(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<PluginDetail>> {
    Ok(Json(ctx.app.plugins.get(&id)?))
}

pub async fn uninstall_plugin(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    ctx.app.plugins.uninstall(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn start_plugin(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<PluginDetail>> {
    ctx.app.plugins.start(&id).await?;
    Ok(Json(ctx.app.plugins.get(&id)?))
}

pub async fn stop_plugin(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<PluginDetail>> {
    ctx.app.plugins.stop(&id).await?;
    Ok(Json(ctx.app.plugins.get(&id)?))
}

pub async fn restart_plugin(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<PluginDetail>> {
    ctx.app.plugins.restart(&id).await?;
    Ok(Json(ctx.app.plugins.get(&id)?))
}

pub async fn get_plugin_logs(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<PluginLogsResponse>> {
    let lines = ctx.app.plugins.logs(&id)?;
    Ok(Json(PluginLogsResponse { id, lines }))
}

pub async fn get_plugin_config(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<PluginConfigView>> {
    Ok(Json(ctx.app.plugins.get_config(&id).await?))
}

pub async fn put_plugin_config(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
    Json(req): Json<PluginConfigUpdateRequest>,
) -> AppResult<Json<PluginConfigView>> {
    Ok(Json(ctx.app.plugins.set_config(&id, req.values).await?))
}

pub async fn proxy_plugin_root(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
    req: Request<Body>,
) -> axum::response::Response {
    let query = req.uri().query().map(str::to_owned);
    proxy_plugin_request(&ctx.app.plugins, &id, "", query.as_deref(), req).await
}

pub async fn proxy_plugin_subpath(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path((id, rest)): Path<(String, String)>,
    req: Request<Body>,
) -> axum::response::Response {
    let query = req.uri().query().map(str::to_owned);
    proxy_plugin_request(&ctx.app.plugins, &id, &rest, query.as_deref(), req).await
}
