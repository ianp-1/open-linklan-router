use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};

use crate::error::{AppError, AppResult};
use crate::services::profiles::{
    apply_snapshot, capture_snapshot, ProfileApplyContext, BACKUP_SCHEMA_VERSION,
};
use crate::types::{
    ConfigBackupDocument, ConfigProfile, ConfigProfilesResponse, CreateConfigProfileRequest,
    RestoreConfigBackupRequest, RestoreConfigProfileResponse,
};

use super::auth::Authed;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route(
            "/api/config/profiles",
            get(get_config_profiles).post(post_config_profiles),
        )
        .route(
            "/api/config/profiles/{id}/restore",
            post(post_config_profile_restore),
        )
        .route("/api/config/profiles/{id}", delete(delete_config_profile))
        .route("/api/config/backup", get(get_config_backup))
        .route("/api/config/restore", post(post_config_restore))
}

fn build_apply_ctx(ctx: &HttpContext) -> ProfileApplyContext<'_> {
    ProfileApplyContext {
        config_store: &ctx.app.config_store,
        sysfs: &ctx.app.sysfs,
        net: &ctx.app.net,
        modem: &ctx.app.modem,
        lcd: &ctx.app.services.lcd,
        thermal: &ctx.app.services.thermal,
        scheduler: &ctx.app.services.scheduler,
        alerts: &ctx.app.services.alerts,
        events: &ctx.app.events,
    }
}

pub async fn get_config_profiles(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ConfigProfilesResponse>> {
    Ok(Json(ctx.app.services.profiles.list().await))
}

pub async fn post_config_profiles(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<CreateConfigProfileRequest>,
) -> AppResult<Json<ConfigProfile>> {
    let apply_ctx = build_apply_ctx(&ctx);
    let captured = capture_snapshot(&apply_ctx).await;
    Ok(Json(
        ctx.app
            .services
            .profiles
            .create_or_update(req, captured)
            .await?,
    ))
}

pub async fn post_config_profile_restore(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<RestoreConfigProfileResponse>> {
    let apply_ctx = build_apply_ctx(&ctx);
    Ok(Json(
        ctx.app
            .services
            .profiles
            .restore_profile(&id, &apply_ctx)
            .await?,
    ))
}

pub async fn delete_config_profile(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<ConfigProfilesResponse>> {
    Ok(Json(ctx.app.services.profiles.delete(&id).await?))
}

pub async fn get_config_backup(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ConfigBackupDocument>> {
    let apply_ctx = build_apply_ctx(&ctx);
    let snapshot = capture_snapshot(&apply_ctx).await;
    let device_name = ctx.app.config.read().await.device_name.clone();
    Ok(Json(
        ctx.app
            .services
            .profiles
            .export_backup(device_name, snapshot)
            .await,
    ))
}

pub async fn post_config_restore(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<RestoreConfigBackupRequest>,
) -> AppResult<Json<RestoreConfigProfileResponse>> {
    if req.backup.schema_version != BACKUP_SCHEMA_VERSION {
        return Err(AppError::bad_request(format!(
            "unsupported backup schema_version {} (expected {})",
            req.backup.schema_version, BACKUP_SCHEMA_VERSION
        )));
    }
    let imported_profiles = if req.import_profiles {
        ctx.app
            .services
            .profiles
            .import_profiles(req.backup.profiles)
            .await?
    } else {
        0
    };
    let applied_sections = if req.restore_settings {
        let apply_ctx = build_apply_ctx(&ctx);
        let sections = apply_snapshot(&req.backup.snapshot, &apply_ctx, &ctx.app.logs).await?;
        let _ = ctx.app.services.profiles.mark_restored(None).await?;
        sections
    } else {
        Vec::new()
    };
    Ok(Json(RestoreConfigProfileResponse {
        ok: true,
        profile_id: None,
        applied_sections,
        imported_profiles,
        state: ctx.app.services.profiles.list().await,
    }))
}
