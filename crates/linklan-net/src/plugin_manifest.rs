use std::collections::{BTreeMap, BTreeSet};

pub use linklan_types::plugins::{
    PluginCapability, PluginConfigField, PluginConfigFieldType, PluginManifest,
};
use linklan_types::{DomainError, DomainResult};

pub const MIN_UNPRIVILEGED_PORT: u16 = 1024;
pub const AGENT_LISTEN_PORT: u16 = 9090;

pub fn validate_plugin_id(id: &str) -> DomainResult<()> {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return Err(DomainError::bad_request(
            "plugin id must be 1..=32 lowercase alphanumeric or hyphen chars",
        ));
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err(DomainError::bad_request(
            "plugin id must start with a lowercase letter or digit",
        ));
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(DomainError::bad_request(
            "plugin id may only contain lowercase letters, digits, and hyphens",
        ));
    }
    Ok(())
}

pub fn validate_binary_relpath(rel: &str) -> DomainResult<()> {
    if rel.is_empty() {
        return Err(DomainError::bad_request(
            "plugin binary path cannot be empty",
        ));
    }
    if rel.starts_with('/') || std::path::Path::new(rel).is_absolute() {
        return Err(DomainError::bad_request(
            "plugin binary path must be relative",
        ));
    }
    if rel.contains('\0') || rel.contains('\\') || rel.chars().any(char::is_control) {
        return Err(DomainError::bad_request(
            "plugin binary path contains forbidden characters",
        ));
    }
    for segment in rel.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(DomainError::bad_request(
                "plugin binary path must not contain empty, '.', or '..' segments",
            ));
        }
    }
    Ok(())
}

pub fn validate_sha256_hex(digest: &str) -> DomainResult<()> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(DomainError::bad_request(
            "plugin sha256 must be exactly 64 lowercase hex characters",
        ));
    }
    Ok(())
}

pub fn validate_env_map(env: &BTreeMap<String, String>) -> DomainResult<()> {
    for (key, value) in env {
        if key.is_empty() || key.contains('\0') || !is_valid_env_key(key) {
            return Err(DomainError::bad_request(format!(
                "invalid plugin env key '{key}'"
            )));
        }
        if value.contains('\0') {
            return Err(DomainError::bad_request(format!(
                "plugin env value for '{key}' contains a NUL byte"
            )));
        }
        let upper = key.to_ascii_uppercase();
        if is_forbidden_env_key(&upper) {
            return Err(DomainError::bad_request(format!(
                "forbidden plugin env key '{key}'"
            )));
        }
    }
    Ok(())
}

fn is_valid_env_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && rest.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn is_forbidden_env_key(upper: &str) -> bool {
    upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || matches!(
            upper,
            "GLIBC_TUNABLES"
                | "GCONV_PATH"
                | "HOSTALIASES"
                | "LOCALDOMAIN"
                | "RES_OPTIONS"
                | "LOCPATH"
                | "NLSPATH"
                | "MALLOC_TRACE"
                | "HOME"
                | "XDG_CACHE_HOME"
                | "PLUGIN_DATA_DIR"
                | "TMPDIR"
                | "PATH"
                | "IFS"
                | "ENV"
                | "BASH_ENV"
                | "SHELLOPTS"
                | "BASHOPTS"
        )
}

fn validate_ui_port(port: u16) -> DomainResult<()> {
    if port == 0 || port < MIN_UNPRIVILEGED_PORT || port == AGENT_LISTEN_PORT {
        return Err(DomainError::bad_request(format!(
            "plugin ui_port {port} is disallowed (must be {MIN_UNPRIVILEGED_PORT}..=65535 and != {AGENT_LISTEN_PORT})"
        )));
    }
    Ok(())
}

fn validate_config_key(key: &str) -> DomainResult<()> {
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return Err(DomainError::bad_request(
            "config field key must be 1..=64 characters",
        ));
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_')
        || !bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        return Err(DomainError::bad_request(format!(
            "invalid config field key '{key}'"
        )));
    }
    Ok(())
}

pub fn validate_config_value(
    field: &PluginConfigField,
    value: &serde_json::Value,
) -> DomainResult<()> {
    let ok = match field.field_type {
        PluginConfigFieldType::String | PluginConfigFieldType::Secret => value.is_string(),
        PluginConfigFieldType::Integer => value.is_i64() || value.is_u64(),
        PluginConfigFieldType::Boolean => value.is_boolean(),
        PluginConfigFieldType::Select => value
            .as_str()
            .is_some_and(|choice| field.options.iter().any(|opt| opt == choice)),
    };
    if !ok {
        return Err(DomainError::bad_request(format!(
            "invalid value for config field '{}'",
            field.key
        )));
    }
    Ok(())
}

pub fn validate_manifest(manifest: &PluginManifest) -> DomainResult<()> {
    validate_plugin_id(&manifest.id)?;
    let name = manifest.name.trim();
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(DomainError::bad_request(
            "plugin name must be 1..=128 non-control characters",
        ));
    }
    let version = manifest.version.trim();
    if version.is_empty() || version.len() > 64 || version.chars().any(char::is_control) {
        return Err(DomainError::bad_request(
            "plugin version must be 1..=64 non-control characters",
        ));
    }
    validate_binary_relpath(&manifest.binary)?;
    validate_sha256_hex(&manifest.sha256)?;
    if manifest.args.iter().any(|a| a.contains('\0')) {
        return Err(DomainError::bad_request(
            "plugin args must not contain NUL bytes",
        ));
    }
    validate_env_map(&manifest.env)?;

    if let Some(port) = manifest.ui_port {
        validate_ui_port(port)?;
    }
    if manifest.has_capability(PluginCapability::UiProxy) && manifest.ui_port.is_none() {
        return Err(DomainError::bad_request(
            "ui_proxy plugin must declare ui_port",
        ));
    }
    if let Some(port) = manifest.dns_port {
        if port == 0 || port == AGENT_LISTEN_PORT {
            return Err(DomainError::bad_request(format!(
                "plugin dns_port {port} is disallowed"
            )));
        }
    }
    if manifest.max_rss_mb == Some(0) {
        return Err(DomainError::bad_request(
            "plugin max_rss_mb must be at least 1 when set",
        ));
    }

    let mut seen_keys = BTreeSet::new();
    for field in &manifest.config_fields {
        validate_config_key(&field.key)?;
        if !seen_keys.insert(field.key.as_str()) {
            return Err(DomainError::bad_request(format!(
                "duplicate config field key '{}'",
                field.key
            )));
        }
        if field.label.trim().is_empty() {
            return Err(DomainError::bad_request(format!(
                "config field '{}' requires a non-empty label",
                field.key
            )));
        }
        if field.field_type == PluginConfigFieldType::Select && field.options.is_empty() {
            return Err(DomainError::bad_request(format!(
                "select config field '{}' requires non-empty options",
                field.key
            )));
        }
        if let Some(default_val) = &field.default {
            validate_config_value(field, default_val)?;
        }
    }
    Ok(())
}

pub fn parse_manifest_toml(raw: &str) -> DomainResult<PluginManifest> {
    let manifest: PluginManifest = toml::from_str(raw)
        .map_err(|e| DomainError::bad_request(format!("invalid plugin manifest toml: {e}")))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    fn test_manifest(id: &str, sha: &str, extra: &str) -> String {
        format!(
            "id = \"{id}\"\nname = \"Demo\"\nversion = \"1.0.0\"\n\
             binary = \"bin/plugin.sh\"\nsha256 = \"{sha}\"\n{extra}\n"
        )
    }

    #[test]
    fn validates_plugin_id_and_binary_relpath() {
        for ok in ["a", "0", "my-plugin-1", "a1234567890123456789012345678901"] {
            assert!(validate_plugin_id(ok).is_ok(), "expected ok for {ok}");
        }
        for bad in [
            "",
            "Upper",
            "-lead",
            "under_score",
            "../escape",
            "a/b",
            "a\\b",
            "a12345678901234567890123456789012",
        ] {
            assert!(validate_plugin_id(bad).is_err(), "expected err for {bad}");
        }
        for ok in ["plugin", "bin/plugin", "a/b/c-1.bin"] {
            assert!(validate_binary_relpath(ok).is_ok(), "expected ok for {ok}");
        }
        for bad in [
            "",
            "/bin/sh",
            "../plugin",
            "bin/../plugin",
            "./plugin",
            "bin//plugin",
            "bin/",
            "bin\\plugin",
            "bin/\0bad",
        ] {
            assert!(
                validate_binary_relpath(bad).is_err(),
                "expected err for {bad}"
            );
        }
    }

    #[test]
    fn validates_manifest_ports_sha_and_env_injections() {
        let sha = hex::encode(Sha256::digest(b"ok"));
        let valid = test_manifest(
            "demo-ui",
            &sha,
            "capabilities = [\"ui_proxy\", \"background\"]\nui_port = 1024\nmax_rss_mb = 64\nautostart = true\n[env]\nCUSTOM_FLAG = \"1\"\n",
        );
        let parsed = parse_manifest_toml(&valid).unwrap();
        assert!(parsed.has_capability(PluginCapability::UiProxy));
        assert_eq!(parsed.ui_port, Some(1024));

        for bad_port in [0u16, 80, 53, 1023, 9090] {
            let raw = test_manifest(
                "demo-ui",
                &sha,
                &format!("capabilities = [\"ui_proxy\"]\nui_port = {bad_port}\n"),
            );
            assert!(parse_manifest_toml(&raw).is_err(), "port {bad_port}");
        }
        let no_port = test_manifest("demo-ui", &sha, "capabilities = [\"ui_proxy\"]\n");
        assert!(parse_manifest_toml(&no_port).is_err());
        assert!(parse_manifest_toml(&test_manifest("demo-ui", &sha.to_uppercase(), "")).is_err());
        assert!(parse_manifest_toml(&test_manifest("demo-ui", "deadbeef", "")).is_err());

        for bad_env in [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "ld_audit",
            "DYLD_INSERT_LIBRARIES",
            "HOME",
            "XDG_CACHE_HOME",
            "PLUGIN_DATA_DIR",
            "PATH",
        ] {
            let raw = test_manifest("demo-ui", &sha, &format!("[env]\n{bad_env} = \"evil\"\n"));
            assert!(parse_manifest_toml(&raw).is_err(), "env {bad_env}");
        }
        let mut env_nul = BTreeMap::new();
        env_nul.insert("OK_KEY".to_string(), "a\0b".to_string());
        assert!(validate_env_map(&env_nul).is_err());
    }
}
