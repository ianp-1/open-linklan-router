use std::fs::{self, File};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{write_atomic_bytes, write_json_atomic_sync};
use crate::error::AppResult;
use crate::services::load_json_or_default;

const OTA_STATE_FILE: &str = "ota_state.json";
const OTA_STAMP_FILES: &[&str] = &[
    OTA_STATE_FILE,
    "active_slot",
    "trial_slot",
    "current_version",
    "current_build_seq",
    "pending_version",
    "pending_build_seq",
    "last_rollback_reason",
    "trial_attempts",
    "boot_stub_version",
    "min_boot_stub_version",
    "slot_a_version",
    "slot_b_version",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStamp {
    modified: Option<std::time::SystemTime>,
    len: u64,
    #[cfg(unix)]
    ino: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OtaStateStamp {
    files: Vec<Option<FileStamp>>,
}

pub(crate) fn ota_state_stamp(data_dir: &Path) -> OtaStateStamp {
    let st = data_dir.join("state");
    let files = OTA_STAMP_FILES
        .iter()
        .map(|name| {
            let meta = fs::metadata(st.join(name)).ok()?;
            Some(FileStamp {
                modified: meta.modified().ok(),
                len: meta.len(),
                #[cfg(unix)]
                ino: std::os::unix::fs::MetadataExt::ino(&meta),
            })
        })
        .collect();
    OtaStateStamp { files }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OtaPersistedState {
    pub active_slot: String,
    pub current_version: String,
    pub current_build_seq: u64,
    pub previous_version: Option<String>,
    pub previous_build_seq: Option<u64>,
    pub slot_a_version: String,
    pub slot_b_version: String,
    pub slot_a_build_seq: u64,
    pub slot_b_build_seq: u64,
    pub trial_slot: Option<String>,
    pub pending_version: Option<String>,
    pub pending_build_seq: Option<u64>,
    pub trial_attempts: u32,
    pub boot_stub_version: u32,
    pub min_boot_stub_version: u32,
    pub last_rollback_reason: Option<String>,
}

impl Default for OtaPersistedState {
    fn default() -> Self {
        let cur_ver = env!("CARGO_PKG_VERSION").to_string();
        Self {
            active_slot: "a".to_string(),
            current_version: cur_ver.clone(),
            current_build_seq: 1,
            previous_version: None,
            previous_build_seq: None,
            slot_a_version: cur_ver,
            slot_b_version: "none".to_string(),
            slot_a_build_seq: 1,
            slot_b_build_seq: 0,
            trial_slot: None,
            pending_version: None,
            pending_build_seq: None,
            trial_attempts: 0,
            boot_stub_version: 1,
            min_boot_stub_version: 1,
            last_rollback_reason: None,
        }
    }
}

pub(crate) fn read_kv(st: &Path, name: &str) -> Option<String> {
    fs::read_to_string(st.join(name))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_kv_u64(st: &Path, name: &str) -> Option<u64> {
    read_kv(st, name).and_then(|s| s.parse().ok())
}

pub(crate) fn write_state_kv(st: &Path, entries: &[(&str, &str)]) -> AppResult<()> {
    for (k, v) in entries {
        write_atomic_bytes(&st.join(k), format!("{v}\n").as_bytes(), 0o600)?;
    }
    Ok(())
}

pub(crate) fn load_and_reconcile(data_dir: &Path) -> OtaPersistedState {
    let st = data_dir.join("state");
    let json_path = st.join(OTA_STATE_FILE);
    let mut state: OtaPersistedState = load_json_or_default(&json_path);

    let kv_slot = |n: &str| read_kv(&st, n).filter(|s| s == "a" || s == "b");
    let kv_active = kv_slot("active_slot");
    let kv_trial = kv_slot("trial_slot");
    let kv_cur_ver = read_kv(&st, "current_version");
    let kv_cur_seq = read_kv_u64(&st, "current_build_seq");
    let kv_pend_ver = read_kv(&st, "pending_version");
    let kv_pend_seq = read_kv_u64(&st, "pending_build_seq");
    let kv_rb = read_kv(&st, "last_rollback_reason");
    let mut dirty = !json_path.is_file();

    if let Some(staged_slot) = state.trial_slot.clone() {
        if kv_trial.is_none() {
            // start.sh cleared trial_slot externally via promotion or rollback.
            if kv_active.as_deref() == Some(staged_slot.as_str()) {
                state.active_slot = staged_slot.clone();
                if let Some(pseq) = kv_cur_seq.or(state.pending_build_seq) {
                    state.current_build_seq = pseq;
                    set_slot_seq(&mut state, &staged_slot, pseq);
                }
                if let Some(pver) = kv_cur_ver.clone().or_else(|| state.pending_version.clone()) {
                    state.current_version = pver.clone();
                    set_slot_ver(&mut state, &staged_slot, pver);
                }
                state.last_rollback_reason = kv_rb.clone();
            } else {
                if let Some(act) = kv_active.clone() {
                    state.active_slot = act;
                }
                if let Some(ver) = kv_cur_ver
                    .clone()
                    .or_else(|| state.previous_version.clone())
                {
                    state.current_version = ver;
                }
                if let Some(seq) = kv_cur_seq.or(state.previous_build_seq) {
                    state.current_build_seq = seq;
                }
                state.last_rollback_reason = kv_rb.clone();
            }
            state.trial_slot = None;
            state.pending_version = None;
            state.pending_build_seq = None;
            state.trial_attempts = 0;
            dirty = true;
        }
    } else {
        if let Some(act) = kv_active.filter(|a| a != &state.active_slot) {
            state.active_slot = act;
            dirty = true;
        }
        if let Some(ver) = kv_cur_ver.filter(|v| v != &state.current_version) {
            state.current_version = ver;
            dirty = true;
        }
        if let Some(seq) = kv_cur_seq.filter(|&s| s != state.current_build_seq) {
            state.current_build_seq = seq;
            dirty = true;
        }
        if let Some(ts) = kv_trial {
            state.trial_slot = Some(ts);
            state.pending_version = kv_pend_ver;
            state.pending_build_seq = kv_pend_seq;
            dirty = true;
        }
        if kv_rb != state.last_rollback_reason {
            state.last_rollback_reason = kv_rb;
            dirty = true;
        }
    }

    if let Some(att) = read_kv_u64(&st, "trial_attempts").map(|v| v as u32) {
        if att != state.trial_attempts {
            state.trial_attempts = att;
            dirty = true;
        }
    }
    if let Some(stub) = read_kv_u64(&st, "boot_stub_version").map(|v| v as u32) {
        state.boot_stub_version = stub;
    }
    if let Some(min_s) = read_kv_u64(&st, "min_boot_stub_version").map(|v| v as u32) {
        state.min_boot_stub_version = min_s;
    }
    if let Some(sa) = read_kv(&st, "slot_a_version") {
        state.slot_a_version = sa;
    }
    if let Some(sb) = read_kv(&st, "slot_b_version") {
        state.slot_b_version = sb;
    }
    if dirty && st.exists() {
        let _ = save_ota_state_json(&st, &state);
    }
    state
}

fn save_ota_state_json(st: &Path, state: &OtaPersistedState) -> AppResult<()> {
    write_json_atomic_sync(&st.join(OTA_STATE_FILE), state, 0o600)
}

fn set_slot_ver(state: &mut OtaPersistedState, slot: &str, ver: String) {
    if slot == "a" {
        state.slot_a_version = ver;
    } else {
        state.slot_b_version = ver;
    }
}

fn set_slot_seq(state: &mut OtaPersistedState, slot: &str, seq: u64) {
    if slot == "a" {
        state.slot_a_build_seq = seq;
    } else {
        state.slot_b_build_seq = seq;
    }
}

pub(crate) fn slot_ver_for(state: &OtaPersistedState, slot: &str) -> Option<String> {
    let v = if slot == "a" {
        &state.slot_a_version
    } else {
        &state.slot_b_version
    };
    (!v.is_empty() && v != "none").then(|| v.clone())
}

pub(crate) fn stage_ota_sync(
    data_dir: &Path,
    tmp: &Path,
    fin: &Path,
    target: &str,
    version: &str,
    build_seq: u64,
    min_boot_stub: u32,
) -> AppResult<()> {
    #[cfg(unix)]
    fs::set_permissions(tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    fs::rename(tmp, fin)?;
    if let Ok(d) = File::open(fin.parent().unwrap()) {
        let _ = d.sync_all();
    }
    let cfg = data_dir.join("config.toml");
    if cfg.is_file() {
        write_atomic_bytes(&data_dir.join("config.toml.bak"), &fs::read(&cfg)?, 0o600)?;
    }

    let mut state = load_and_reconcile(data_dir);
    let act = state.active_slot.clone();
    let cur_ver = state.current_version.clone();
    let cur_seq = state.current_build_seq;
    state.previous_version = Some(cur_ver.clone());
    state.previous_build_seq = Some(cur_seq);
    set_slot_ver(&mut state, &act, cur_ver.clone());
    set_slot_seq(&mut state, &act, cur_seq);
    set_slot_ver(&mut state, target, version.to_string());
    set_slot_seq(&mut state, target, build_seq);
    state.trial_slot = Some(target.to_string());
    state.pending_version = Some(version.to_string());
    state.pending_build_seq = Some(build_seq);
    state.trial_attempts = 0;
    state.min_boot_stub_version = min_boot_stub;

    let st = data_dir.join("state");
    save_ota_state_json(&st, &state)?;
    let act_slot_k = format!("slot_{act}_version");
    let tgt_slot_k = format!("slot_{target}_version");
    let cur_seq_s = cur_seq.to_string();
    let pend_seq_s = build_seq.to_string();
    let min_s = min_boot_stub.to_string();
    write_state_kv(
        &st,
        &[
            ("active_slot", &act),
            ("current_version", &cur_ver),
            ("current_build_seq", &cur_seq_s),
            ("previous_version", &cur_ver),
            ("previous_build_seq", &cur_seq_s),
            (&act_slot_k, &cur_ver),
            (&tgt_slot_k, version),
            ("trial_attempts", "0"),
            ("pending_version", version),
            ("pending_build_seq", &pend_seq_s),
            ("min_boot_stub_version", &min_s),
            ("trial_slot", target),
        ],
    )
}

pub(crate) fn rollback_ota_sync(data_dir: &Path) -> AppResult<()> {
    let mut state = load_and_reconcile(data_dir);
    let st = data_dir.join("state");
    let bak = data_dir.join("config.toml.bak");
    if bak.is_file() {
        write_atomic_bytes(&data_dir.join("config.toml"), &fs::read(&bak)?, 0o600)?;
    }

    let was_trial = state.trial_slot.take().is_some();
    state.pending_version = None;
    state.pending_build_seq = None;
    let target_slot = if was_trial {
        state.active_slot.clone()
    } else if state.active_slot == "a" {
        "b".to_string()
    } else {
        "a".to_string()
    };
    let restored_ver = if was_trial {
        state
            .previous_version
            .clone()
            .or_else(|| slot_ver_for(&state, &target_slot))
            .unwrap_or_else(|| state.current_version.clone())
    } else {
        slot_ver_for(&state, &target_slot)
            .or_else(|| state.previous_version.clone())
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
    };
    let restored_seq = if was_trial {
        state.previous_build_seq.unwrap_or(state.current_build_seq)
    } else {
        state.current_build_seq
    };

    state.active_slot = target_slot.clone();
    state.current_version = restored_ver.clone();
    state.current_build_seq = restored_seq;
    state.trial_attempts = 0;
    state.last_rollback_reason = Some("manual rollback requested".to_string());

    save_ota_state_json(&st, &state)?;
    let _ = fs::remove_file(st.join("trial_slot"));
    let _ = fs::remove_file(st.join("pending_version"));
    let _ = fs::remove_file(st.join("pending_build_seq"));
    let seq_s = restored_seq.to_string();
    write_state_kv(
        &st,
        &[
            ("trial_attempts", "0"),
            ("active_slot", &target_slot),
            ("current_version", &restored_ver),
            ("current_build_seq", &seq_s),
            ("last_rollback_reason", "manual rollback requested"),
        ],
    )
}
