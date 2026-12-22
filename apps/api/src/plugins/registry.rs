use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde_json::json;

use crate::config::write_atomic_bytes;
use crate::error::{AppError, AppResult};
use crate::plugins::manifest::{
    parse_manifest_toml, validate_config_value, validate_plugin_id, PluginCapability,
    PluginConfigFieldType, PluginManifest,
};
use crate::plugins::supervisor::{PluginRuntimeStatus, SidecarSupervisor};
pub use linklan_types::plugins::{
    PluginConfigEntry, PluginConfigView, PluginDetail, PluginSummary,
};

const SECRET_MASK: &str = "••••••";

#[derive(Clone)]
pub struct PluginRegistry {
    data_dir: PathBuf,
    plugins: Arc<RwLock<BTreeMap<String, Arc<SidecarSupervisor>>>>,
}

impl PluginRegistry {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            plugins: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.data_dir.join("plugins")
    }

    pub async fn discover(&self) -> AppResult<Vec<PluginSummary>> {
        let plugins_dir = self.plugins_dir();
        let discovered = tokio::task::spawn_blocking(move || scan_plugins_dir(&plugins_dir))
            .await
            .map_err(|e| AppError::internal(format!("plugin discover join error: {e}")))??;

        if let Ok(mut map) = self.plugins.write() {
            for (manifest, dir) in discovered {
                let keep_existing = map
                    .get(&manifest.id)
                    .is_some_and(|existing| existing.manifest() == &manifest);
                if !keep_existing {
                    let is_running = map
                        .get(&manifest.id)
                        .is_some_and(|existing| existing.is_running());
                    if !is_running {
                        map.insert(
                            manifest.id.clone(),
                            Arc::new(SidecarSupervisor::new(manifest, dir)),
                        );
                    }
                }
            }
        }
        Ok(self.summaries())
    }

    pub fn list(&self) -> Vec<PluginDetail> {
        let Ok(map) = self.plugins.read() else {
            return Vec::new();
        };
        map.values()
            .map(|sup| PluginDetail {
                manifest: sup.manifest().clone(),
                status: sup.status(),
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> AppResult<PluginDetail> {
        let sup = self.supervisor(id)?;
        Ok(PluginDetail {
            manifest: sup.manifest().clone(),
            status: sup.status(),
        })
    }

    fn read_plugins(
        &self,
    ) -> AppResult<std::sync::RwLockReadGuard<'_, BTreeMap<String, Arc<SidecarSupervisor>>>> {
        self.plugins
            .read()
            .map_err(|_| AppError::internal("plugin registry lock poisoned"))
    }

    fn write_plugins(
        &self,
    ) -> AppResult<std::sync::RwLockWriteGuard<'_, BTreeMap<String, Arc<SidecarSupervisor>>>> {
        self.plugins
            .write()
            .map_err(|_| AppError::internal("plugin registry lock poisoned"))
    }

    pub fn supervisor(&self, id: &str) -> AppResult<Arc<SidecarSupervisor>> {
        validate_plugin_id(id)?;
        self.read_plugins()?
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::not_found(format!("plugin '{id}' not found")))
    }

    pub fn summaries(&self) -> Vec<PluginSummary> {
        let Ok(map) = self.plugins.read() else {
            return Vec::new();
        };
        map.values()
            .map(|sup| {
                let m = sup.manifest();
                let st = sup.status();
                PluginSummary {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    version: m.version.clone(),
                    capabilities: m.capabilities.clone(),
                    state: st.state,
                    ui_enabled: m.has_capability(PluginCapability::UiProxy) && m.ui_port.is_some(),
                    ui_port: m.ui_port,
                    autostart: m.autostart,
                    over_rss_limit: st.over_rss_limit,
                }
            })
            .collect()
    }

    pub async fn install_manifest(&self, manifest_toml: &str) -> AppResult<PluginManifest> {
        let manifest = parse_manifest_toml(manifest_toml)?;
        let id = manifest.id.clone();
        if let Ok(map) = self.plugins.read() {
            if map.get(&id).is_some_and(|s| s.is_running()) {
                return Err(AppError::conflict(format!(
                    "stop plugin '{id}' before updating its manifest"
                )));
            }
        }
        let encoded = toml::to_string_pretty(&manifest)
            .map_err(|e| AppError::internal(format!("manifest encode error: {e}")))?;
        let plugins_dir = self.plugins_dir();
        let id_clone = id.clone();
        let plugin_dir = tokio::task::spawn_blocking(move || -> AppResult<PathBuf> {
            fs::create_dir_all(&plugins_dir)?;
            let dir = plugins_dir.join(&id_clone);
            reject_symlink(&dir, "plugin directory must not be a symlink")?;
            fs::create_dir_all(dir.join("state"))?;
            let canon_dir = confine_plugin_dir(&plugins_dir, &dir, &id_clone)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&canon_dir, fs::Permissions::from_mode(0o700));
                let _ =
                    fs::set_permissions(canon_dir.join("state"), fs::Permissions::from_mode(0o700));
            }
            write_atomic_bytes(&canon_dir.join("manifest.toml"), encoded.as_bytes(), 0o600)?;
            Ok(canon_dir)
        })
        .await
        .map_err(|e| AppError::internal(format!("manifest install join error: {e}")))??;

        let sup = Arc::new(SidecarSupervisor::new(manifest.clone(), plugin_dir));
        self.write_plugins()?.insert(id, sup);
        Ok(manifest)
    }

    pub async fn start(&self, id: &str) -> AppResult<PluginRuntimeStatus> {
        self.supervisor(id)?.start().await
    }

    pub async fn stop(&self, id: &str) -> AppResult<PluginRuntimeStatus> {
        self.supervisor(id)?.stop().await
    }

    pub async fn restart(&self, id: &str) -> AppResult<PluginRuntimeStatus> {
        self.supervisor(id)?.restart().await
    }

    pub fn logs(&self, id: &str) -> AppResult<Vec<String>> {
        Ok(self.supervisor(id)?.logs())
    }

    pub async fn get_config(&self, id: &str) -> AppResult<PluginConfigView> {
        let sup = self.supervisor(id)?;
        let manifest = sup.manifest().clone();
        let cfg_path = sup.plugin_dir().join("config.toml");
        let raw = tokio::task::spawn_blocking(move || read_config_map(&cfg_path))
            .await
            .map_err(|e| AppError::internal(format!("config read join error: {e}")))??;
        Ok(build_redacted_config_view(&manifest, &raw))
    }

    pub async fn set_config(
        &self,
        id: &str,
        updates: BTreeMap<String, serde_json::Value>,
    ) -> AppResult<PluginConfigView> {
        let sup = self.supervisor(id)?;
        let manifest = sup.manifest().clone();
        let plugins_dir = self.plugins_dir();
        let plugin_dir = sup.plugin_dir().to_path_buf();
        let id_owned = manifest.id.clone();

        let merged = tokio::task::spawn_blocking(move || -> AppResult<_> {
            let canon_dir = confine_plugin_dir(&plugins_dir, &plugin_dir, &id_owned)?;
            let cfg_path = canon_dir.join("config.toml");
            reject_symlink(&cfg_path, "plugin config.toml must not be a symlink")?;
            let mut merged = read_config_map(&cfg_path)?;
            for (key, value) in updates {
                let Some(field) = manifest.config_fields.iter().find(|f| f.key == key) else {
                    return Err(AppError::bad_request(format!(
                        "unknown config field '{key}'"
                    )));
                };
                if value.is_null() {
                    if field.required {
                        return Err(AppError::bad_request(format!(
                            "required config field '{}' cannot be null",
                            field.key
                        )));
                    }
                    merged.remove(&key);
                    continue;
                }
                validate_config_value(field, &value)?;
                merged.insert(key, value);
            }
            for field in &manifest.config_fields {
                if field.required
                    && !is_value_set(merged.get(&field.key).or(field.default.as_ref()))
                {
                    return Err(AppError::bad_request(format!(
                        "required config field '{}' is missing",
                        field.key
                    )));
                }
            }
            let encoded = toml::to_string_pretty(&merged)
                .map_err(|e| AppError::internal(format!("config encode error: {e}")))?;
            write_atomic_bytes(&cfg_path, encoded.as_bytes(), 0o600)?;
            Ok(merged)
        })
        .await
        .map_err(|e| AppError::internal(format!("config write join error: {e}")))??;

        Ok(build_redacted_config_view(sup.manifest(), &merged))
    }

    pub async fn uninstall(&self, id: &str) -> AppResult<()> {
        validate_plugin_id(id)?;
        let existing = self.read_plugins()?.get(id).cloned();
        if let Some(sup) = existing {
            let _ = sup.stop().await;
        }
        let plugins_dir = self.plugins_dir();
        let id_owned = id.to_string();
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            let target = plugins_dir.join(&id_owned);
            match fs::symlink_metadata(&target) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(AppError::forbidden(
                        "refusing to uninstall symlinked plugin dir",
                    ));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e.into()),
            }
            let canon_target = confine_plugin_dir(&plugins_dir, &target, &id_owned)?;
            fs::remove_dir_all(&canon_target)?;
            Ok(())
        })
        .await
        .map_err(|e| AppError::internal(format!("uninstall join error: {e}")))??;

        if let Ok(mut map) = self.plugins.write() {
            map.remove(id);
        }
        Ok(())
    }
}

fn reject_symlink(path: &Path, msg: &'static str) -> AppResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(AppError::forbidden(msg));
    }
    Ok(())
}

fn confine_plugin_dir(plugins_dir: &Path, target: &Path, id: &str) -> AppResult<PathBuf> {
    let canon_parent = fs::canonicalize(plugins_dir)?;
    let canon_target = fs::canonicalize(target)?;
    ensure_direct_child(&canon_parent, &canon_target, id)?;
    Ok(canon_target)
}

fn is_value_set(val: Option<&serde_json::Value>) -> bool {
    match val {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn ensure_direct_child(
    canon_parent: &Path,
    canon_child: &Path,
    expected_name: &str,
) -> AppResult<()> {
    if canon_child.parent() != Some(canon_parent)
        || canon_child.file_name() != Some(OsStr::new(expected_name))
    {
        return Err(AppError::forbidden("plugin path escapes plugins directory"));
    }
    Ok(())
}

fn scan_plugins_dir(plugins_dir: &Path) -> AppResult<Vec<(PluginManifest, PathBuf)>> {
    let entries = match fs::read_dir(plugins_dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let canon_parent = fs::canonicalize(plugins_dir)?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let dir_name = entry.file_name();
        let Some(id) = dir_name.to_str() else {
            continue;
        };
        if validate_plugin_id(id).is_err() {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(canon_dir) = fs::canonicalize(&path) else {
            continue;
        };
        if ensure_direct_child(&canon_parent, &canon_dir, id).is_err() {
            continue;
        }
        let manifest_path = canon_dir.join("manifest.toml");
        if fs::symlink_metadata(&manifest_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = parse_manifest_toml(&raw) else {
            continue;
        };
        if manifest.id != id {
            continue;
        }
        found.push((manifest, canon_dir));
    }
    Ok(found)
}

fn read_config_map(path: &Path) -> AppResult<BTreeMap<String, serde_json::Value>> {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.into()),
    };
    toml::from_str(&raw).map_err(|e| AppError::internal(format!("invalid plugin config.toml: {e}")))
}

fn build_redacted_config_view(
    manifest: &PluginManifest,
    raw: &BTreeMap<String, serde_json::Value>,
) -> PluginConfigView {
    let mut entries = Vec::with_capacity(manifest.config_fields.len());
    let mut values = BTreeMap::new();
    let mut secret_present = BTreeMap::new();

    for field in &manifest.config_fields {
        let effective = raw.get(&field.key).or(field.default.as_ref());
        let is_set = is_value_set(effective);
        let value = if field.field_type == PluginConfigFieldType::Secret {
            secret_present.insert(field.key.clone(), is_set);
            if is_set {
                values.insert(field.key.clone(), json!(SECRET_MASK));
                Some(json!(SECRET_MASK))
            } else {
                None
            }
        } else if let Some(val) = effective {
            values.insert(field.key.clone(), val.clone());
            Some(val.clone())
        } else {
            None
        };
        entries.push(PluginConfigEntry {
            key: field.key.clone(),
            label: field.label.clone(),
            field_type: field.field_type,
            required: field.required,
            description: field.description.clone(),
            options: field.options.clone(),
            value,
            is_set,
        });
    }

    PluginConfigView {
        plugin_id: manifest.id.clone(),
        entries,
        values,
        secret_present,
    }
}
