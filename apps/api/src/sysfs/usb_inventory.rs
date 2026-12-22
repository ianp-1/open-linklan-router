use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub use crate::types::{UsbDeviceEntry, UsbInventoryStatus};

use super::read_trimmed;

const MAX_LABEL_LEN: usize = 96;

pub fn read_usb_inventory(sysfs_root: &Path) -> UsbInventoryStatus {
    let usb_dir = sysfs_root.join("bus/usb/devices");
    let Ok(entries) = fs::read_dir(&usb_dir) else {
        return UsbInventoryStatus::default();
    };

    let mut device_dirs = BTreeMap::new();
    let mut iface_drivers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        if let Some((dev_name, _iface)) = name.split_once(':') {
            if let Some(drv) = read_driver_name(&path.join("driver")) {
                iface_drivers
                    .entry(dev_name.to_string())
                    .or_default()
                    .insert(drv);
            }
        } else {
            device_dirs.insert(name, path);
        }
    }

    let mut devices = Vec::new();
    for (bus_path, path) in device_dirs {
        let Some(vid) = read_hex_id(&path.join("idVendor")) else {
            continue;
        };
        let Some(pid) = read_hex_id(&path.join("idProduct")) else {
            continue;
        };

        // Explicitly skip `serial` to guarantee zero hardware serial PII exposure.
        let product = read_trimmed(&path.join("product")).and_then(sanitize_label);
        let manufacturer = read_trimmed(&path.join("manufacturer")).and_then(sanitize_label);
        let speed_mbps = read_trimmed(&path.join("speed")).and_then(sanitize_label);
        let device_class = read_trimmed(&path.join("bDeviceClass"))
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let max_power_ma = read_trimmed(&path.join("bMaxPower")).and_then(|s| parse_max_power(&s));

        let mut driver_set: BTreeSet<String> = iface_drivers.remove(&bus_path).unwrap_or_default();
        let dev_driver = read_driver_name(&path.join("driver"));
        if let Some(ref d) = dev_driver {
            driver_set.insert(d.clone());
        }

        // Prefer concrete interface driver over the generic "usb" device driver.
        let primary_driver = driver_set
            .iter()
            .find(|d| d.as_str() != "usb")
            .cloned()
            .or(dev_driver);
        let drivers: Vec<String> = driver_set.into_iter().collect();

        let is_root_hub = bus_path.starts_with("usb");
        let is_hub = is_root_hub
            || device_class.as_deref() == Some("09")
            || drivers.iter().any(|d| d == "hub");

        devices.push(UsbDeviceEntry {
            bus_path,
            vendor_id: vid,
            product_id: pid,
            product,
            manufacturer,
            speed_mbps,
            device_class,
            max_power_ma,
            driver: primary_driver,
            drivers,
            is_hub,
            is_root_hub,
        });
    }

    let hub_count = devices.iter().filter(|d| d.is_hub).count();
    let external_device_count = devices.iter().filter(|d| !d.is_root_hub).count();

    UsbInventoryStatus {
        devices,
        external_device_count,
        hub_count,
    }
}

fn read_hex_id(path: &Path) -> Option<String> {
    let raw = read_trimmed(path)?;
    let clean = raw.trim_start_matches("0x").trim_start_matches("0X");
    if clean.is_empty() || clean.len() > 8 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(clean.to_ascii_lowercase())
}

fn read_driver_name(driver_path: &Path) -> Option<String> {
    if let Ok(target) = fs::read_link(driver_path) {
        if let Some(name) = target.file_name().map(|n| n.to_string_lossy().to_string()) {
            return sanitize_label(name);
        }
    }
    read_trimmed(driver_path).and_then(sanitize_label)
}

fn sanitize_label(raw: String) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_LEN)
        .collect();
    let trimmed = clean.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn parse_max_power(raw: &str) -> Option<u32> {
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    #[test]
    fn enumerates_usb_hub_and_attached_devices_without_exposing_serials() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        for (rel, val) in [
            ("bus/usb/devices/usb1/idVendor", "1d6b"),
            ("bus/usb/devices/usb1/idProduct", "0002"),
            ("bus/usb/devices/usb1/product", "xHCI Host Controller"),
            ("bus/usb/devices/usb1/speed", "480"),
            ("bus/usb/devices/usb1/bDeviceClass", "09"),
            ("bus/usb/devices/usb1/serial", "SECRET-ROOT-SERIAL-12345"),
            ("bus/usb/devices/usb1/driver", "usb"),
            ("bus/usb/devices/usb1:1.0/driver", "hub"),
            ("bus/usb/devices/1-1/idVendor", "0bda"),
            ("bus/usb/devices/1-1/idProduct", "8153"),
            ("bus/usb/devices/1-1/product", "USB 10/100/1000 LAN"),
            ("bus/usb/devices/1-1/manufacturer", "Realtek"),
            ("bus/usb/devices/1-1/speed", "5000"),
            ("bus/usb/devices/1-1/bDeviceClass", "00"),
            ("bus/usb/devices/1-1/bMaxPower", "288mA"),
            ("bus/usb/devices/1-1/serial", "0011223344556677"),
            ("bus/usb/devices/1-1/driver", "usb"),
            ("bus/usb/devices/1-1:1.0/driver", "r8152"),
        ] {
            write_node(root, rel, val);
        }

        let inv = read_usb_inventory(root);
        assert_eq!(inv.devices.len(), 2);
        assert_eq!(inv.external_device_count, 1);
        assert_eq!(inv.hub_count, 1);

        let nic = inv.devices.iter().find(|d| d.bus_path == "1-1").unwrap();
        assert_eq!(nic.vendor_id, "0bda");
        assert_eq!(nic.product_id, "8153");
        assert_eq!(nic.product.as_deref(), Some("USB 10/100/1000 LAN"));
        assert_eq!(nic.speed_mbps.as_deref(), Some("5000"));
        assert_eq!(nic.max_power_ma, Some(288));
        assert_eq!(nic.driver.as_deref(), Some("r8152"));
        assert!(!nic.is_hub);

        let serialized = serde_json::to_string(&inv).unwrap();
        assert!(!serialized.contains("SECRET-ROOT-SERIAL-12345"));
        assert!(!serialized.contains("0011223344556677"));
    }
}
