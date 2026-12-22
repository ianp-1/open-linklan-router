use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH, VARY,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;

use crate::error::AppError;

use super::auth::{require_auth, PeerAddr, PeerInfo};
use super::http_cache::accepts_gzip;
use super::HttpContext;

use linklan_web_assets::{embedded_assets, EmbeddedAsset};

pub async fn serve_asset(
    State(ctx): State<HttpContext>,
    PeerInfo(peer): PeerInfo,
    req: Request,
) -> Response {
    serve_asset_with_ctx(ctx.app.args.web_dir.as_deref(), req, Some((&ctx, peer))).await
}

#[cfg(test)]
async fn serve_asset_inner(web_dir: Option<&Path>, req: Request) -> Response {
    serve_asset_with_ctx(web_dir, req, None).await
}

async fn serve_asset_with_ctx(
    web_dir: Option<&Path>,
    req: Request,
    auth_ctx: Option<(&HttpContext, Option<PeerAddr>)>,
) -> Response {
    let raw_path = req.uri().path();
    let norm = if raw_path == "/" {
        "/index.html"
    } else {
        raw_path
    };

    if norm == "/api" || norm.starts_with("/api/") || norm.starts_with("/_internal/") {
        return AppError::not_found(format!("unknown route: {norm}")).into_response();
    }

    if let Some(dir) = web_dir {
        return serve_from_disk(dir, norm, req.headers(), auth_ctx).await;
    }

    if norm == "/index.html" {
        if let Some(index) = find_asset("/index.html") {
            if let Some((ctx, peer)) = auth_ctx {
                return render_injected_embedded_index(index, ctx, peer, req.headers()).await;
            }
            return render_asset(index, req.headers(), norm);
        }
    }

    if let Some(asset) = find_asset(norm) {
        return render_asset(asset, req.headers(), norm);
    }

    if norm.starts_with("/assets/") || has_extension(norm) {
        return AppError::not_found(format!("asset not found: {norm}")).into_response();
    }

    if let Some(index) = find_asset("/index.html") {
        if let Some((ctx, peer)) = auth_ctx {
            return render_injected_embedded_index(index, ctx, peer, req.headers()).await;
        }
        return render_asset(index, req.headers(), "/index.html");
    }
    AppError::not_found("index.html not embedded").into_response()
}

fn index_template_parts(index: &'static EmbeddedAsset) -> Option<&'static (String, String)> {
    static PARTS: OnceLock<Option<(String, String)>> = OnceLock::new();
    PARTS
        .get_or_init(|| {
            let raw = if index.gzipped {
                let mut out = Vec::new();
                GzDecoder::new(index.bytes).read_to_end(&mut out).ok()?;
                out
            } else {
                index.bytes.to_vec()
            };
            let html = String::from_utf8(raw).ok()?;
            split_at_head_close(&html)
        })
        .as_ref()
}

fn split_at_head_close(html: &str) -> Option<(String, String)> {
    let idx = html.find("</head>")?;
    Some((html[..idx].to_string(), html[idx..].to_string()))
}

fn inject_into_index_html(html: &str, head_inject: &str) -> String {
    if let Some((before, after)) = split_at_head_close(html) {
        let mut out = String::with_capacity(before.len() + head_inject.len() + after.len());
        out.push_str(&before);
        out.push_str(head_inject);
        out.push_str(&after);
        out
    } else {
        html.to_string()
    }
}

async fn build_head_injection(
    ctx: &HttpContext,
    peer: Option<PeerAddr>,
    headers: &HeaderMap,
) -> (Option<String>, &'static str) {
    let authed = require_auth(ctx, headers, None, peer, &Method::GET, false)
        .await
        .is_ok();
    if authed {
        let snippet = ctx
            .bootstrap_cache
            .get_or_build(ctx)
            .await
            .ok()
            .map(|entry| {
                format!(
                    "<script id=\"__LINKLAN_BOOTSTRAP__\" type=\"application/json\">{}</script>",
                    entry.escaped_html_json
                )
            });
        (snippet, "private, no-store")
    } else {
        let mode = if ctx.auth.is_password_configured().await {
            "login"
        } else {
            "setup"
        };
        (
            Some(format!("<meta name=\"linklan-auth\" content=\"{mode}\" />")),
            "no-store",
        )
    }
}

async fn render_injected_embedded_index(
    index: &'static EmbeddedAsset,
    ctx: &HttpContext,
    peer: Option<PeerAddr>,
    headers: &HeaderMap,
) -> Response {
    let (snippet, cache_ctrl) = build_head_injection(ctx, peer, headers).await;
    let Some((before, after)) = index_template_parts(index) else {
        return render_asset(index, headers, "/index.html");
    };
    let html = match snippet {
        Some(tag) => {
            let mut out = String::with_capacity(before.len() + tag.len() + after.len());
            out.push_str(before);
            out.push_str(&tag);
            out.push_str(after);
            out
        }
        None => {
            let mut out = String::with_capacity(before.len() + after.len());
            out.push_str(before);
            out.push_str(after);
            out
        }
    };
    build_html_response(html.into_bytes(), headers, cache_ctrl)
}

fn build_html_response(bytes: Vec<u8>, headers: &HeaderMap, cache_ctrl: &'static str) -> Response {
    let wants_gzip = accepts_gzip(headers);
    let (body_bytes, gzipped) = if wants_gzip && bytes.len() >= 512 {
        match gzip_fast(&bytes) {
            Some(gz) if gz.len() < bytes.len() => (gz, true),
            _ => (bytes, false),
        }
    } else {
        (bytes, false)
    };
    let len_str = body_bytes.len().to_string();
    let mut resp = Response::new(Body::from(body_bytes));
    *resp.status_mut() = StatusCode::OK;
    insert_header(resp.headers_mut(), CONTENT_TYPE, "text/html; charset=utf-8");
    if gzipped {
        insert_header(resp.headers_mut(), CONTENT_ENCODING, "gzip");
    }
    insert_header(resp.headers_mut(), VARY, "Accept-Encoding");
    insert_header(resp.headers_mut(), CONTENT_LENGTH, &len_str);
    insert_header(resp.headers_mut(), CACHE_CONTROL, cache_ctrl);
    resp
}

fn cache_control_for_path(norm: &str) -> &'static str {
    if norm.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else if matches!(
        norm,
        "/favicon.svg"
            | "/favicon.ico"
            | "/favicon-32x32.png"
            | "/apple-touch-icon.png"
            | "/icon-192.png"
            | "/icon-512.png"
            | "/icon-512-maskable.png"
            | "/manifest.webmanifest"
    ) {
        "public, max-age=86400"
    } else {
        "no-cache"
    }
}

async fn serve_from_disk(
    dir: &Path,
    norm: &str,
    headers: &HeaderMap,
    auth_ctx: Option<(&HttpContext, Option<PeerAddr>)>,
) -> Response {
    let dir_buf = dir.to_path_buf();
    let rel = norm.trim_start_matches('/').to_string();
    let is_asset_or_ext = norm.starts_with("/assets/") || has_extension(norm);

    let resolved = tokio::task::spawn_blocking(move || -> Option<(PathBuf, Vec<u8>, bool)> {
        let base = std::fs::canonicalize(&dir_buf).ok()?;
        let candidate = base.join(&rel);
        if let Ok(canon) = std::fs::canonicalize(&candidate) {
            if canon.starts_with(&base) && canon.is_file() {
                let bytes = std::fs::read(&canon).ok()?;
                let immutable = rel.starts_with("assets/");
                return Some((canon, bytes, immutable));
            }
        }
        if is_asset_or_ext {
            return None;
        }
        let index = std::fs::canonicalize(base.join("index.html")).ok()?;
        if index.starts_with(&base) && index.is_file() {
            let bytes = std::fs::read(&index).ok()?;
            return Some((index, bytes, false));
        }
        None
    })
    .await
    .ok()
    .flatten();

    let Some((path, bytes, immutable)) = resolved else {
        return AppError::not_found(format!("asset not found: {norm}")).into_response();
    };
    let mime = mime_for_path(&path.to_string_lossy());
    if !immutable && mime.starts_with("text/html") {
        if let Some((ctx, peer)) = auth_ctx {
            let (snippet, cache_ctrl) = build_head_injection(ctx, peer, headers).await;
            let injected = match (snippet, std::str::from_utf8(&bytes)) {
                (Some(tag), Ok(html)) => inject_into_index_html(html, &tag).into_bytes(),
                _ => bytes,
            };
            return build_html_response(injected, headers, cache_ctrl);
        }
    }
    let cache_ctrl = if immutable {
        "public, max-age=31536000, immutable"
    } else {
        cache_control_for_path(norm)
    };
    let etag = fnv_etag(&bytes);
    if !immutable && etag_matches(headers, &etag) {
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::NOT_MODIFIED;
        insert_header(resp.headers_mut(), CACHE_CONTROL, cache_ctrl);
        insert_header(resp.headers_mut(), ETAG, &etag);
        return resp;
    }

    let wants_gzip = accepts_gzip(headers);
    let (body_bytes, gzipped) = if wants_gzip && bytes.len() >= 512 {
        match gzip_fast(&bytes) {
            Some(gz) if gz.len() < bytes.len() => (gz, true),
            _ => (bytes, false),
        }
    } else {
        (bytes, false)
    };

    let len_str = body_bytes.len().to_string();
    let mut resp = Response::new(Body::from(body_bytes));
    *resp.status_mut() = StatusCode::OK;
    insert_header(resp.headers_mut(), CONTENT_TYPE, mime);
    if gzipped {
        insert_header(resp.headers_mut(), CONTENT_ENCODING, "gzip");
    }
    insert_header(resp.headers_mut(), VARY, "Accept-Encoding");
    insert_header(resp.headers_mut(), CONTENT_LENGTH, &len_str);
    insert_header(resp.headers_mut(), CACHE_CONTROL, cache_ctrl);
    insert_header(resp.headers_mut(), ETAG, &etag);
    resp
}

fn fnv_etag(raw: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in raw {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("\"{h:016x}\"")
}

fn gzip_fast(raw: &[u8]) -> Option<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

fn find_asset(path: &str) -> Option<&'static EmbeddedAsset> {
    embedded_assets().iter().find(|a| a.path == path)
}

fn has_extension(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|seg| seg.contains('.'))
}

fn mime_for_path(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".webmanifest") {
        "application/manifest+json"
    } else if path.ends_with(".json") {
        "application/json"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".ico") {
        "image/x-icon"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else {
        "application/octet-stream"
    }
}

fn render_asset(asset: &'static EmbeddedAsset, headers: &HeaderMap, norm: &str) -> Response {
    let immutable = norm.starts_with("/assets/");
    let cache_ctrl = cache_control_for_path(norm);

    if !immutable && etag_matches(headers, asset.etag) {
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::NOT_MODIFIED;
        insert_header(resp.headers_mut(), CACHE_CONTROL, cache_ctrl);
        insert_header(resp.headers_mut(), ETAG, asset.etag);
        return resp;
    }

    let (body, body_len, is_gzipped, vary) = match (asset.gzipped, accepts_gzip(headers)) {
        (true, true) => (Body::from(asset.bytes), asset.bytes.len(), true, true),
        (true, false) => {
            let mut raw = Vec::new();
            if let Err(e) = GzDecoder::new(asset.bytes).read_to_end(&mut raw) {
                return AppError::internal(format!("decompress embedded asset {norm}: {e}"))
                    .into_response();
            }
            let len = raw.len();
            (Body::from(raw), len, false, true)
        }
        (false, _) => (Body::from(asset.bytes), asset.bytes.len(), false, false),
    };

    let len_str = body_len.to_string();
    let mut resp = Response::new(body);
    *resp.status_mut() = StatusCode::OK;
    insert_header(resp.headers_mut(), CONTENT_TYPE, asset.mime);
    if is_gzipped {
        insert_header(resp.headers_mut(), CONTENT_ENCODING, "gzip");
    }
    if vary {
        insert_header(resp.headers_mut(), VARY, "Accept-Encoding");
    }
    insert_header(resp.headers_mut(), CONTENT_LENGTH, &len_str);
    insert_header(resp.headers_mut(), CACHE_CONTROL, cache_ctrl);
    insert_header(resp.headers_mut(), ETAG, asset.etag);
    resp
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    raw.split(',')
        .map(str::trim)
        .any(|cand| cand == "*" || cand == etag || cand.strip_prefix("W/") == Some(etag))
}

fn insert_header(map: &mut HeaderMap, key: axum::http::header::HeaderName, val: &str) {
    if let Ok(hv) = HeaderValue::from_str(val) {
        map.insert(key, hv);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    #[test]
    fn cache_control_for_brand_icons_and_html() {
        for path in [
            "/favicon.svg",
            "/favicon.ico",
            "/favicon-32x32.png",
            "/apple-touch-icon.png",
            "/icon-192.png",
            "/icon-512.png",
            "/icon-512-maskable.png",
            "/manifest.webmanifest",
        ] {
            assert_eq!(
                cache_control_for_path(path),
                "public, max-age=86400",
                "{path}"
            );
        }
        assert_eq!(cache_control_for_path("/index.html"), "no-cache");
        assert_eq!(cache_control_for_path("/sw.js"), "no-cache");
        assert_eq!(
            mime_for_path("/sw.js"),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            cache_control_for_path("/assets/app.js"),
            "public, max-age=31536000, immutable"
        );
    }

    #[tokio::test]
    async fn static_assets_serve_etag_304_404_and_spa_fallback() {
        let req_gz = Request::builder()
            .uri("/")
            .header(axum::http::header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap();
        let resp_gz = serve_asset_inner(None, req_gz).await;
        assert_eq!(resp_gz.status(), StatusCode::OK);
        assert_eq!(resp_gz.headers().get(CACHE_CONTROL).unwrap(), "no-cache");
        assert_eq!(resp_gz.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(resp_gz.headers().get(VARY).unwrap(), "Accept-Encoding");
        let etag = resp_gz
            .headers()
            .get(ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let gz_body = axum::body::to_bytes(resp_gz.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let mut decoded = Vec::new();
        GzDecoder::new(&gz_body[..])
            .read_to_end(&mut decoded)
            .unwrap();
        assert!(decoded.starts_with(b"<!doctype html>"));

        let req_plain = Request::builder().uri("/").body(Body::empty()).unwrap();
        let resp_plain = serve_asset_inner(None, req_plain).await;
        assert_eq!(resp_plain.status(), StatusCode::OK);
        assert!(resp_plain.headers().get(CONTENT_ENCODING).is_none());
        assert_eq!(resp_plain.headers().get(VARY).unwrap(), "Accept-Encoding");
        let plain_len: usize = resp_plain
            .headers()
            .get(CONTENT_LENGTH)
            .unwrap()
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let plain_body = axum::body::to_bytes(resp_plain.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(plain_len, plain_body.len());
        assert_eq!(&plain_body[..], &decoded[..]);

        let req_q0 = Request::builder()
            .uri("/")
            .header(axum::http::header::ACCEPT_ENCODING, "gzip;q=0")
            .body(Body::empty())
            .unwrap();
        let resp_q0 = serve_asset_inner(None, req_q0).await;
        assert_eq!(resp_q0.status(), StatusCode::OK);
        assert!(resp_q0.headers().get(CONTENT_ENCODING).is_none());

        let req_304 = Request::builder()
            .uri("/")
            .header(IF_NONE_MATCH, &etag)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            serve_asset_inner(None, req_304).await.status(),
            StatusCode::NOT_MODIFIED
        );

        let req_spa = Request::builder()
            .uri("/settings/updates")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            serve_asset_inner(None, req_spa).await.status(),
            StatusCode::OK
        );

        let req_missing = Request::builder()
            .uri("/assets/nonexistent.js")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            serve_asset_inner(None, req_missing).await.status(),
            StatusCode::NOT_FOUND
        );

        let req_api = Request::builder()
            .uri("/api/nonexistent")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            serve_asset_inner(None, req_api).await.status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn raw_embedded_asset_serves_uncompressed_bytes_even_when_gzip_accepted() {
        const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        static RAW_PNG: EmbeddedAsset = EmbeddedAsset {
            path: "/favicon-32x32.png",
            mime: "image/png",
            etag: "\"0123456789abcdef\"",
            bytes: PNG_BYTES,
            gzipped: false,
        };

        for accept in [None, Some("gzip")] {
            let mut headers = HeaderMap::new();
            if let Some(val) = accept {
                headers.insert(
                    axum::http::header::ACCEPT_ENCODING,
                    HeaderValue::from_static(val),
                );
            }
            let resp = render_asset(&RAW_PNG, &headers, "/favicon-32x32.png");
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(resp.headers().get(CONTENT_TYPE).unwrap(), "image/png");
            assert!(resp.headers().get(CONTENT_ENCODING).is_none());
            assert!(resp.headers().get(VARY).is_none());
            assert_eq!(
                resp.headers().get(CONTENT_LENGTH).unwrap(),
                &PNG_BYTES.len().to_string()
            );
            let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
            assert_eq!(&body[..], PNG_BYTES);
        }
    }

    #[tokio::test]
    async fn web_dir_serves_disk_files_spa_fallback_and_blocks_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let dist = tmp.path().join("dist");
        let assets = dist.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(dist.join("index.html"), "<html>ok</html>").unwrap();
        std::fs::write(assets.join("app.js"), "console.log(1);").unwrap();
        std::fs::write(tmp.path().join("secret.txt"), "nope").unwrap();

        let r_idx = serve_asset_inner(
            Some(&dist),
            Request::builder().uri("/").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(r_idx.status(), StatusCode::OK);
        assert!(r_idx.headers().get(CONTENT_ENCODING).is_none());

        let r_js = serve_asset_inner(
            Some(&dist),
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r_js.status(), StatusCode::OK);
        assert_eq!(
            r_js.headers().get(CACHE_CONTROL).unwrap(),
            "public, max-age=31536000, immutable"
        );

        let r_spa = serve_asset_inner(
            Some(&dist),
            Request::builder()
                .uri("/network/tailscale")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r_spa.status(), StatusCode::OK);

        let r_trav = serve_asset_inner(
            Some(&dist),
            Request::builder()
                .uri("/../secret.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r_trav.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn index_html_injects_auth_meta_when_unauth_and_bootstrap_only_when_authed() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _tokens) = crate::test_support::test_app_state(tmp.path());
        let (base, handle) = crate::httpd::spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let r_setup = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(r_setup.status(), StatusCode::OK);
        assert_eq!(r_setup.headers().get(CACHE_CONTROL).unwrap(), "no-store");
        assert!(r_setup.headers().get(ETAG).is_none());
        let html_setup = r_setup.text().await.unwrap();
        assert!(html_setup.contains(r#"<meta name="linklan-auth" content="setup" />"#));
        assert!(!html_setup.contains("__LINKLAN_BOOTSTRAP__"));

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
            .get(axum::http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let r_login = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(r_login.status(), StatusCode::OK);
        let html_login = r_login.text().await.unwrap();
        assert!(html_login.contains(r#"<meta name="linklan-auth" content="login" />"#));
        assert!(!html_login.contains("__LINKLAN_BOOTSTRAP__"));

        let r_auth = client
            .get(format!("{base}/"))
            .header(axum::http::header::COOKIE, &cookie_kv)
            .header(axum::http::header::ACCEPT_ENCODING, "gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(r_auth.status(), StatusCode::OK);
        assert_eq!(
            r_auth.headers().get(CACHE_CONTROL).unwrap(),
            "private, no-store"
        );
        assert_eq!(r_auth.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        let gz = r_auth.bytes().await.unwrap();
        let mut html_auth = String::new();
        GzDecoder::new(&gz[..])
            .read_to_string(&mut html_auth)
            .unwrap();
        assert!(!html_auth.contains("linklan-auth"));
        let start = html_auth
            .find(r#"<script id="__LINKLAN_BOOTSTRAP__" type="application/json">"#)
            .expect("inline bootstrap script");
        let after = &html_auth
            [start + r#"<script id="__LINKLAN_BOOTSTRAP__" type="application/json">"#.len()..];
        let end = after.find("</script>").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&after[..end]).unwrap();
        assert!(parsed.get("status").is_some());
        assert!(parsed.get("history").is_some());

        let r_bs1 = client
            .get(format!("{base}/api/bootstrap"))
            .header(axum::http::header::COOKIE, &cookie_kv)
            .header(axum::http::header::ACCEPT_ENCODING, "gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(r_bs1.status(), StatusCode::OK);
        assert_eq!(r_bs1.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        let etag1 = r_bs1
            .headers()
            .get(ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        let r_bs304 = client
            .get(format!("{base}/api/bootstrap"))
            .header(axum::http::header::COOKIE, &cookie_kv)
            .header(IF_NONE_MATCH, &etag1)
            .send()
            .await
            .unwrap();
        assert_eq!(r_bs304.status(), StatusCode::NOT_MODIFIED);
        assert!(r_bs304.bytes().await.unwrap().is_empty());

        let put_obs = client
            .put(format!("{base}/api/settings/observability"))
            .header(axum::http::header::HOST, "127.0.0.1:9090")
            .header(axum::http::header::ORIGIN, "http://127.0.0.1:9090")
            .header(axum::http::header::COOKIE, &cookie_kv)
            .header("content-type", "application/json")
            .body(
                r#"{"enabled":false,"endpoint":"https://otel.example.com","service_name":"linklan-perf-test","traces_enabled":false,"logs_enabled":false,"metrics_enabled":false,"log_level":"info","metrics_interval_s":60}"#,
            )
            .send()
            .await
            .unwrap();
        assert_eq!(put_obs.status(), StatusCode::OK);

        let r_bs2 = client
            .get(format!("{base}/api/bootstrap"))
            .header(axum::http::header::COOKIE, &cookie_kv)
            .header(IF_NONE_MATCH, &etag1)
            .send()
            .await
            .unwrap();
        assert_eq!(r_bs2.status(), StatusCode::OK);
        let etag2 = r_bs2
            .headers()
            .get(ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_ne!(etag1, etag2);

        handle.abort();
    }
}
