use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::AppResult;
use crate::types::{
    PowerThermalsStatus, ThermalSeverity, ThermalThresholds, ThermalZone, ThermalZoneKey,
    THERMAL_ELEVATED_C, THERMAL_HOT_C,
};

use super::{read_i64_stack, read_trimmed};

#[derive(Debug, Clone)]
pub(crate) struct ThermalZoneDesc {
    pub zone_id: u32,
    pub key_idx: usize,
    pub temp_path: PathBuf,
}

pub(crate) fn discover_thermal_zones(sysfs_root: &Path) -> Vec<ThermalZoneDesc> {
    let thermal_dir = sysfs_root.join("class/thermal");
    let mut by_key: HashMap<ThermalZoneKey, (u32, PathBuf, bool)> = HashMap::new();
    if let Ok(entries) = fs::read_dir(&thermal_dir) {
        let mut zones: Vec<(u32, PathBuf)> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                let id = name.strip_prefix("thermal_zone")?.parse::<u32>().ok()?;
                Some((id, e.path()))
            })
            .collect();
        zones.sort_by_key(|(id, _)| *id);

        for (zone_id, zpath) in zones {
            let Some(raw_type) = read_trimmed(&zpath.join("type")) else {
                continue;
            };
            let temp_path = zpath.join("temp");
            let Some(temp_millic) = read_i64_stack(&temp_path) else {
                continue;
            };
            if temp_millic <= -100_000 {
                continue;
            }
            let Some(key) = ThermalZoneKey::from_raw(&raw_type) else {
                continue;
            };
            let is_preferred = raw_type.trim() == "mtktsbattery";
            match by_key.get(&key) {
                Some((_, _, existing_pref)) if *existing_pref && !is_preferred => {}
                _ => {
                    by_key.insert(key, (zone_id, temp_path, is_preferred));
                }
            }
        }
    }
    ThermalZoneKey::ALL
        .iter()
        .enumerate()
        .filter_map(|(key_idx, key)| {
            by_key
                .get(key)
                .map(|(zone_id, temp_path, _)| ThermalZoneDesc {
                    zone_id: *zone_id,
                    key_idx,
                    temp_path: temp_path.clone(),
                })
        })
        .collect()
}

pub(crate) fn read_thermals_with_descs(descs: &[ThermalZoneDesc]) -> Option<PowerThermalsStatus> {
    let mut by_idx: [Option<(u32, f64)>; 8] = [None; 8];
    let mut any_valid = false;
    for d in descs {
        let Some(temp_millic) = read_i64_stack(&d.temp_path) else {
            continue;
        };
        if temp_millic <= -100_000 {
            continue;
        }
        any_valid = true;
        if d.key_idx < by_idx.len() {
            by_idx[d.key_idx] = Some((d.zone_id, (temp_millic as f64) / 1000.0));
        }
    }
    if !descs.is_empty() && !any_valid {
        return None;
    }
    Some(build_thermals_status(&by_idx))
}

fn build_thermals_status(by_idx: &[Option<(u32, f64)>; 8]) -> PowerThermalsStatus {
    let mut zones = Vec::with_capacity(ThermalZoneKey::ALL.len());
    let mut highest_temp_c = f64::NEG_INFINITY;
    let mut hottest_idx = 0usize;
    for (idx, key) in ThermalZoneKey::ALL.iter().enumerate() {
        let (zone_id, temp_c) = by_idx
            .get(idx)
            .and_then(|v| *v)
            .unwrap_or((idx as u32, 0.0));
        if temp_c > highest_temp_c {
            highest_temp_c = temp_c;
            hottest_idx = idx;
        }
        zones.push(ThermalZone {
            zone_id,
            key: *key,
            label: key.label().to_string(),
            temp_c,
            elevated_c: THERMAL_ELEVATED_C,
            hot_c: THERMAL_HOT_C,
            severity: ThermalSeverity::from_temp_c(temp_c),
            highlight: false,
        });
    }
    if !highest_temp_c.is_finite() {
        highest_temp_c = 0.0;
    }
    if let Some(hottest) = zones.get_mut(hottest_idx) {
        if (hottest.temp_c - highest_temp_c).abs() < f64::EPSILON {
            hottest.highlight = true;
        }
    }

    PowerThermalsStatus {
        thresholds: ThermalThresholds {
            elevated_c: THERMAL_ELEVATED_C,
            hot_c: THERMAL_HOT_C,
        },
        highest_temp_c,
        overall_severity: ThermalSeverity::from_temp_c(highest_temp_c),
        zones,
    }
}

pub(crate) fn read_thermals_uncached(
    sysfs_root: &Path,
) -> AppResult<(Vec<ThermalZoneDesc>, PowerThermalsStatus)> {
    let descs = discover_thermal_zones(sysfs_root);
    let status =
        read_thermals_with_descs(&descs).unwrap_or_else(|| build_thermals_status(&[None; 8]));
    Ok((descs, status))
}
