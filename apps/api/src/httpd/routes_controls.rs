use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::error::AppResult;
use crate::services::controls::executor::execute_action;
use crate::types::{
    ControlSimulateRequest, ControlSimulateResponse, ControlsState, ControlsUpdateRequest,
};

use super::auth::{Authed, AuthedOrLcd};
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/controls", get(get_controls).put(put_controls))
        .route("/api/controls/simulate", post(post_controls_simulate))
}

pub async fn get_controls(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ControlsState>> {
    Ok(Json(ctx.app.services.controls.get_state().await))
}

pub async fn put_controls(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<ControlsUpdateRequest>,
) -> AppResult<Json<ControlsState>> {
    Ok(Json(ctx.app.services.controls.update_controls(req).await?))
}

pub async fn post_controls_simulate(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<ControlSimulateRequest>,
) -> AppResult<Json<ControlSimulateResponse>> {
    Ok(Json(
        execute_action(&ctx.app, req.trigger, req.dry_run).await?,
    ))
}

#[cfg(test)]
mod tests {
    use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;

    use crate::httpd::spawn_test_server;
    use crate::test_support::test_app_state;
    use crate::types::{
        AuthTokenCreatedResponse, ControlAction, ControlSimulateResponse, ControlTrigger,
        ControlsEventKind, ControlsPreset, ControlsState, SseEvent,
    };

    #[tokio::test]
    async fn controls_routes_enforce_auth_validate_timing_and_simulate_gestures() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, tokens) = test_app_state(tmp.path());
        let (mut sub, _) = state.events.subscribe(None);
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let lcd_auth = format!("Bearer {}", tokens.lcd_token);

        // Unauthenticated GET /api/controls -> 401.
        let unauth = client
            .get(format!("{base}/api/controls"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // Loopback LCD token allowed on GET /api/controls from 127.0.0.1.
        let get_res = client
            .get(format!("{base}/api/controls"))
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(get_res.status(), StatusCode::OK);
        let st: ControlsState = get_res.json().await.unwrap();
        assert_eq!(st.preset, ControlsPreset::Stock);
        assert!(!st.intercept_power_button);

        // Remote peer with LCD loopback token is rejected -> 401.
        let remote_lcd = client
            .get(format!("{base}/api/controls"))
            .header(HOST, "192.168.43.1:9090")
            .header("x-test-peer", "192.168.43.25")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(remote_lcd.status(), StatusCode::UNAUTHORIZED);

        // Loopback LCD token allowed on PUT /api/controls -> switches preset to two_button_nav.
        let put_res = client
            .put(format!("{base}/api/controls"))
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "preset": "two_button_nav" }))
            .send()
            .await
            .unwrap();
        assert_eq!(put_res.status(), StatusCode::OK);
        let updated: ControlsState = put_res.json().await.unwrap();
        assert_eq!(updated.preset, ControlsPreset::TwoButtonNav);
        assert!(updated.intercept_power_button);
        assert_eq!(updated.bindings.chord_short, ControlAction::Confirm);

        // Invalid timing bounds -> 400 Bad Request.
        let bad_timing = client
            .put(format!("{base}/api/controls"))
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({
                "timing": {
                    "hold_ms": 1200,
                    "double_tap_ms": 320,
                    "chord_window_ms": 240,
                    "poweroff_hold_ms": 1500
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_timing.status(), StatusCode::BAD_REQUEST);

        // POST /api/controls/simulate rejects LCD loopback token -> 401.
        let sim_lcd_deny = client
            .post(format!("{base}/api/controls/simulate"))
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "trigger": "chord_short", "dry_run": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(sim_lcd_deny.status(), StatusCode::UNAUTHORIZED);

        // Setup password and mint bearer token for Authed simulate requests.
        let setup = client
            .post(format!("{base}/api/auth/setup"))
            .json(&serde_json::json!({ "password": "controls-test-password" }))
            .send()
            .await
            .unwrap();
        assert_eq!(setup.status(), StatusCode::CREATED);
        let cookie_kv = setup
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let tok: AuthTokenCreatedResponse = client
            .post(format!("{base}/api/auth/tokens"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &cookie_kv)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({ "label": "controls-cli" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let bearer = format!("Bearer {}", tok.token);

        // Dry run does not execute or mutate runtime last_trigger.
        let sim_dry: ControlSimulateResponse = client
            .post(format!("{base}/api/controls/simulate"))
            .header(AUTHORIZATION, &bearer)
            .json(&serde_json::json!({ "trigger": "chord_short", "dry_run": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(sim_dry.ok);
        assert!(!sim_dry.executed);
        assert_eq!(sim_dry.trigger, ControlTrigger::ChordShort);
        assert_eq!(sim_dry.action, ControlAction::Confirm);
        assert_eq!(sim_dry.feedback, "DRY RUN: OK");
        assert_eq!(sim_dry.lcd_command.as_deref(), Some("confirm"));

        // Live simulate executes LCD command, emits SSE ControlsEvent, and updates runtime.
        let sim_live: ControlSimulateResponse = client
            .post(format!("{base}/api/controls/simulate"))
            .header(AUTHORIZATION, &bearer)
            .json(&serde_json::json!({ "trigger": "chord_short", "dry_run": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(sim_live.ok);
        assert!(sim_live.executed);
        assert_eq!(sim_live.feedback, "OK");
        assert_eq!(sim_live.lcd_command.as_deref(), Some("confirm"));

        // Verify ConfigUpdated followed by LcdCommand on SSE hub.
        let ev1 = sub.rx.recv().await.unwrap();
        assert!(matches!(
            ev1.event,
            SseEvent::ControlsEvent(ref d) if d.kind == ControlsEventKind::ConfigUpdated
        ));
        let ev2 = sub.rx.recv().await.unwrap();
        match ev2.event {
            SseEvent::ControlsEvent(d) => {
                assert_eq!(d.kind, ControlsEventKind::LcdCommand);
                assert_eq!(d.command.as_deref(), Some("confirm"));
                assert_eq!(d.trigger, Some(ControlTrigger::ChordShort));
                assert_eq!(d.action, Some(ControlAction::Confirm));
            }
            other => panic!("unexpected SSE event: {other:?}"),
        }

        let after: ControlsState = client
            .get(format!("{base}/api/controls"))
            .header(AUTHORIZATION, &bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after.runtime.last_trigger, Some(ControlTrigger::ChordShort));
        assert_eq!(after.runtime.last_action, Some(ControlAction::Confirm));
        assert_eq!(after.runtime.last_feedback.as_deref(), Some("OK"));
        assert!(after.runtime.last_event_at.is_some());

        handle.abort();
    }
}
