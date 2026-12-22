use std::cell::Cell;
use std::fmt;

use tracing::field::{Field, Visit};
use tracing::metadata::LevelFilter;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::Layer;

use crate::redact::{LogRedactor, LogRing};

thread_local! {
    static IN_TRACING_LAYER: Cell<bool> = const { Cell::new(false) };
}

struct ReentryGuard;

impl ReentryGuard {
    fn enter() -> Option<Self> {
        IN_TRACING_LAYER.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for ReentryGuard {
    fn drop(&mut self) {
        IN_TRACING_LAYER.with(|flag| flag.set(false));
    }
}

#[derive(Clone, Debug)]
pub struct LogRingTracingLayer {
    logs: LogRing,
}

impl LogRingTracingLayer {
    pub fn new(logs: LogRing) -> Self {
        Self { logs }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetDirective {
    target: String,
    level: LevelFilter,
}

#[derive(Clone, Debug)]
pub(crate) struct RustLogFilter {
    default_level: LevelFilter,
    targets: Vec<TargetDirective>,
    max_level: LevelFilter,
}

impl RustLogFilter {
    pub(crate) fn from_default_env() -> Self {
        match std::env::var("RUST_LOG") {
            Ok(spec) if !spec.trim().is_empty() => Self::parse(&spec),
            _ => Self::parse("info"),
        }
    }

    pub(crate) fn parse(spec: &str) -> Self {
        let mut default_level: Option<LevelFilter> = None;
        let mut targets: Vec<TargetDirective> = Vec::new();

        for raw_part in spec.split(',') {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((raw_target, raw_level)) = part.split_once('=') {
                let target = raw_target.trim();
                let Some(level) = parse_level_filter(raw_level.trim()) else {
                    continue;
                };
                if target.is_empty() {
                    default_level = Some(level);
                } else if let Some(existing) = targets.iter_mut().find(|d| d.target == target) {
                    existing.level = level;
                } else {
                    targets.push(TargetDirective {
                        target: target.to_string(),
                        level,
                    });
                }
            } else if let Some(level) = parse_level_filter(part) {
                default_level = Some(level);
            }
        }

        let default_level = match (default_level, targets.is_empty()) {
            (Some(level), _) => level,
            (None, false) => LevelFilter::ERROR,
            (None, true) => LevelFilter::INFO,
        };

        // Longest prefix first so the first match is always the most specific target rule.
        targets.sort_by_key(|a| std::cmp::Reverse(a.target.len()));

        let mut max_level = default_level;
        for d in &targets {
            if d.level > max_level {
                max_level = d.level;
            }
        }

        Self {
            default_level,
            targets,
            max_level,
        }
    }

    pub(crate) fn allows(&self, target: &str, level: Level) -> bool {
        let limit = self
            .targets
            .iter()
            .find(|d| target_matches_prefix(target, &d.target))
            .map_or(self.default_level, |d| d.level);
        LevelFilter::from_level(level) <= limit
    }
}

fn parse_level_filter(raw: &str) -> Option<LevelFilter> {
    if raw.eq_ignore_ascii_case("off") {
        Some(LevelFilter::OFF)
    } else if raw.eq_ignore_ascii_case("error") {
        Some(LevelFilter::ERROR)
    } else if raw.eq_ignore_ascii_case("warn") {
        Some(LevelFilter::WARN)
    } else if raw.eq_ignore_ascii_case("info") {
        Some(LevelFilter::INFO)
    } else if raw.eq_ignore_ascii_case("debug") {
        Some(LevelFilter::DEBUG)
    } else if raw.eq_ignore_ascii_case("trace") {
        Some(LevelFilter::TRACE)
    } else {
        None
    }
}

fn target_matches_prefix(target: &str, prefix: &str) -> bool {
    target == prefix
        || (target.starts_with(prefix)
            && target.as_bytes().get(prefix.len()..prefix.len() + 2) == Some(b"::"))
}

impl<S: Subscriber> Layer<S> for RustLogFilter {
    fn enabled(&self, metadata: &Metadata<'_>, _ctx: Context<'_, S>) -> bool {
        self.allows(metadata.target(), *metadata.level())
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(self.max_level)
    }
}

pub fn init_tracing(logs: LogRing) {
    let filter = RustLogFilter::from_default_env();
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .with(LogRingTracingLayer::new(logs))
        .try_init();
}

pub fn scoped_tracing_guard(logs: LogRing) -> tracing::subscriber::DefaultGuard {
    let subscriber = tracing_subscriber::registry().with(LogRingTracingLayer::new(logs));
    tracing::subscriber::set_default(subscriber)
}

impl<S: Subscriber> Layer<S> for LogRingTracingLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let Some(_guard) = ReentryGuard::enter() else {
            return;
        };
        let meta = event.metadata();
        let level = level_str(*meta.level());
        let module = meta.target();
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        let formatted = visitor.finish();
        if formatted.is_empty() {
            return;
        }
        self.logs.push(level, module, &formatted);
    }
}

fn level_str(level: Level) -> &'static str {
    match level {
        Level::ERROR => "ERROR",
        Level::WARN => "WARN",
        Level::INFO => "INFO",
        Level::DEBUG => "DEBUG",
        Level::TRACE => "TRACE",
    }
}

fn is_sensitive_field(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "token"
            | "password"
            | "secret"
            | "authorization"
            | "bearer"
            | "bark_key"
            | "hmac"
            | "smtp_password"
            | "wpa_passphrase"
            | "passphrase"
            | "pre_shared_key"
            | "psk"
            | "imsi"
            | "msisdn"
            | "cookie"
            | "linklan_session"
            | "session"
            | "imei"
            | "eid"
            | "iccid"
            | "sn"
            | "auth_key"
            | "authkey"
    )
}

fn redact_field_value(name: &str, value: &str) -> String {
    if is_sensitive_field(name) {
        return "[REDACTED]".to_string();
    }
    if value
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
    {
        return "Bearer [REDACTED]".to_string();
    }
    if let Some((prefix, _)) = split_auth_bearer(value) {
        return format!("{prefix}[REDACTED]");
    }
    LogRedactor::redact(value)
}

fn split_auth_bearer(value: &str) -> Option<(&str, &str)> {
    let lower = value.to_ascii_lowercase();
    let idx = lower.find("authorization:")?;
    let end = idx + "authorization:".len();
    Some((&value[..end], &value[end..]))
}

#[derive(Default)]
struct EventVisitor {
    message: Option<String>,
    fields: Vec<(String, String)>,
}

impl EventVisitor {
    fn record_value(&mut self, field: &Field, raw: String) {
        let name = field.name();
        if name == "message" {
            self.message = Some(LogRedactor::redact(&raw));
        } else {
            let clean = redact_field_value(name, &raw);
            self.fields.push((name.to_string(), clean));
        }
    }

    fn finish(self) -> String {
        let mut parts = Vec::with_capacity(self.fields.len() + 1);
        if let Some(msg) = self.message {
            let trimmed = msg.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
        for (k, v) in self.fields {
            parts.push(format!("{k}={v}"));
        }
        parts.join(" ")
    }
}

impl Visit for EventVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_value(field, value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record_value(field, format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn tracing_layer_forwards_events_and_invokes_sink() {
        let logs = LogRing::new();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_sink = Arc::clone(&captured);
        logs.set_sink(Arc::new(move |level, module, msg| {
            captured_sink.lock().unwrap().push((
                level.to_string(),
                module.to_string(),
                msg.to_string(),
            ));
        }));

        let subscriber =
            tracing_subscriber::registry().with(LogRingTracingLayer::new(logs.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "core_test", code = 200, "router started");
            tracing::warn!(target: "core_test", retries = 3, "transient timeout");
        });

        let lines = logs.snapshot();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("INFO core_test router started code=200"));
        assert!(lines[1].contains("WARN core_test transient timeout retries=3"));

        let sink_events = captured.lock().unwrap();
        assert_eq!(sink_events.len(), 2);
        assert_eq!(sink_events[0].0, "INFO");
        assert_eq!(sink_events[0].1, "core_test");
        assert_eq!(sink_events[0].2, "router started code=200");
    }

    #[test]
    fn tracing_layer_redacts_secrets_in_message_and_fields() {
        let logs = LogRing::new();
        let subscriber =
            tracing_subscriber::registry().with(LogRingTracingLayer::new(logs.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(
                target: "auth_test",
                password = "alpha beta gamma",
                header = "Authorization: Bearer jwtsecret99",
                mac = "02:00:aa:bb:00:03",
                key = "tskey-auth-k123-xyz",
                "login failed token=inline_secret iccid=8901000000000000099F"
            );
        });

        let lines = logs.snapshot();
        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        for leaked in [
            "alpha",
            "beta",
            "gamma",
            "jwtsecret99",
            "aa:bb",
            "tskey-auth-k123-xyz",
            "inline_secret",
            "8901000000000000099F",
        ] {
            assert!(!line.contains(leaked), "leaked {leaked} in {line}");
        }
        assert!(line.contains("password=[REDACTED]"));
        assert!(line.contains("header=Authorization:[REDACTED]"));
        assert!(line.contains("02:00:**:**:00:03"));
        assert!(line.contains("key=[REDACTED]"));
        assert!(line.contains("token=[REDACTED]"));
        assert!(line.contains("iccid=[REDACTED]"));
    }

    #[test]
    fn tracing_layer_guards_against_reentrant_sink_logging() {
        let logs = LogRing::new();
        let sink_calls = Arc::new(Mutex::new(0usize));
        let sink_calls_ref = Arc::clone(&sink_calls);
        logs.set_sink(Arc::new(move |_level, _module, _msg| {
            *sink_calls_ref.lock().unwrap() += 1;
            tracing::info!(target: "reentrant", "nested event must be skipped");
        }));

        let subscriber =
            tracing_subscriber::registry().with(LogRingTracingLayer::new(logs.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "outer", "outer event");
        });

        assert_eq!(*sink_calls.lock().unwrap(), 1);
        assert_eq!(logs.snapshot().len(), 1);
        assert!(logs.snapshot()[0].contains("outer event"));
    }

    #[test]
    fn rust_log_filter_parses_directives_and_filters_subscriber_events() {
        let default_f = RustLogFilter::parse("");
        assert!(default_f.allows("any::mod", Level::INFO));
        assert!(!default_f.allows("any::mod", Level::DEBUG));

        let invalid_f = RustLogFilter::parse("not_a_level,also=bogus");
        assert!(invalid_f.allows("any::mod", Level::INFO));
        assert!(!invalid_f.allows("any::mod", Level::DEBUG));

        let f = RustLogFilter::parse("warn,core_test=debug,core_test::deep=trace,noisy=off");
        assert!(!f.allows("other", Level::INFO));
        assert!(f.allows("other", Level::WARN));
        assert!(f.allows("core_test", Level::DEBUG));
        assert!(f.allows("core_test::sub", Level::DEBUG));
        assert!(!f.allows("core_test::sub", Level::TRACE));
        assert!(f.allows("core_test::deep", Level::TRACE));
        assert!(!f.allows("core_test_extra", Level::INFO));
        assert!(!f.allows("noisy", Level::ERROR));
        assert!(!f.allows("noisy::child", Level::ERROR));

        let logs = LogRing::new();
        let subscriber = tracing_subscriber::registry()
            .with(f)
            .with(LogRingTracingLayer::new(logs.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "other", "suppressed info");
            tracing::warn!(target: "other", "allowed warn");
            tracing::debug!(target: "core_test::sub", "allowed debug");
            tracing::trace!(target: "core_test::sub", "suppressed trace");
            tracing::trace!(target: "core_test::deep", "allowed deep trace");
            tracing::error!(target: "noisy::child", "suppressed off");
        });
        let lines = logs.snapshot();
        assert_eq!(lines.len(), 3, "got {lines:?}");
        assert!(lines[0].contains("allowed warn"));
        assert!(lines[1].contains("allowed debug"));
        assert!(lines[2].contains("allowed deep trace"));
    }

    #[test]
    fn init_tracing_is_idempotent() {
        let logs = LogRing::new();
        init_tracing(logs.clone());
        init_tracing(logs);
    }

    #[test]
    fn scoped_tracing_guard_isolates_parallel_threads_and_redacts() {
        use std::sync::Barrier;

        let thread_count = 4usize;
        let barrier = Arc::new(Barrier::new(thread_count));
        let handles: Vec<_> = (0..thread_count)
            .map(|id| {
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let logs = LogRing::new();
                    let secret_pw = format!("scoped_pw_secret_{id}");
                    let secret_tok = format!("scoped_tok_secret_{id}");
                    let guard = scoped_tracing_guard(logs.clone());
                    barrier.wait();
                    tracing::warn!(
                        target: "scoped_test",
                        thread_id = id,
                        password = %secret_pw,
                        "isolated event thread={id} token={secret_tok}"
                    );
                    barrier.wait();
                    drop(guard);
                    tracing::info!(target: "scoped_test", "after drop thread={id}");

                    let lines = logs.snapshot();
                    assert_eq!(lines.len(), 1, "thread {id} got {lines:?}");
                    let line = &lines[0];
                    assert!(line.contains(&format!("isolated event thread={id}")));
                    assert!(line.contains(&format!("thread_id={id}")));
                    assert!(line.contains("password=[REDACTED]"));
                    assert!(line.contains("token=[REDACTED]"));
                    assert!(!line.contains(&secret_pw), "leaked password in {line}");
                    assert!(!line.contains(&secret_tok), "leaked token in {line}");
                    assert!(!line.contains("after drop"));
                })
            })
            .collect();

        for handle in handles {
            handle.join().expect("scoped tracing worker panicked");
        }
    }
}
