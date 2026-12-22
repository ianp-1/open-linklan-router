use std::io::Write;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Request;
use axum::http::header::{
    ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, ETAG, IF_NONE_MATCH, VARY,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use flate2::write::GzEncoder;
use flate2::Compression;
use futures_util::StreamExt;

const MAX_BUFFERED_BODY_BYTES: usize = 512 * 1024;
pub(super) const MIN_GZIP_BYTES: usize = 512;

pub async fn api_cache_and_compression_middleware(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let eligible =
        req.method() == Method::GET && path.starts_with("/api/") && path != "/api/events";
    if !eligible {
        return next.run(req).await;
    }

    let if_none_match = req
        .headers()
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let wants_gzip = accepts_gzip(req.headers());

    let mut resp = next.run(req).await;
    if resp.status() != StatusCode::OK
        || resp.headers().contains_key(CONTENT_ENCODING)
        || resp.headers().contains_key(ETAG)
    {
        return resp;
    }

    let (mut parts, body) = resp.into_parts();
    let header_exceeds = parts
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .is_some_and(|len| len > MAX_BUFFERED_BODY_BYTES);
    if header_exceeds || body.size_hint().lower() > MAX_BUFFERED_BODY_BYTES as u64 {
        return Response::from_parts(parts, body);
    }

    let mut stream = body.into_data_stream();
    let mut chunks: Vec<Bytes> = Vec::new();
    let mut total: usize = 0;
    while let Some(next_chunk) = stream.next().await {
        match next_chunk {
            Ok(chunk) => {
                total = total.saturating_add(chunk.len());
                chunks.push(chunk);
                if total > MAX_BUFFERED_BODY_BYTES {
                    let replay =
                        futures_util::stream::iter(chunks.into_iter().map(Ok::<_, axum::Error>))
                            .chain(stream);
                    return Response::from_parts(parts, Body::from_stream(replay));
                }
            }
            Err(err) => {
                let replay =
                    futures_util::stream::iter(chunks.into_iter().map(Ok::<_, axum::Error>))
                        .chain(futures_util::stream::once(async move { Err(err) }));
                return Response::from_parts(parts, Body::from_stream(replay));
            }
        }
    }

    let bytes = match chunks.len() {
        0 => Bytes::new(),
        1 => chunks.pop().unwrap_or_default(),
        _ => {
            let mut merged = Vec::with_capacity(total);
            for chunk in chunks {
                merged.extend_from_slice(&chunk);
            }
            Bytes::from(merged)
        }
    };

    let etag = weak_fnv_etag(&bytes);
    parts
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    parts
        .headers
        .insert(VARY, HeaderValue::from_static("Accept-Encoding"));
    if let Ok(hv) = HeaderValue::from_str(&etag) {
        parts.headers.insert(ETAG, hv);
    }

    if if_none_match
        .as_deref()
        .is_some_and(|raw| etag_matches(raw, &etag))
    {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }

    if wants_gzip && bytes.len() >= MIN_GZIP_BYTES {
        if let Some(gz) = gzip_fast(&bytes) {
            if gz.len() < bytes.len() {
                parts
                    .headers
                    .insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                if let Ok(len) = HeaderValue::from_str(&gz.len().to_string()) {
                    parts.headers.insert(CONTENT_LENGTH, len);
                }
                return Response::from_parts(parts, Body::from(gz));
            }
        }
    }

    if let Ok(len) = HeaderValue::from_str(&bytes.len().to_string()) {
        parts.headers.insert(CONTENT_LENGTH, len);
    }
    resp = Response::from_parts(parts, Body::from(bytes));
    resp
}

pub(super) fn weak_fnv_etag(raw: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in raw {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    let mut buf = [0u8; 20];
    buf[0] = b'W';
    buf[1] = b'/';
    buf[2] = b'"';
    for i in 0..16 {
        let shift = 60 - i * 4;
        buf[3 + i] = HEX[((h >> shift) & 0x0f) as usize];
    }
    buf[19] = b'"';
    // SAFETY: All bytes are ASCII.
    unsafe { std::str::from_utf8_unchecked(&buf) }.to_string()
}

pub(super) fn etag_matches(header_raw: &str, current: &str) -> bool {
    let strong = current.strip_prefix("W/").unwrap_or(current);
    header_raw.split(',').map(str::trim).any(|cand| {
        cand == "*" || cand == current || cand == strong || cand.strip_prefix("W/") == Some(strong)
    })
}

#[inline]
fn is_q_zero_param(param: &str) -> bool {
    let mut bytes = param.bytes().filter(|b| *b != b' ');
    let Some(q) = bytes.next() else {
        return false;
    };
    if !q.eq_ignore_ascii_case(&b'q') || bytes.next() != Some(b'=') || bytes.next() != Some(b'0') {
        return false;
    }
    match bytes.next() {
        None => true,
        Some(b'.') => {
            let mut zeros = 0usize;
            for b in bytes {
                if b != b'0' || zeros >= 3 {
                    return false;
                }
                zeros += 1;
            }
            zeros > 0
        }
        Some(_) => false,
    }
}

pub(super) fn accepts_gzip(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(ACCEPT_ENCODING).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    raw.split(',').any(|part| {
        let mut segs = part.split(';').map(str::trim);
        let enc = segs.next().unwrap_or("");
        if !enc.eq_ignore_ascii_case("gzip") {
            return false;
        }
        !segs.any(is_q_zero_param)
    })
}

fn gzip_fast(raw: &[u8]) -> Option<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::with_capacity(raw.len() / 3 + 64), Compression::fast());
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use axum::body::to_bytes;
    use axum::routing::get;
    use axum::Router;
    use flate2::read::GzDecoder;

    use super::*;

    fn test_router() -> Router {
        let large = "x".repeat(1200);
        let huge_fixed = "A".repeat(MAX_BUFFERED_BODY_BYTES + 64 * 1024);
        Router::new()
            .route("/api/sample", get(move || async move { large.clone() }))
            .route("/api/events", get(|| async { "data: ping\n\n" }))
            .route(
                "/api/diagnostics/bundle",
                get(move || async move { huge_fixed.clone() }),
            )
            .route(
                "/api/sms",
                get(|| async {
                    let chunks: Vec<Result<Bytes, std::io::Error>> = (0..10u8)
                        .map(|i| Ok(Bytes::from(vec![b'a' + i; 64 * 1024])))
                        .collect();
                    Body::from_stream(futures_util::stream::iter(chunks))
                }),
            )
            .layer(axum::middleware::from_fn(
                api_cache_and_compression_middleware,
            ))
    }

    async fn call(app: Router, req: Request) -> Response {
        crate::config::ensure_ring_tls();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut rb = client.request(req.method().clone(), format!("http://{addr}{}", req.uri()));
        for (k, v) in req.headers() {
            rb = rb.header(k, v);
        }
        let r = rb.send().await.unwrap();
        let mut out = Response::builder().status(r.status());
        for (k, v) in r.headers() {
            out = out.header(k, v);
        }
        let body = r.bytes().await.unwrap();
        srv.abort();
        out.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn api_middleware_sets_etag_returns_304_gzips_and_bypasses_sse() {
        let app = test_router();
        let r1 = call(
            app.clone(),
            Request::builder()
                .uri("/api/sample")
                .header(ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(r1.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        let etag = r1
            .headers()
            .get(ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let gz_bytes = to_bytes(r1.into_body(), 16 * 1024).await.unwrap();
        assert!(gz_bytes.len() < 1200);
        let mut dec = GzDecoder::new(&gz_bytes[..]);
        let mut plain = String::new();
        dec.read_to_string(&mut plain).unwrap();
        assert_eq!(plain.len(), 1200);

        let r2 = call(
            app.clone(),
            Request::builder()
                .uri("/api/sample")
                .header(IF_NONE_MATCH, &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r2.status(), StatusCode::NOT_MODIFIED);
        assert!(to_bytes(r2.into_body(), 1024).await.unwrap().is_empty());

        let sse = call(
            app,
            Request::builder()
                .uri("/api/events")
                .header(ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(sse.status(), StatusCode::OK);
        assert!(sse.headers().get(ETAG).is_none());
        assert!(sse.headers().get(CONTENT_ENCODING).is_none());
    }

    #[tokio::test]
    async fn api_middleware_streams_over_512kib_fixed_and_chunked_bodies_unmodified() {
        let app = test_router();

        let fixed_resp = call(
            app.clone(),
            Request::builder()
                .uri("/api/diagnostics/bundle")
                .header(ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(fixed_resp.status(), StatusCode::OK);
        assert!(fixed_resp.headers().get(ETAG).is_none());
        assert!(fixed_resp.headers().get(CONTENT_ENCODING).is_none());
        let fixed_bytes = to_bytes(fixed_resp.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(fixed_bytes.len(), MAX_BUFFERED_BODY_BYTES + 64 * 1024);
        assert!(fixed_bytes.iter().all(|&b| b == b'A'));

        let stream_resp = call(
            app,
            Request::builder()
                .uri("/api/sms")
                .header(ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(stream_resp.status(), StatusCode::OK);
        assert!(stream_resp.headers().get(ETAG).is_none());
        assert!(stream_resp.headers().get(CONTENT_ENCODING).is_none());
        let stream_bytes = to_bytes(stream_resp.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(stream_bytes.len(), 10 * 64 * 1024);
        for i in 0..10usize {
            let slice = &stream_bytes[i * 64 * 1024..(i + 1) * 64 * 1024];
            assert!(slice.iter().all(|&b| b == b'a' + (i as u8)));
        }
    }
}
