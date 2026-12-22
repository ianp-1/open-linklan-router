use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Opaque internal chassis LEDs on LA7-5G that waste heat/power inside the
/// sealed enclosure. `lcd-backlight` is strictly excluded and never modified.
pub const HIDDEN_CHASSIS_LEDS: &[&str] = &["mled", "mt6360_5G", "mt6360_green", "mt6360_red"];
pub const PROTECTED_LCD_BACKLIGHT_LED: &str = "lcd-backlight";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct HiddenLedZeroReport {
    pub zeroed: Vec<String>,
    pub missing: Vec<String>,
    pub failed: Vec<String>,
}

/// Zeroes `/sys/class/leds/{mled,mt6360_5G,mt6360_green,mt6360_red}/brightness`
/// at boot to cut internal chassis heat and idle power draw.
/// Strictly never touches `lcd-backlight`.
pub fn zero_hidden_chassis_leds(sysfs_root: &Path) -> HiddenLedZeroReport {
    let mut report = HiddenLedZeroReport::default();
    let leds_dir = sysfs_root.join("class/leds");

    for &led in HIDDEN_CHASSIS_LEDS {
        if led == PROTECTED_LCD_BACKLIGHT_LED {
            continue;
        }
        let brightness_path = leds_dir.join(led).join("brightness");
        if !brightness_path.exists() {
            report.missing.push(led.to_string());
            continue;
        }
        match fs::write(&brightness_path, "0\n") {
            Ok(()) => report.zeroed.push(led.to_string()),
            Err(_) => report.failed.push(led.to_string()),
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sysfs::read_trimmed;

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    #[test]
    fn zeroes_only_hidden_chassis_leds_and_never_touches_lcd_backlight() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        for (led, val) in [
            ("mled", "12"),
            ("mt6360_5G", "12"),
            ("mt6360_green", "30"),
            ("mt6360_red", "12"),
            ("lcd-backlight", "102"),
        ] {
            write_node(root, &format!("class/leds/{led}/brightness"), val);
        }

        let report = zero_hidden_chassis_leds(root);
        assert_eq!(
            report.zeroed,
            vec!["mled", "mt6360_5G", "mt6360_green", "mt6360_red"]
        );
        assert!(report.missing.is_empty());
        assert!(report.failed.is_empty());

        for led in HIDDEN_CHASSIS_LEDS {
            assert_eq!(
                read_trimmed(&root.join(format!("class/leds/{led}/brightness"))).as_deref(),
                Some("0")
            );
        }
        assert_eq!(
            read_trimmed(&root.join("class/leds/lcd-backlight/brightness")).as_deref(),
            Some("102"),
            "lcd-backlight must never be modified by hidden LED zeroing"
        );
    }

    #[test]
    fn reports_missing_leds_gracefully() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_node(root, "class/leds/mled/brightness", "8");

        let report = zero_hidden_chassis_leds(root);
        assert_eq!(report.zeroed, vec!["mled"]);
        assert_eq!(
            report.missing,
            vec!["mt6360_5G", "mt6360_green", "mt6360_red"]
        );
        assert!(report.failed.is_empty());
    }
}
