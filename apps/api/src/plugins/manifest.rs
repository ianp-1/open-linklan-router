use std::fs::{self, File};
use std::io::Read;
use std::path::PathBuf;

use ring::digest::{Context as DigestContext, SHA256};
use subtle::ConstantTimeEq;

use crate::error::{AppError, AppResult};
pub use linklan_net::plugin_manifest::*;

pub async fn verify_plugin_binary(
    plugin_dir: PathBuf,
    rel_binary: String,
    expected_sha256: String,
) -> AppResult<PathBuf> {
    tokio::task::spawn_blocking(move || {
        validate_binary_relpath(&rel_binary)?;
        validate_sha256_hex(&expected_sha256)?;
        let canon_dir = fs::canonicalize(&plugin_dir)
            .map_err(|e| AppError::not_found(format!("plugin directory unavailable: {e}")))?;
        let canon_bin = fs::canonicalize(plugin_dir.join(&rel_binary))
            .map_err(|e| AppError::not_found(format!("plugin binary unavailable: {e}")))?;
        if canon_bin == canon_dir || !canon_bin.starts_with(&canon_dir) {
            return Err(AppError::forbidden(
                "plugin binary escapes plugin directory",
            ));
        }
        let meta = fs::metadata(&canon_bin)?;
        if !meta.is_file() {
            return Err(AppError::forbidden("plugin binary must be a regular file"));
        }
        #[cfg(unix)]
        if std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 == 0 {
            return Err(AppError::forbidden("plugin binary is not executable"));
        }
        let (mut file, mut hasher, mut buf) = (
            File::open(&canon_bin)?,
            DigestContext::new(&SHA256),
            [0u8; 16384],
        );
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let actual = hex::encode(hasher.finish().as_ref());
        if !bool::from(actual.as_bytes().ct_eq(expected_sha256.as_bytes())) {
            return Err(AppError::forbidden("plugin binary sha256 mismatch"));
        }
        Ok(canon_bin)
    })
    .await
    .map_err(|e| AppError::internal(format!("binary verify join error: {e}")))?
}
