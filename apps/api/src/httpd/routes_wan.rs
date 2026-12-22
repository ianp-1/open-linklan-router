use axum::extract::{Extension, Path, State};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};

use crate::error::{AppError, AppResult};
use crate::net::wan::WanManager;
use crate::types::{
    CaptivePortalAssistRequest, EthernetIpConfig, EthernetRoleUpdateRequest, WanMacSource,
    WanMacUpdateRequest, WanPolicyUpdateRequest, WanStatus, WifiCloneClientMacRequest,
    WifiWanConnectRequest, WifiWanProfilesResponse, WifiWanScanResponse,
};

use super::auth::{Authed, AuthedOrLcd};
use super::HttpContext;

pub fn wan_router(wan: WanManager) -> Router<HttpContext> {
    Router::new()
        .route("/api/wan", get(get_wan))
        .route("/api/wan/policy", put(put_wan_policy))
        .route(
            "/api/wan/wifi/scan",
            get(get_wifi_scan).post(post_wifi_scan),
        )
        .route("/api/wan/wifi/profiles", get(get_wifi_profiles))
        .route("/api/wan/wifi/connect", post(post_wifi_connect))
        .route("/api/wan/wifi/disconnect", post(post_wifi_disconnect))
        .route(
            "/api/wan/wifi/clone-client-mac",
            post(post_wifi_clone_client_mac),
        )
        .route("/api/wan/wifi/profiles/{id}", delete(delete_wifi_profile))
        .route("/api/wan/ethernet/role", put(put_ethernet_role))
        .route("/api/wan/ethernet/ip", put(put_ethernet_ip))
        .route("/api/wan/mac", put(put_wan_mac))
        .route("/api/wan/captive-portal/assist", post(post_captive_assist))
        .layer(Extension(wan))
}

pub async fn get_wan(
    _auth: AuthedOrLcd,
    Extension(wan): Extension<WanManager>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.get_status().await?))
}

pub async fn put_wan_policy(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<WanPolicyUpdateRequest>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.update_policy(req).await?))
}

pub async fn get_wifi_scan(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
) -> AppResult<Json<WifiWanScanResponse>> {
    Ok(Json(wan.get_scan().await?))
}

pub async fn post_wifi_scan(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
) -> AppResult<Json<WifiWanScanResponse>> {
    Ok(Json(wan.trigger_scan().await?))
}

pub async fn get_wifi_profiles(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
) -> AppResult<Json<WifiWanProfilesResponse>> {
    Ok(Json(wan.list_profiles().await?))
}

pub async fn post_wifi_connect(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<WifiWanConnectRequest>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.connect_wifi(req).await?))
}

pub async fn post_wifi_disconnect(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.disconnect_wifi().await?))
}

pub async fn post_wifi_clone_client_mac(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<WifiCloneClientMacRequest>,
) -> AppResult<Json<WanStatus>> {
    let cid = req.client_id.trim();
    if cid.is_empty() || cid.len() > 64 {
        return Err(AppError::bad_request("client_id must be 1..=64 characters"));
    }
    let mut resolved = ctx
        .app
        .net
        .clients
        .resolve_client_target(Some(cid), None)
        .await;
    if resolved.is_none() {
        let _ = ctx.app.net.clients.list_clients().await;
        resolved = ctx
            .app
            .net
            .clients
            .resolve_client_target(Some(cid), None)
            .await;
    }
    let Some((resolved_id, mac, _ip)) = resolved else {
        return Err(AppError::not_found(format!("client '{cid}' not found")));
    };
    let status = wan
        .set_wan_mac(WanMacUpdateRequest {
            source: WanMacSource::Wifi,
            mac: Some(mac),
        })
        .await?;
    ctx.app.logs.push(
        "INFO",
        "net::wan",
        &format!("cloned client MAC onto wlan0 for client_id={resolved_id}"),
    );
    Ok(Json(status))
}

pub async fn delete_wifi_profile(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Path(id): Path<String>,
) -> AppResult<Json<WifiWanProfilesResponse>> {
    if id.trim().is_empty() {
        return Err(AppError::bad_request("profile id cannot be empty"));
    }
    Ok(Json(wan.delete_profile(&id).await?))
}

pub async fn put_ethernet_role(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<EthernetRoleUpdateRequest>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.set_ethernet_role(req).await?))
}

pub async fn put_ethernet_ip(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<EthernetIpConfig>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.set_ethernet_ip(req).await?))
}

pub async fn put_wan_mac(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<WanMacUpdateRequest>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.set_wan_mac(req).await?))
}

pub async fn post_captive_assist(
    _auth: Authed,
    Extension(wan): Extension<WanManager>,
    Json(req): Json<CaptivePortalAssistRequest>,
) -> AppResult<Json<WanStatus>> {
    Ok(Json(wan.set_captive_assist(req).await?))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Duration;

    use axum::extract::connect_info::IntoMakeServiceWithConnectInfo;
    use axum::http::StatusCode;
    use tokio::net::TcpListener;

    use crate::test_support::{test_app_state, write_sh_stubs};

    #[tokio::test]
    async fn wan_routes_enforce_auth_and_validate_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let (app, tokens) = test_app_state(dir.path());
        write_sh_stubs(
            app.runner.bin_dir(),
            &[
                ("cmd", "#!/bin/sh\nexit 0\n"),
                ("am", "#!/bin/sh\nexit 0\n"),
                (
                    "dumpsys",
                    "#!/bin/sh\necho 'Active default network: none'\n",
                ),
                ("ip", "#!/bin/sh\nexit 1\n"),
                ("settings", "#!/bin/sh\necho 1\n"),
            ],
        );
        let wan = WanManager::new(
            app.runner.clone(),
            Arc::clone(&app.config),
            app.args.data_dir.clone(),
            app.args.sysfs_root.clone(),
            app.args.hostapd_ctrl_dir.clone(),
            app.logs.clone(),
        );
        wan.set_probe_interval(Duration::from_secs(60));
        wan.spawn_actor();

        let ctx = HttpContext::new(app).unwrap();
        let router = wan_router(wan).with_state(ctx);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let svc: IntoMakeServiceWithConnectInfo<Router, SocketAddr> =
            router.into_make_service_with_connect_info();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, svc).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // Unauthenticated GET /api/wan -> 401
        let r = client.get(format!("{base}/api/wan")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Loopback LCD token allowed on GET /api/wan, denied on PUT /api/wan/policy
        let r = client
            .get(format!("{base}/api/wan"))
            .bearer_auth(&tokens.lcd_token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let r = client
            .put(format!("{base}/api/wan/policy"))
            .bearer_auth(&tokens.lcd_token)
            .json(&serde_json::json!({
                "mode": "auto_failover",
                "priority": ["cellular", "ethernet", "wifi"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // New PUT routes reject both unauthenticated and LCD loopback tokens with 401.
        let ip_payload = serde_json::json!({
            "mode": "static",
            "ipv4_cidr": "192.168.10.2/24",
            "gateway": "192.168.10.1",
            "dns_servers": ["1.1.1.1"]
        });
        let mac_payload = serde_json::json!({
            "source": "ethernet",
            "mac": "02:00:00:00:00:ab"
        });
        for (path, payload) in [
            ("/api/wan/ethernet/ip", &ip_payload),
            ("/api/wan/mac", &mac_payload),
        ] {
            let unauth = client
                .put(format!("{base}{path}"))
                .json(payload)
                .send()
                .await
                .unwrap();
            assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
            let lcd = client
                .put(format!("{base}{path}"))
                .bearer_auth(&tokens.lcd_token)
                .json(payload)
                .send()
                .await
                .unwrap();
            assert_eq!(lcd.status(), StatusCode::UNAUTHORIZED);
        }

        server.abort();
    }
}
