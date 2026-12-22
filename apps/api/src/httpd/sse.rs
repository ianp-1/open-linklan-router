use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::pin::Pin;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONNECTION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use futures_util::stream::{self, Stream};
use tokio::sync::broadcast::error::RecvError;

use crate::error::AppResult;
use crate::events::SseFrameSubscription;
use crate::redact::LogRing;

use super::auth::AuthedOrLcd;
use super::HttpContext;

struct SseStreamState {
    sub: SseFrameSubscription,
    replay: VecDeque<Bytes>,
    ping: tokio::time::Interval,
    logs: LogRing,
}

pub async fn stream_events(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());

    let (sub, replay) = ctx.app.events.subscribe_frames(last_event_id);
    if ctx.app.otel.is_enabled() {
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "sse.subscribers".to_string(),
            ctx.app.events.subscriber_count().to_string(),
        );
        attrs.insert("sse.replay_count".to_string(), replay.len().to_string());
        ctx.app.otel.record_agent_log_with_attrs(
            "INFO",
            "sse",
            &format!(
                "sse client subscribed (subscribers={} replay={})",
                ctx.app.events.subscriber_count(),
                replay.len()
            ),
            attrs,
        );
    }
    Ok(build_sse_response(sub, replay, ctx.app.logs.clone()))
}

#[cfg(test)]
pub(super) fn build_sse_response_for_hub(
    hub: &std::sync::Arc<crate::events::EventHub>,
    last_event_id: Option<u64>,
    logs: LogRing,
) -> Response {
    let (sub, replay) = hub.subscribe_frames(last_event_id);
    build_sse_response(sub, replay, logs)
}

pub(super) fn build_sse_response(
    sub: SseFrameSubscription,
    replay: Vec<Bytes>,
    logs: LogRing,
) -> Response {
    let stream: Pin<Box<dyn Stream<Item = Result<Bytes, Infallible>> + Send>> =
        Box::pin(async_stream_sse(sub, replay, logs));

    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("keep-alive"));
    resp.headers_mut().insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    resp
}

fn async_stream_sse(
    sub: SseFrameSubscription,
    replay: Vec<Bytes>,
    logs: LogRing,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send {
    let mut ping = tokio::time::interval(Duration::from_secs(10));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let state = SseStreamState {
        sub,
        replay: VecDeque::from(replay),
        ping,
        logs,
    };
    stream::unfold(state, |mut st| async move {
        if let Some(frame) = st.replay.pop_front() {
            return Some((Ok(frame), st));
        }
        tokio::select! {
            _ = st.ping.tick() => Some((Ok(Bytes::from_static(b": ping\n\n")), st)),
            res = st.sub.rx.recv() => match res {
                Ok(ev) => Some((Ok(ev.frame), st)),
                Err(RecvError::Lagged(skipped)) => {
                    st.logs.push(
                        "WARN",
                        "sse",
                        &format!("client stream lagged ({skipped} events)"),
                    );
                    Some((Ok(Bytes::from(format!(": lagged {skipped}\n\n"))), st))
                }
                Err(RecvError::Closed) => None,
            },
        }
    })
}

#[cfg(test)]
pub(crate) fn format_sse_frame(seq: &crate::events::SequencedEvent) -> String {
    let frame = crate::events::encode_sse_frame(seq.id, &seq.event);
    String::from_utf8_lossy(&frame).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventHub;
    use crate::types::{SseEvent, SseLcdSettingsData};
    use futures_util::StreamExt;
    use std::sync::Arc;

    #[tokio::test]
    async fn sse_replays_last_event_id_handles_lag_and_drops_cleanly() {
        let hub = Arc::new(EventHub::new());
        let ev = |ts: &str| {
            SseEvent::LcdSettings(SseLcdSettingsData {
                timestamp: ts.to_string(),
                otp_overlay_enabled: true,
                stealth: false,
                brightness: 100,
                screen_timeout_s: 60,
            })
        };
        let id1 = hub.publish(ev("2026-12-17T00:00:00.000Z"));
        let id2 = hub.publish(ev("2026-12-17T00:00:01.000Z"));
        assert_eq!(id2, id1 + 1);

        let (sub_ev, replay_ev) = hub.subscribe(Some(id1));
        assert_eq!(replay_ev.len(), 1);
        let frame = format_sse_frame(&replay_ev[0]);
        assert!(frame.starts_with(&format!("id: {id2}\nevent: LcdSettings\ndata: ")));
        assert!(frame.ends_with("\n\n"));
        drop(sub_ev);

        let (sub, replay) = hub.subscribe_frames(Some(id1));
        assert_eq!(replay.len(), 1);
        assert!(replay[0].starts_with(format!("id: {id2}\nevent: LcdSettings\ndata: ").as_bytes()));
        assert!(replay[0].ends_with(b"\n\n"));

        let mut stream = Box::pin(async_stream_sse(sub, replay, LogRing::new()));
        assert!(stream.next().await.is_some());
        for i in 0..80 {
            hub.publish(ev(&format!("2026-12-17T00:01:{i:02}.000Z")));
        }
        let next_item = stream.next().await.unwrap().unwrap();
        assert!(
            next_item.starts_with(b": lagged ")
                || next_item.starts_with(b"id: ")
                || next_item.as_ref() == b": ping\n\n"
        );
        drop(stream);
        assert_eq!(hub.subscriber_count(), 0);

        let (sub2, replay2) = hub.subscribe_frames(None);
        let resp = build_sse_response(sub2, replay2, LogRing::new());
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get("x-accel-buffering")
                .and_then(|v| v.to_str().ok()),
            Some("no")
        );
        drop(resp);
        assert_eq!(hub.subscriber_count(), 0);
    }
}
