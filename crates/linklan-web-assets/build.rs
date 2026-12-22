use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::write::GzEncoder;
use flate2::Compression;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let web_dist = manifest_dir.join("../../apps/web/dist");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let dest = out_dir.join("embedded_assets.rs");

    println!("cargo:rerun-if-env-changed=LINKLAN_SKIP_WEB_DIST");
    let skip_web_dist = env::var("LINKLAN_SKIP_WEB_DIST").as_deref() == Ok("1");

    let mut entries: Vec<(String, String, String, Vec<u8>, bool)> = Vec::new();
    if !skip_web_dist && web_dist.join("index.html").is_file() {
        println!("cargo:rerun-if-changed={}", web_dist.display());
        collect_dir(&web_dist, &web_dist, &mut entries);
    } else {
        if !skip_web_dist {
            println!("cargo:rerun-if-changed={}", web_dist.display());
        }
        let html = br#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>open-linklan</title><link rel="manifest" href="/manifest.webmanifest"></head><body><div id="root">open-linklan agent</div></body></html>"#;
        let manifest = br##"{"name":"open-linklan","short_name":"linklan","start_url":"/","display":"standalone","theme_color":"#09090b","background_color":"#09090b"}"##;
        let (html_bytes, html_gz) = pack_asset(html);
        entries.push((
            "/index.html".to_string(),
            "text/html; charset=utf-8".to_string(),
            fnv_etag(html),
            html_bytes,
            html_gz,
        ));
        let (manifest_bytes, manifest_gz) = pack_asset(manifest);
        entries.push((
            "/manifest.webmanifest".to_string(),
            "application/manifest+json".to_string(),
            fnv_etag(manifest),
            manifest_bytes,
            manifest_gz,
        ));
    }

    let mut out = File::create(&dest).expect("create embedded_assets.rs");
    writeln!(
        out,
        "pub struct EmbeddedAsset {{ pub path: &'static str, pub mime: &'static str, pub etag: &'static str, pub bytes: &'static [u8], pub gzipped: bool }}"
    )
    .unwrap();
    writeln!(out, "pub static EMBEDDED_ASSETS: &[EmbeddedAsset] = &[").unwrap();
    for (url_path, mime, etag, bytes, gzipped) in &entries {
        let ext = if *gzipped { "gz" } else { "bin" };
        let bin_name = format!("asset_{}.{ext}", etag.trim_matches('"'));
        let bin_path = out_dir.join(&bin_name);
        fs::write(&bin_path, bytes).expect("write embedded asset");
        writeln!(
            out,
            "    EmbeddedAsset {{ path: {:?}, mime: {:?}, etag: {:?}, bytes: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{}\")), gzipped: {} }},",
            url_path, mime, etag, bin_name, gzipped
        )
        .unwrap();
    }
    writeln!(out, "];").unwrap();
}

fn is_excluded_asset(rel_str: &str) -> bool {
    let lower = rel_str.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    matches!(file_name, ".ds_store" | "thumbs.db")
        || lower.ends_with(".map")
        || lower.ends_with(".woff2")
        || lower.ends_with(".woff")
        || lower.ends_with(".ttf")
        || lower.ends_with(".eot")
}

fn collect_dir(base: &Path, dir: &Path, out: &mut Vec<(String, String, String, Vec<u8>, bool)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_dir(base, &path, out);
        } else if path.is_file() {
            let rel = path.strip_prefix(base).unwrap();
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if is_excluded_asset(&rel_str) {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            let raw = fs::read(&path).expect("read web asset");
            let url_path = format!("/{rel_str}");
            let mime = mime_for(&rel_str);
            let etag = fnv_etag(&raw);
            let (bytes, gzipped) = pack_asset(&raw);
            out.push((url_path, mime.to_string(), etag, bytes, gzipped));
        }
    }
}

fn pack_asset(raw: &[u8]) -> (Vec<u8>, bool) {
    let gz = gzip_bytes(raw);
    if gz.len() < raw.len() {
        (gz, true)
    } else {
        (raw.to_vec(), false)
    }
}

fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(raw).unwrap();
    enc.finish().unwrap()
}

fn fnv_etag(raw: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in raw {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("\"{h:016x}\"")
}

fn mime_for(path: &str) -> &'static str {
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
