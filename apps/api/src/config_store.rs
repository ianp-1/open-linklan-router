use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::sync::{Mutex, RwLock};

use crate::config::{write_atomic_bytes, write_json_atomic, AgentConfig};
use crate::error::{AppError, AppResult};

/// Shared atomic JSON state store matching `ConfigStore::update`:
/// mutates a clone under an async write lock, persists atomically to disk FIRST,
/// and commits to RAM only on `Ok(())` so ENOSPC/EACCES never causes RAM-disk divergence
/// and readers are never blocked across disk I/O.
#[derive(Clone, Debug)]
pub struct JsonStateStore<T> {
    path: PathBuf,
    mode: u32,
    state: Arc<std::sync::RwLock<T>>,
    write_lock: Arc<Mutex<()>>,
}

impl<T> JsonStateStore<T> {
    pub fn load_or_default(path: impl Into<PathBuf>, mode: u32) -> Self
    where
        T: DeserializeOwned + Default,
    {
        Self::load_or_default_with(path, mode, |_| {})
    }

    pub fn load_or_default_with(
        path: impl Into<PathBuf>,
        mode: u32,
        init: impl FnOnce(&mut T),
    ) -> Self
    where
        T: DeserializeOwned + Default,
    {
        let path = path.into();
        let mut value = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<T>(&raw) {
                Ok(parsed) => parsed,
                Err(e) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = %e,
                        "failed to parse state json; starting from defaults"
                    );
                    T::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => T::default(),
            Err(e) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "failed to read state json; starting from defaults"
                );
                T::default()
            }
        };
        init(&mut value);
        Self {
            path,
            mode,
            state: Arc::new(std::sync::RwLock::new(value)),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn read_sync<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let g = self.state.read().unwrap_or_else(|e| e.into_inner());
        f(&g)
    }

    pub fn snapshot(&self) -> T
    where
        T: Clone,
    {
        self.read_sync(Clone::clone)
    }

    pub async fn try_update<F, R>(&self, f: F) -> AppResult<R>
    where
        T: Clone + Serialize + Send + Sync + 'static,
        F: FnOnce(&mut T) -> AppResult<R>,
    {
        let _guard = self.write_lock.lock().await;
        let mut next = self.snapshot();
        let ret = f(&mut next)?;
        write_json_atomic(self.path.clone(), &next, self.mode).await?;
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(ret)
    }

    pub async fn try_update_if<F, R>(&self, f: F) -> AppResult<Option<R>>
    where
        T: Clone + Serialize + Send + Sync + 'static,
        F: FnOnce(&mut T) -> AppResult<Option<R>>,
    {
        let _guard = self.write_lock.lock().await;
        let mut next = self.snapshot();
        let Some(ret) = f(&mut next)? else {
            return Ok(None);
        };
        write_json_atomic(self.path.clone(), &next, self.mode).await?;
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(Some(ret))
    }

    pub async fn update<F, R>(&self, f: F) -> AppResult<R>
    where
        T: Clone + Serialize + Send + Sync + 'static,
        F: FnOnce(&mut T) -> R,
    {
        self.try_update(|st| Ok(f(st))).await
    }
}

const CONFIG_FILE_NAME: &str = "config.toml";
const PLUGINS_DIR_NAME: &str = "plugins";
const MAX_PLUGIN_ID_LEN: usize = 32;

#[derive(Clone, Debug)]
pub struct ConfigStore {
    config: Arc<RwLock<AgentConfig>>,
    data_dir: PathBuf,
    config_path: PathBuf,
    write_lock: Arc<Mutex<()>>,
}

impl ConfigStore {
    pub fn new(data_dir: impl Into<PathBuf>, config: Arc<RwLock<AgentConfig>>) -> Self {
        let data_dir = data_dir.into();
        let config_path = data_dir.join(CONFIG_FILE_NAME);
        Self {
            config,
            data_dir,
            config_path,
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub async fn read(&self) -> AgentConfig {
        self.config.read().await.clone()
    }

    pub async fn update<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut AgentConfig) -> R,
    {
        let _guard = self.write_lock.lock().await;
        let mut next = self.config.read().await.clone();
        let ret = f(&mut next);
        let encoded = toml::to_string_pretty(&next)
            .map_err(|e| AppError::internal(format!("toml encode: {e}")))?;
        let path = self.config_path.clone();
        tokio::task::spawn_blocking(move || write_atomic_bytes(&path, encoded.as_bytes(), 0o600))
            .await
            .map_err(|e| AppError::internal(format!("config persist join: {e}")))??;
        *self.config.write().await = next;
        Ok(ret)
    }

    fn plugin_config_path(&self, plugin_id: &str) -> AppResult<PathBuf> {
        validate_plugin_id(plugin_id)?;
        Ok(self
            .data_dir
            .join(PLUGINS_DIR_NAME)
            .join(plugin_id)
            .join(CONFIG_FILE_NAME))
    }

    pub async fn load_plugin_config<T>(&self, plugin_id: &str) -> AppResult<T>
    where
        T: DeserializeOwned + Default,
    {
        let path = self.plugin_config_path(plugin_id)?;
        let data_dir = self.data_dir.clone();
        let id = plugin_id.to_string();
        let raw = tokio::task::spawn_blocking(move || -> AppResult<Option<String>> {
            reject_symlink_components(&data_dir, &id, &path)?;
            match fs::read_to_string(&path) {
                Ok(text) => Ok(Some(text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            }
        })
        .await
        .map_err(|e| AppError::internal(format!("plugin config read join: {e}")))??;

        match raw {
            None => Ok(T::default()),
            Some(text) => toml::from_str(&text)
                .map_err(|e| AppError::internal(format!("plugin config decode: {e}"))),
        }
    }

    pub async fn save_plugin_config<T>(&self, plugin_id: &str, value: &T) -> AppResult<()>
    where
        T: Serialize,
    {
        let path = self.plugin_config_path(plugin_id)?;
        let encoded = toml::to_string_pretty(value)
            .map_err(|e| AppError::internal(format!("plugin config encode: {e}")))?;
        let _guard = self.write_lock.lock().await;
        let data_dir = self.data_dir.clone();
        let id = plugin_id.to_string();
        tokio::task::spawn_blocking(move || {
            reject_symlink_components(&data_dir, &id, &path)?;
            write_atomic_bytes(&path, encoded.as_bytes(), 0o600)
        })
        .await
        .map_err(|e| AppError::internal(format!("plugin config persist join: {e}")))?
    }
}

pub fn validate_plugin_id(id: &str) -> AppResult<()> {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_PLUGIN_ID_LEN {
        return Err(AppError::bad_request("invalid plugin id"));
    }
    if !matches!(bytes[0], b'a'..=b'z' | b'0'..=b'9') {
        return Err(AppError::bad_request("invalid plugin id"));
    }
    if !bytes[1..]
        .iter()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    {
        return Err(AppError::bad_request("invalid plugin id"));
    }
    Ok(())
}

fn reject_symlink_components(
    data_dir: &Path,
    plugin_id: &str,
    config_path: &Path,
) -> AppResult<()> {
    let plugins_dir = data_dir.join(PLUGINS_DIR_NAME);
    let plugin_dir = plugins_dir.join(plugin_id);
    for candidate in [plugins_dir.as_path(), plugin_dir.as_path(), config_path] {
        match fs::symlink_metadata(candidate) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(AppError::bad_request("refusing symlink plugin path"));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default)]
    struct SamplePluginCfg {
        enabled: bool,
        port: u16,
        upstream: String,
    }

    impl Default for SamplePluginCfg {
        fn default() -> Self {
            Self {
                enabled: false,
                port: 5355,
                upstream: "127.0.0.1".to_string(),
            }
        }
    }

    #[tokio::test]
    async fn update_persists_atomically_with_mode_0600_and_updates_memory() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(RwLock::new(AgentConfig::default()));
        let store = ConfigStore::new(dir.path(), Arc::clone(&shared));

        let prev_name = store
            .update(|cfg| {
                let prev = cfg.device_name.clone();
                cfg.device_name = "LA7-Test".to_string();
                cfg.doh_enabled = true;
                prev
            })
            .await
            .unwrap();
        assert_eq!(prev_name, "LA7-5G");
        assert_eq!(store.read().await.device_name, "LA7-Test");
        assert!(shared.read().await.doh_enabled);

        let disk = AgentConfig::load_or_default(store.config_path());
        assert_eq!(disk.device_name, "LA7-Test");
        assert!(disk.doh_enabled);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(store.config_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[tokio::test]
    async fn update_rolls_back_in_memory_when_disk_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_dir = dir.path().join("config.toml");
        fs::create_dir(&cfg_dir).unwrap();

        let shared = Arc::new(RwLock::new(AgentConfig::default()));
        let store = ConfigStore::new(dir.path(), Arc::clone(&shared));

        let res = store
            .update(|cfg| {
                cfg.device_name = "SHOULD-NOT-COMMIT".to_string();
            })
            .await;
        assert!(res.is_err());
        assert_eq!(store.read().await.device_name, "LA7-5G");
        assert_eq!(shared.read().await.device_name, "LA7-5G");
    }

    #[tokio::test]
    async fn concurrent_updates_are_serialized_without_lost_writes() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(RwLock::new(AgentConfig::default()));
        let store = ConfigStore::new(dir.path(), shared);

        let mut tasks = Vec::new();
        for i in 0..8u8 {
            let s = store.clone();
            tasks.push(tokio::spawn(async move {
                s.update(|cfg| {
                    cfg.debloat_stopped_services.push(format!("svc-{i}"));
                })
                .await
                .unwrap();
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        let final_cfg = store.read().await;
        assert_eq!(final_cfg.debloat_stopped_services.len(), 8);
        let disk = AgentConfig::load_or_default(store.config_path());
        assert_eq!(disk.debloat_stopped_services.len(), 8);
    }

    #[tokio::test]
    async fn plugin_config_round_trip_defaults_and_mode_0600() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path(), Arc::new(RwLock::new(AgentConfig::default())));

        let missing: SamplePluginCfg = store.load_plugin_config("adguard-home").await.unwrap();
        assert_eq!(missing, SamplePluginCfg::default());

        let updated = SamplePluginCfg {
            enabled: true,
            port: 5380,
            upstream: "10.0.0.1".to_string(),
        };
        store
            .save_plugin_config("adguard-home", &updated)
            .await
            .unwrap();
        let loaded: SamplePluginCfg = store.load_plugin_config("adguard-home").await.unwrap();
        assert_eq!(loaded, updated);

        let p = dir.path().join("plugins/adguard-home/config.toml");
        assert!(p.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[tokio::test]
    async fn validate_plugin_id_rejects_traversal_and_invalid_chars() {
        let max_len = "a".repeat(MAX_PLUGIN_ID_LEN);
        for valid in ["a", "0", "adguard-home", "wg-1", max_len.as_str()] {
            assert!(validate_plugin_id(valid).is_ok(), "expected valid: {valid}");
        }

        let too_long = "a".repeat(MAX_PLUGIN_ID_LEN + 1);
        for invalid in [
            "",
            ".",
            "..",
            "../etc",
            "foo/bar",
            "foo\\bar",
            "Upper",
            "-leading",
            "has space",
            "has_underscore",
            "has.dot",
            "bad\0id",
            too_long.as_str(),
        ] {
            assert!(
                validate_plugin_id(invalid).is_err(),
                "expected invalid: {invalid:?}"
            );
        }

        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path(), Arc::new(RwLock::new(AgentConfig::default())));
        let err = store
            .load_plugin_config::<SamplePluginCfg>("../escape")
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
        let err = store
            .save_plugin_config("a/b", &SamplePluginCfg::default())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::BadRequest(_)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plugin_config_rejects_symlink_dir() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let plugins_dir = dir.path().join("plugins");
        fs::create_dir_all(&plugins_dir).unwrap();
        std::os::unix::fs::symlink(outside.path(), plugins_dir.join("sym-plugin")).unwrap();

        let store = ConfigStore::new(dir.path(), Arc::new(RwLock::new(AgentConfig::default())));
        assert!(store
            .load_plugin_config::<SamplePluginCfg>("sym-plugin")
            .await
            .is_err());
        assert!(store
            .save_plugin_config("sym-plugin", &SamplePluginCfg::default())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn json_state_store_preserves_ram_when_disk_persist_fails() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("state");
        fs::write(&blocker, b"not-a-directory").unwrap();
        let store: JsonStateStore<SamplePluginCfg> =
            JsonStateStore::load_or_default(blocker.join("sample.json"), 0o600);
        let before = store.snapshot();
        let err = store
            .update(|s| {
                s.enabled = true;
                s.port = 9999;
            })
            .await;
        assert!(err.is_err());
        assert_eq!(
            store.snapshot(),
            before,
            "RAM state must stay unchanged when atomic disk persist fails"
        );
    }
}
