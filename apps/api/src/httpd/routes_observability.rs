use std::collections::BTreeMap;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::error::{AppResult, ErrorLogDetail};
use crate::otel::protocol::{now_unix_ns, OtlpSpanRecord, TraceContext};
use crate::otel::{CURRENT_SPAN_ID, CURRENT_TRACE_ID};
use crate::redact::LogRedactor;
use crate::types::{
    ClientTelemetryBatch, ClientTelemetryIngestResponse, ObservabilityStatus,
    ObservabilityTestResponse, ObservabilityUpdateRequest,
};

use super::auth::AuthedOrLcd;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route(
            "/api/settings/observability",
            get(get_observability_settings).put(put_observability_settings),
        )
        .route(
            "/api/settings/observability/test",
            post(post_observability_test),
        )
        .route(
            "/api/telemetry/ingest",
            post(post_telemetry_ingest).layer(DefaultBodyLimit::max(256 * 1024)),
        )
}

pub async fn get_observability_settings(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ObservabilityStatus>> {
    Ok(Json(ctx.app.otel.status()))
}

pub async fn put_observability_settings(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<ObservabilityUpdateRequest>,
) -> AppResult<Json<ObservabilityStatus>> {
    let cfg_path = ctx.app.args.data_dir.join("config.toml");
    let status = ctx
        .app
        .otel
        .update_config(req, &ctx.app.config, &cfg_path)
        .await?;
    Ok(Json(status))
}

pub async fn post_observability_test(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ObservabilityTestResponse>> {
    Ok(Json(ctx.app.otel.send_test_telemetry().await))
}

pub async fn post_telemetry_ingest(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(batch): Json<ClientTelemetryBatch>,
) -> AppResult<Json<ClientTelemetryIngestResponse>> {
    Ok(Json(ctx.app.otel.ingest_client_batch(batch)))
}

pub async fn otel_trace_middleware(
    State(ctx): State<HttpContext>,
    req: Request,
    next: Next,
) -> Response {
    let otel_on = ctx.app.otel.is_enabled();
    if !otel_on {
        let method = req.method().clone();
        let path = req.uri().path().to_string();
        let start_ns = now_unix_ns();
        let resp = next.run(req).await;
        let status_u16 = resp.status().as_u16();
        if (path.starts_with("/api/") || status_u16 >= 400)
            && (status_u16 >= 500 || matches!(status_u16, 401 | 403 | 429))
        {
            let duration_ms = now_unix_ns().saturating_sub(start_ns) / 1_000_000;
            let safe_path = LogRedactor::redact(&path);
            let mut summary = format!("{method} {safe_path} -> {status_u16} ({duration_ms}ms)");
            if let Some(detail) = resp.extensions().get::<ErrorLogDetail>() {
                summary.push_str(&format!(
                    ": [{}] {}",
                    detail.code,
                    LogRedactor::redact(&detail.message)
                ));
            }
            let level = if status_u16 >= 500 { "ERROR" } else { "WARN" };
            ctx.app.logs.push_local(level, "httpd", &summary);
        }
        return resp;
    }

    let incoming_tp = req
        .headers()
        .get("traceparent")
        .and_then(|v| v.to_str().ok());
    let trace_ctx = TraceContext::from_header(incoming_tp);
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let start_ns = now_unix_ns();

    let mut resp = CURRENT_TRACE_ID
        .scope(
            trace_ctx.trace_id.clone(),
            CURRENT_SPAN_ID.scope(trace_ctx.span_id.clone(), next.run(req)),
        )
        .await;

    let end_ns = now_unix_ns();
    if let Ok(val) = HeaderValue::from_str(&trace_ctx.header_value()) {
        resp.headers_mut()
            .insert(HeaderName::from_static("traceparent"), val);
    }
    if let Ok(val) = HeaderValue::from_str(&trace_ctx.trace_id) {
        resp.headers_mut()
            .insert(HeaderName::from_static("x-trace-id"), val);
    }

    let status_u16 = resp.status().as_u16();
    let should_record =
        path != "/api/telemetry/ingest" && (path.starts_with("/api/") || status_u16 >= 400);
    if should_record {
        let duration_ms = end_ns.saturating_sub(start_ns) / 1_000_000;
        let safe_path = LogRedactor::redact(&path);
        let mut attrs = BTreeMap::new();
        attrs.insert("http.request.method".to_string(), method.clone());
        attrs.insert("url.path".to_string(), safe_path.clone());
        attrs.insert(
            "http.response.status_code".to_string(),
            status_u16.to_string(),
        );
        attrs.insert("http.duration_ms".to_string(), duration_ms.to_string());
        let err_detail = resp.extensions().get::<ErrorLogDetail>().cloned();
        let mut summary = format!("{method} {safe_path} -> {status_u16} ({duration_ms}ms)");
        let mut status_message = None;
        if let Some(detail) = err_detail {
            let clean_msg = LogRedactor::redact(&detail.message);
            attrs.insert("error.code".to_string(), detail.code.to_string());
            attrs.insert("error.message".to_string(), clean_msg.clone());
            summary.push_str(&format!(": [{}] {clean_msg}", detail.code));
            status_message = Some(format!("{}: {clean_msg}", detail.code));
        }
        let log_attrs = attrs.clone();
        ctx.app.otel.record_span(OtlpSpanRecord {
            service_name: ctx.app.otel.service_name(),
            service_version: env!("CARGO_PKG_VERSION").to_string(),
            trace_id: trace_ctx.trace_id.clone(),
            span_id: trace_ctx.span_id.clone(),
            parent_span_id: trace_ctx.parent_span_id,
            name: format!("{method} {safe_path}"),
            kind: 2,
            start_unix_ns: start_ns,
            end_unix_ns: end_ns,
            status_code: if status_u16 >= 500 { 2 } else { 1 },
            status_message,
            attributes: attrs,
        });
        CURRENT_TRACE_ID
            .scope(trace_ctx.trace_id, async {
                CURRENT_SPAN_ID
                    .scope(trace_ctx.span_id, async {
                        if status_u16 >= 500 {
                            ctx.app.logs.push_local("ERROR", "httpd", &summary);
                            ctx.app
                                .otel
                                .record_agent_log_with_attrs("ERROR", "httpd", &summary, log_attrs);
                        } else if matches!(status_u16, 401 | 403 | 429) {
                            ctx.app.logs.push_local("WARN", "httpd", &summary);
                            ctx.app
                                .otel
                                .record_agent_log_with_attrs("WARN", "httpd", &summary, log_attrs);
                        } else if status_u16 >= 400 {
                            ctx.app
                                .otel
                                .record_agent_log_with_attrs("WARN", "httpd", &summary, log_attrs);
                        } else if method != "GET"
                            || path.starts_with("/api/auth/")
                            || path == "/api/events"
                        {
                            ctx.app
                                .otel
                                .record_agent_log_with_attrs("INFO", "httpd", &summary, log_attrs);
                        } else {
                            ctx.app
                                .otel
                                .record_agent_log_with_attrs("DEBUG", "httpd", &summary, log_attrs);
                        }
                    })
                    .await
            })
            .await;
    }

    resp
}

#[cfg(test)]
mod tests {
    use reqwest::header::{COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;

    use crate::httpd::spawn_test_server;
    use crate::test_support::test_app_state;

    async fn enable_test_otel(state: &crate::state::AppState) {
        let cfg_path = state.args.data_dir.join("config.toml");
        state
            .otel
            .update_config(
                crate::types::ObservabilityUpdateRequest {
                    enabled: true,
                    endpoint: "https://otel.example.com".to_string(),
                    service_name: Some("linklan-test".to_string()),
                    traces_enabled: true,
                    logs_enabled: true,
                    metrics_enabled: true,
                    log_level: crate::types::ObservabilityLogLevel::Info,
                    metrics_interval_s: 60,
                    headers: None,
                },
                &state.config,
                &cfg_path,
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn observability_routes_mask_headers_and_attach_trace_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, tokens) = test_app_state(tmp.path());
        enable_test_otel(&state).await;
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let setup_resp = client
            .post(format!("{base}/api/auth/setup"))
            .header("content-type", "application/json")
            .body(r#"{"password":"correcthorsebattery"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::CREATED);
        let cookie_kv = setup_resp
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let incoming_tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let put_body = serde_json::json!({
            "enabled": true,
            "endpoint": "https://otel.example.com",
            "service_name": "linklan-test",
            "traces_enabled": true,
            "logs_enabled": true,
            "metrics_enabled": false,
            "log_level": "debug",
            "metrics_interval_s": 60,
            "headers": { "Authorization": "Bearer super-secret-hdr" }
        });
        let put_resp = client
            .put(format!("{base}/api/settings/observability"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie_kv)
            .header("traceparent", incoming_tp)
            .json(&put_body)
            .send()
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::OK);
        assert_eq!(
            put_resp.headers().get("x-trace-id").unwrap(),
            "4bf92f3577b34da6a3ce929d0e0e4736"
        );
        assert!(put_resp
            .headers()
            .get("traceparent")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-"));

        let get_resp = client
            .get(format!("{base}/api/settings/observability"))
            .header(COOKIE, &cookie_kv)
            .send()
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);
        let text = get_resp.text().await.unwrap();
        assert!(text.contains("\"headers_configured\":true"));
        assert!(text.contains("\"Authorization\""));
        assert!(!text.contains("super-secret-hdr"));

        let ingest_body = serde_json::json!({
            "source": "web",
            "app_version": "1.0.0",
            "spans": [{
                "trace_id": "4bf92f3577b34da6a3ce929d0e0e4736",
                "span_id": "00f067aa0ba902b7",
                "name": "GET /api/status",
                "start_unix_ns": 1000,
                "end_unix_ns": 2000
            }],
            "logs": []
        });
        let ingest_resp = client
            .post(format!("{base}/api/telemetry/ingest"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie_kv)
            .json(&ingest_body)
            .send()
            .await
            .unwrap();
        assert_eq!(ingest_resp.status(), StatusCode::OK);
        let ingest_val: serde_json::Value = ingest_resp.json().await.unwrap();
        assert_eq!(ingest_val["enabled"], true);
        assert_eq!(ingest_val["accepted_spans"], 1);

        let lcd_ingest_body = serde_json::json!({
            "source": "lcd",
            "app_version": "1.0.0",
            "spans": [{
                "trace_id": "4bf92f3577b34da6a3ce929d0e0e4736",
                "span_id": "11f067aa0ba902b7",
                "name": "GET /api/status",
                "start_unix_ns": 1000,
                "end_unix_ns": 2000
            }],
            "logs": [{
                "timestamp_unix_ns": 1500,
                "severity": "debug",
                "body": "lcd refreshed status"
            }]
        });
        let lcd_resp = client
            .post(format!("{base}/api/telemetry/ingest"))
            .bearer_auth(&tokens.lcd_token)
            .json(&lcd_ingest_body)
            .send()
            .await
            .unwrap();
        assert_eq!(lcd_resp.status(), StatusCode::OK);
        let lcd_val: serde_json::Value = lcd_resp.json().await.unwrap();
        assert_eq!(lcd_val["enabled"], true);
        assert_eq!(lcd_val["accepted_spans"], 1);
        assert_eq!(lcd_val["accepted_logs"], 1);

        let events_resp = client
            .get(format!("{base}/api/events"))
            .bearer_auth(&tokens.lcd_token)
            .send()
            .await
            .unwrap();
        assert_eq!(events_resp.status(), StatusCode::OK);
        assert!(events_resp.headers().get("traceparent").is_some());

        handle.abort();
    }

    #[tokio::test]
    async fn error_detail_propagates_to_span_and_log_attrs() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _tokens) = test_app_state(tmp.path());
        enable_test_otel(&state).await;
        let otel_handle = state.otel.clone();
        let logs_handle = state.logs.clone();
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let resp = client
            .get(format!("{base}/api/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

        let (spans, logs) = otel_handle.test_queued();
        let span = spans.last().expect("span recorded");
        assert_eq!(
            span.attributes.get("error.code").map(String::as_str),
            Some("unauthorized")
        );
        assert!(span
            .status_message
            .as_deref()
            .unwrap_or("")
            .starts_with("unauthorized:"));

        let err_logs: Vec<_> = logs
            .iter()
            .filter(|l| l.attributes.get("url.path").map(String::as_str) == Some("/api/health"))
            .collect();
        assert_eq!(
            err_logs.len(),
            1,
            "must not duplicate 401 log in OTLP queue"
        );
        assert_eq!(
            err_logs[0].attributes.get("error.code").map(String::as_str),
            Some("unauthorized")
        );
        assert!(err_logs[0].body.contains(": [unauthorized]"));
        assert!(logs_handle
            .snapshot()
            .iter()
            .any(|l| l.contains(": [unauthorized]")));

        handle.abort();
    }
}
