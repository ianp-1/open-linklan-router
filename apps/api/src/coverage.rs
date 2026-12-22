use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

static COVERAGE_FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();

fn open_logger() -> Option<Mutex<File>> {
    let raw = std::env::var_os("LINKLAN_COVERAGE_LOG")?;
    if raw.is_empty() {
        return None;
    }
    let path = Path::new(&raw);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
        .map(Mutex::new)
}

fn write_line_to(slot: &Mutex<File>, line: &str) {
    if let Ok(mut file) = slot.lock() {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }
}

pub fn record_http(method: &str, path: &str, status: u16) {
    let Some(slot) = COVERAGE_FILE.get_or_init(open_logger).as_ref() else {
        return;
    };
    let line = serde_json::json!({
        "kind": "http",
        "method": method,
        "path": path,
        "status": status,
    })
    .to_string();
    write_line_to(slot, &line);
}

pub fn record_sse(event: &str) {
    let Some(slot) = COVERAGE_FILE.get_or_init(open_logger).as_ref() else {
        return;
    };
    let line = serde_json::json!({
        "kind": "sse",
        "event": event,
    })
    .to_string();
    write_line_to(slot, &line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_line_to_appends_valid_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cov.jsonl");
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        let lock = Mutex::new(file);
        write_line_to(
            &lock,
            &serde_json::json!({"kind":"http","method":"GET","path":"/api/health","status":200})
                .to_string(),
        );
        write_line_to(
            &lock,
            &serde_json::json!({"kind":"sse","event":"Telemetry"}).to_string(),
        );
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["path"], "/api/health");
        assert_eq!(lines[1]["event"], "Telemetry");
    }

    #[test]
    fn record_http_and_sse_are_noop_when_env_unset() {
        if std::env::var_os("LINKLAN_COVERAGE_LOG").is_none() {
            record_http("GET", "/api/noop", 200);
            record_sse("Telemetry");
            assert!(COVERAGE_FILE.get().is_none_or(Option::is_none));
        }
    }
}
