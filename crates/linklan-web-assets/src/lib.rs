include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

#[inline(never)]
pub fn embedded_assets() -> &'static [EmbeddedAsset] {
    EMBEDDED_ASSETS
}

#[cfg(test)]
mod tests {
    use super::embedded_assets;

    #[test]
    fn embedded_assets_include_shell_and_exclude_maps_and_fonts() {
        let assets = embedded_assets();
        assert!(assets.iter().any(|a| a.path == "/index.html"));
        assert!(assets.iter().any(|a| a.path == "/manifest.webmanifest"));
        for asset in assets {
            let lower = asset.path.to_ascii_lowercase();
            assert!(!lower.ends_with(".map"), "sourcemap leaked: {}", asset.path);
            assert!(!lower.ends_with(".woff2"), "woff2 leaked: {}", asset.path);
            assert!(!lower.ends_with(".woff"), "woff leaked: {}", asset.path);
        }
    }
}
