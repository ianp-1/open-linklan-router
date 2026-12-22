use std::fs;
use std::path::Path;

use super::protocol::{OtlpGauge, OtlpKeyValue, OtlpMetric, OtlpNumberDataPoint, OtlpSum};

#[derive(Debug, Clone)]
pub struct CpuCoreTimes {
    pub cpu: String,
    pub user_s: f64,
    pub system_s: f64,
    pub idle_s: f64,
    pub iowait_s: f64,
}

#[derive(Debug, Clone)]
pub struct HostMetricsSample {
    pub timestamp_unix_ns: u64,
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
    pub cpu_logical_count: i64,
    pub cpu_cores: Vec<CpuCoreTimes>,
    pub mem_used_bytes: i64,
    pub mem_free_bytes: i64,
    pub mem_buffered_bytes: i64,
    pub mem_cached_bytes: i64,
    pub mem_slab_reclaimable_bytes: i64,
    pub mem_slab_unreclaimable_bytes: i64,
    pub net_ifaces: Vec<(String, i64, i64)>,
    pub fs_used_bytes: Option<i64>,
    pub fs_free_bytes: Option<i64>,
}

pub fn collect_host_metrics(data_dir: &Path, timestamp_unix_ns: u64) -> Option<HostMetricsSample> {
    let loadavg = fs::read_to_string("/proc/loadavg").ok()?;
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
    let net_dev = fs::read_to_string("/proc/net/dev").unwrap_or_default();

    let (load_1m, load_5m, load_15m) = parse_proc_loadavg(&loadavg)?;
    let cpu_cores = parse_proc_stat(&stat, clk_tck_hz());
    let mem = parse_proc_meminfo(&meminfo)?;
    let net_ifaces = parse_proc_net_dev(&net_dev);
    let fs_usage = read_fs_usage(data_dir);

    Some(HostMetricsSample {
        timestamp_unix_ns,
        load_1m,
        load_5m,
        load_15m,
        cpu_logical_count: cpu_cores.len().max(1) as i64,
        cpu_cores,
        mem_used_bytes: mem.used,
        mem_free_bytes: mem.free,
        mem_buffered_bytes: mem.buffered,
        mem_cached_bytes: mem.cached,
        mem_slab_reclaimable_bytes: mem.slab_reclaimable,
        mem_slab_unreclaimable_bytes: mem.slab_unreclaimable,
        net_ifaces,
        fs_used_bytes: fs_usage.map(|(u, _)| u),
        fs_free_bytes: fs_usage.map(|(_, f)| f),
    })
}

pub fn parse_proc_loadavg(raw: &str) -> Option<(f64, f64, f64)> {
    let mut parts = raw.split_whitespace();
    let m1 = parts.next()?.parse::<f64>().ok()?;
    let m5 = parts.next()?.parse::<f64>().ok()?;
    let m15 = parts.next()?.parse::<f64>().ok()?;
    Some((m1, m5, m15))
}

pub fn parse_proc_stat(raw: &str, hz: f64) -> Vec<CpuCoreTimes> {
    let tick_hz = if hz > 0.0 { hz } else { 100.0 };
    let mut cores = Vec::with_capacity(8);
    let mut fallback = None;
    for line in raw.lines() {
        let mut cols = line.split_whitespace();
        let Some(label) = cols.next() else { continue };
        if !label.starts_with("cpu") {
            continue;
        }
        let mut nums = [0u64; 7];
        let mut count = 0usize;
        for s in cols {
            if let Ok(v) = s.parse::<u64>() {
                if count < 7 {
                    nums[count] = v;
                }
                count += 1;
                if count == 7 {
                    break;
                }
            }
        }
        if count < 4 {
            continue;
        }
        let entry = CpuCoreTimes {
            cpu: if label == "cpu" {
                "cpu0".to_string()
            } else {
                label.to_string()
            },
            user_s: (nums[0] + nums[1]) as f64 / tick_hz,
            system_s: (nums[2] + nums[5] + nums[6]) as f64 / tick_hz,
            idle_s: nums[3] as f64 / tick_hz,
            iowait_s: nums[4] as f64 / tick_hz,
        };
        if label == "cpu" {
            fallback = Some(entry);
        } else {
            cores.push(entry);
        }
    }
    if cores.is_empty() {
        if let Some(agg) = fallback {
            cores.push(agg);
        }
    }
    cores
}

pub struct ParsedMemInfo {
    pub used: i64,
    pub free: i64,
    pub buffered: i64,
    pub cached: i64,
    pub slab_reclaimable: i64,
    pub slab_unreclaimable: i64,
}

pub fn parse_proc_meminfo(raw: &str) -> Option<ParsedMemInfo> {
    let mut total = 0i64;
    let mut free = 0i64;
    let mut buffers = 0i64;
    let mut cached = 0i64;
    let mut sreclaim = 0i64;
    let mut sunreclaim = 0i64;
    let mut saw_total = false;

    for line in raw.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let kb = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let bytes = kb.saturating_mul(1024);
        match key.trim() {
            "MemTotal" => {
                total = bytes;
                saw_total = true;
            }
            "MemFree" => free = bytes,
            "Buffers" => buffers = bytes,
            "Cached" => cached = bytes,
            "SReclaimable" => sreclaim = bytes,
            "SUnreclaim" => sunreclaim = bytes,
            _ => {}
        }
    }
    if !saw_total {
        return None;
    }
    let used = (total - free - buffers - cached - sreclaim).max(0);
    Some(ParsedMemInfo {
        used,
        free,
        buffered: buffers,
        cached,
        slab_reclaimable: sreclaim,
        slab_unreclaimable: sunreclaim,
    })
}

pub fn parse_proc_net_dev(raw: &str) -> Vec<(String, i64, i64)> {
    let mut out = Vec::with_capacity(8);
    for line in raw.lines().skip(2) {
        let Some((iface_raw, stats)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_raw.trim();
        if iface.is_empty() || iface == "lo" {
            continue;
        }
        let mut parsed = stats
            .split_whitespace()
            .filter_map(|s| s.parse::<i64>().ok());
        let Some(rx_bytes) = parsed.next() else {
            continue;
        };
        let Some(tx_bytes) = parsed.nth(7) else {
            continue;
        };
        out.push((iface.to_string(), rx_bytes, tx_bytes));
    }
    out
}

pub fn build_host_metrics_entries(s: &HostMetricsSample) -> Vec<OtlpMetric<'_>> {
    let ts = s.timestamp_unix_ns;
    let gauge = |name: &'static str, val: f64| OtlpMetric {
        name,
        unit: "1",
        gauge: Some(OtlpGauge {
            data_points: vec![OtlpNumberDataPoint {
                time_unix_nano: ts,
                as_double: Some(val),
                as_int: None,
                attributes: Vec::new(),
            }],
        }),
        sum: None,
    };
    fn sum_metric<'a>(
        name: &'static str,
        unit: &'static str,
        is_monotonic: bool,
        data_points: Vec<OtlpNumberDataPoint<'a>>,
    ) -> OtlpMetric<'a> {
        OtlpMetric {
            name,
            unit,
            gauge: None,
            sum: Some(OtlpSum {
                aggregation_temporality: 2,
                is_monotonic,
                data_points,
            }),
        }
    }
    let cpu_dps = s
        .cpu_cores
        .iter()
        .flat_map(|c| {
            let cpu_name = c.cpu.as_str();
            [
                ("user", c.user_s),
                ("system", c.system_s),
                ("idle", c.idle_s),
                ("iowait", c.iowait_s),
            ]
            .into_iter()
            .map(move |(st, val)| OtlpNumberDataPoint {
                time_unix_nano: ts,
                as_double: Some(val),
                as_int: None,
                attributes: vec![
                    OtlpKeyValue::borrowed("cpu", cpu_name),
                    OtlpKeyValue::borrowed("state", st),
                ],
            })
        })
        .collect();
    let mem_dps = [
        ("used", s.mem_used_bytes),
        ("free", s.mem_free_bytes),
        ("buffered", s.mem_buffered_bytes),
        ("cached", s.mem_cached_bytes),
        ("slab_reclaimable", s.mem_slab_reclaimable_bytes),
        ("slab_unreclaimable", s.mem_slab_unreclaimable_bytes),
    ]
    .into_iter()
    .map(|(st, val)| OtlpNumberDataPoint {
        time_unix_nano: ts,
        as_double: None,
        as_int: Some(val),
        attributes: vec![OtlpKeyValue::borrowed("state", st)],
    })
    .collect();
    let net_dps: Vec<OtlpNumberDataPoint<'_>> = s
        .net_ifaces
        .iter()
        .flat_map(|(dev, rx, tx)| {
            let dev_name = dev.as_str();
            [("receive", *rx), ("transmit", *tx)]
                .into_iter()
                .map(move |(dir, val)| OtlpNumberDataPoint {
                    time_unix_nano: ts,
                    as_double: None,
                    as_int: Some(val),
                    attributes: vec![
                        OtlpKeyValue::borrowed("device", dev_name),
                        OtlpKeyValue::borrowed("direction", dir),
                    ],
                })
        })
        .collect();

    let mut entries = vec![
        gauge("system.cpu.load_average.1m", s.load_1m),
        gauge("system.cpu.load_average.5m", s.load_5m),
        gauge("system.cpu.load_average.15m", s.load_15m),
        sum_metric(
            "system.cpu.logical.count",
            "{cpu}",
            false,
            vec![OtlpNumberDataPoint {
                time_unix_nano: ts,
                as_double: None,
                as_int: Some(s.cpu_logical_count),
                attributes: Vec::new(),
            }],
        ),
        sum_metric("system.cpu.time", "s", true, cpu_dps),
        sum_metric("system.memory.usage", "By", false, mem_dps),
    ];
    if !net_dps.is_empty() {
        entries.push(sum_metric("system.network.io", "By", true, net_dps));
    }
    if let (Some(used), Some(free)) = (s.fs_used_bytes, s.fs_free_bytes) {
        let fs_dps = [("used", used), ("free", free)]
            .into_iter()
            .map(|(st, val)| OtlpNumberDataPoint {
                time_unix_nano: ts,
                as_double: None,
                as_int: Some(val),
                attributes: vec![
                    OtlpKeyValue::borrowed("mountpoint", "/data"),
                    OtlpKeyValue::borrowed("state", st),
                ],
            })
            .collect();
        entries.push(sum_metric("system.filesystem.usage", "By", false, fs_dps));
    }
    entries
}

fn clk_tck_hz() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: sysconf(_SC_CLK_TCK) reads kernel tick rate without pointers.
        let v = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if v > 0 {
            return v as f64;
        }
    }
    100.0
}

#[allow(clippy::unnecessary_cast)]
fn read_fs_usage(path: &Path) -> Option<(i64, i64)> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let target = if path.exists() { path } else { Path::new("/") };
        let c_path = CString::new(target.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c_path` is NUL-terminated and `st` is valid stack storage.
        if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
            return None;
        }
        let bsize = st.f_frsize as u64;
        let total = (st.f_blocks as u64).saturating_mul(bsize);
        let free = (st.f_bfree as u64).saturating_mul(bsize);
        let used = total.saturating_sub(free);
        Some((
            used.min(i64::MAX as u64) as i64,
            free.min(i64::MAX as u64) as i64,
        ))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_files_and_builds_host_metrics_payload() {
        let (l1, l5, l15) = parse_proc_loadavg("0.42 0.31 0.25 1/180 4210\n").unwrap();
        assert!((l1 - 0.42).abs() < 1e-6 && (l5 - 0.31).abs() < 1e-6 && (l15 - 0.25).abs() < 1e-6);

        let stat = "cpu  100 20 50 1000 10 5 5 0 0 0\ncpu0 60 10 30 500 5 2 3 0 0 0\ncpu1 40 10 20 500 5 3 2 0 0 0\n";
        let cores = parse_proc_stat(stat, 100.0);
        assert_eq!(cores.len(), 2);
        assert!((cores[0].user_s - 0.70).abs() < 1e-6);

        let mem = parse_proc_meminfo("MemTotal: 4000000 kB\nMemFree: 500000 kB\nBuffers: 100000 kB\nCached: 900000 kB\nSReclaimable: 100000 kB\nSUnreclaim: 50000 kB\n").unwrap();
        assert_eq!(mem.used, 2_400_000 * 1024);

        let net = parse_proc_net_dev("Inter-|   Receive\n face |bytes packets\n    lo: 100 1 0 0 0 0 0 0 100 1 0 0 0 0 0 0\n rmnet_data0: 4096 10 0 0 0 0 0 0 2048 8 0 0 0 0 0 0\n");
        assert_eq!(net, vec![("rmnet_data0".to_string(), 4096, 2048)]);

        let sample = HostMetricsSample {
            timestamp_unix_ns: 1_797_600_000_000_000_000,
            load_1m: l1,
            load_5m: l5,
            load_15m: l15,
            cpu_logical_count: 2,
            cpu_cores: cores,
            mem_used_bytes: mem.used,
            mem_free_bytes: mem.free,
            mem_buffered_bytes: mem.buffered,
            mem_cached_bytes: mem.cached,
            mem_slab_reclaimable_bytes: mem.slab_reclaimable,
            mem_slab_unreclaimable_bytes: mem.slab_unreclaimable,
            net_ifaces: net,
            fs_used_bytes: Some(1_000_000),
            fs_free_bytes: Some(2_000_000),
        };
        let entries = build_host_metrics_entries(&sample);
        let encoded: Vec<serde_json::Value> =
            serde_json::from_slice(&serde_json::to_vec(&entries).unwrap()).unwrap();
        let names: Vec<&str> = encoded.iter().filter_map(|e| e["name"].as_str()).collect();
        for req in [
            "system.cpu.load_average.1m",
            "system.cpu.logical.count",
            "system.cpu.time",
            "system.memory.usage",
            "system.network.io",
            "system.filesystem.usage",
        ] {
            assert!(names.contains(&req), "missing {req}");
        }
        assert_eq!(encoded[3]["sum"]["dataPoints"][0]["asInt"], "2");
        assert!(encoded[0]["gauge"]["dataPoints"][0]
            .get("attributes")
            .is_none());
    }
}
