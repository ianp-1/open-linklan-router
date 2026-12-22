use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::clock::now_rfc3339;
pub use linklan_types::redact::LogRedactor;

const MAX_LOG_LINES: usize = 200;

type LogSink = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

#[derive(Clone)]
pub struct LogRing {
    lines: Arc<Mutex<VecDeque<String>>>,
    sink: Arc<Mutex<Option<LogSink>>>,
}

impl std::fmt::Debug for LogRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogRing").finish_non_exhaustive()
    }
}

impl Default for LogRing {
    fn default() -> Self {
        Self::new()
    }
}

impl LogRing {
    pub fn new() -> Self {
        Self {
            lines: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES))),
            sink: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_sink(&self, sink: LogSink) {
        if let Ok(mut guard) = self.sink.lock() {
            *guard = Some(sink);
        }
    }

    pub fn push(&self, level: &str, module: &str, msg: &str) {
        let clean = self.push_local(level, module, msg);
        let sink = self.sink.lock().ok().and_then(|g| g.clone());
        if let Some(cb) = sink {
            cb(level, module, &clean);
        }
    }

    pub fn push_local(&self, level: &str, module: &str, msg: &str) -> String {
        let clean = LogRedactor::redact(msg);
        let line = format!("{} {} {} {}", now_rfc3339(), level, module, clean);
        if let Ok(mut guard) = self.lines.lock() {
            if guard.len() >= MAX_LOG_LINES {
                guard.pop_front();
            }
            guard.push_back(line);
        }
        clean
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }
}

pub fn install_panic_hook(state_dir: &Path) {
    let panic_path: PathBuf = state_dir.join("last_panic.txt");
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".to_string());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            *s
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.as_str()
        } else {
            "panic"
        };
        let sanitized = LogRedactor::redact(msg);
        let summary = format!("{} panic at {}: {}\n", now_rfc3339(), loc, sanitized);
        if let Some(parent) = panic_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&panic_path)
        {
            let _ = f.write_all(summary.as_bytes());
            let _ = f.sync_all();
        }
        default_hook(info);
    }));
}
