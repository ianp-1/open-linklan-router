use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};
use tokio::sync::{Notify, RwLock};

use super::{check_range, save_agent_config, validate_slug_id};
use crate::clock::{format_rfc3339_millis, now_rfc3339};
use crate::config::AgentConfig;
use crate::config_store::JsonStateStore;
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{ScheduleRule, ScheduleRuleAction, SchedulerConfig, SchedulerUpdateRequest};

const MAX_SCHEDULE_RULES: usize = 32;
/// Upper bound for a single sleep so wall-clock NTP adjustments are observed within an hour
/// while still avoiding periodic wakeups (<= 1 wake/hr instead of 120/hr at 30s).
const MAX_SCHEDULER_SLEEP: Duration = Duration::from_secs(3600);
/// Small positive cushion when sleeping to a minute boundary so monotonic/realtime jitter never
/// wakes a few milliseconds before `HH:MM:00`.
const DEADLINE_JITTER_MARGIN: Duration = Duration::from_millis(250);

pub type RuleExecutor =
    Arc<dyn Fn(ScheduleRule) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct SchedulerState {
    last_run_at: Option<String>,
    last_run_date: Option<String>,
    #[serde(deserialize_with = "deserialize_rules_skipping_legacy")]
    rules: Vec<ScheduleRule>,
    rule_last_run_key: BTreeMap<String, String>,
}

fn deserialize_rules_skipping_legacy<'de, D>(deserializer: D) -> Result<Vec<ScheduleRule>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw_rules = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let mut out = Vec::with_capacity(raw_rules.len());
    for item in raw_rules {
        if item.get("action").and_then(serde_json::Value::as_str) == Some("activate_scene") {
            continue;
        }
        let rule =
            serde_json::from_value::<ScheduleRule>(item).map_err(serde::de::Error::custom)?;
        out.push(rule);
    }
    Ok(out)
}

#[derive(Clone)]
pub struct SchedulerManager {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    logs: LogRing,
    state: JsonStateStore<SchedulerState>,
    wake: Arc<Notify>,
    rule_executor: Arc<StdRwLock<Option<RuleExecutor>>>,
}

impl SchedulerManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        logs: LogRing,
    ) -> Self {
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            logs,
            state: JsonStateStore::load_or_default(data_dir.join("state/scheduler.json"), 0o600),
            wake: Arc::new(Notify::new()),
            rule_executor: Arc::new(StdRwLock::new(None)),
        }
    }

    pub fn set_rule_executor(&self, exec: RuleExecutor) {
        if let Ok(mut g) = self.rule_executor.write() {
            *g = Some(exec);
        }
    }

    pub fn spawn_timer(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            this.timer_loop().await;
        });
    }

    async fn timer_loop(&self) {
        loop {
            let (enabled, time_str, tz_str) = {
                let cfg = self.config.read().await;
                (
                    cfg.nightly_reboot_enabled,
                    cfg.nightly_reboot_time.clone(),
                    cfg.timezone.clone(),
                )
            };
            let has_rules = self
                .state
                .read_sync(|st| st.rules.iter().any(|r| r.enabled));
            if !enabled && !has_rules {
                self.wake.notified().await;
                continue;
            }
            if let Ok(offset) = parse_tz_offset(&tz_str) {
                let local_now = OffsetDateTime::now_utc().to_offset(offset);
                let date_key = format!(
                    "{:04}-{:02}-{:02}",
                    local_now.year(),
                    u8::from(local_now.month()),
                    local_now.day()
                );
                let minute_key = format!(
                    "{date_key} {:02}:{:02}",
                    local_now.hour(),
                    local_now.minute()
                );
                let weekday = local_now.weekday().number_days_from_sunday();

                if enabled {
                    if let Ok((hh, mm)) = parse_hhmm(&time_str) {
                        if local_now.hour() == hh && local_now.minute() == mm {
                            let ts = now_rfc3339();
                            match self
                                .state
                                .try_update_if(|st| {
                                    if st.last_run_date.as_deref() == Some(date_key.as_str()) {
                                        return Ok(None);
                                    }
                                    st.last_run_at = Some(ts);
                                    st.last_run_date = Some(date_key.clone());
                                    Ok(Some(()))
                                })
                                .await
                            {
                                Ok(Some(())) => {
                                    self.logs.push(
                                        "INFO",
                                        "services::scheduler",
                                        "triggering scheduled nightly reboot",
                                    );
                                    self.trigger_reboot().await;
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    self.logs.push(
                                        "ERROR",
                                        "services::scheduler",
                                        &format!(
                                            "aborting nightly reboot because scheduler state persist failed: {e}"
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }

                self.evaluate_due_rules(weekday, local_now.hour(), local_now.minute(), &minute_key)
                    .await;

                let next_wait = self.state.read_sync(|st| {
                    let reboot_hhmm = enabled.then(|| parse_hhmm(&time_str).ok()).flatten();
                    next_enabled_deadline(
                        OffsetDateTime::now_utc(),
                        offset,
                        reboot_hhmm,
                        st.last_run_date.as_deref(),
                        &st.rules,
                        &st.rule_last_run_key,
                    )
                });
                match next_wait {
                    Some(wait) => {
                        let sleep_for = wait
                            .saturating_add(DEADLINE_JITTER_MARGIN)
                            .min(MAX_SCHEDULER_SLEEP);
                        tokio::select! {
                            _ = self.wake.notified() => {}
                            _ = tokio::time::sleep(sleep_for) => {}
                        }
                    }
                    None => {
                        self.wake.notified().await;
                    }
                }
            } else {
                self.wake.notified().await;
            }
        }
    }

    async fn evaluate_due_rules(&self, weekday: u8, hour: u8, minute: u8, minute_key: &str) {
        let ts = now_rfc3339();
        let due_rules = match self
            .state
            .try_update_if(|st| {
                let SchedulerState {
                    rules,
                    rule_last_run_key,
                    ..
                } = st;
                let mut due = Vec::new();
                let mut triggered_ids = Vec::new();
                for rule in rules.iter_mut() {
                    if !rule.enabled || rule.hour != hour || rule.minute != minute {
                        continue;
                    }
                    if !rule.days_of_week.is_empty() && !rule.days_of_week.contains(&weekday) {
                        continue;
                    }
                    if rule_last_run_key.get(&rule.id).map(String::as_str) == Some(minute_key) {
                        continue;
                    }
                    rule.last_run_at = Some(ts.clone());
                    triggered_ids.push(rule.id.clone());
                    due.push(rule.clone());
                }
                if due.is_empty() {
                    return Ok(None);
                }
                for id in triggered_ids {
                    rule_last_run_key.insert(id, minute_key.to_string());
                }
                Ok(Some(due))
            })
            .await
        {
            Ok(Some(due)) => due,
            Ok(None) => return,
            Err(e) => {
                self.logs.push(
                    "ERROR",
                    "services::scheduler",
                    &format!(
                        "aborting due schedule rules because scheduler state persist failed: {e}"
                    ),
                );
                return;
            }
        };

        let exec_opt = self.rule_executor.read().ok().and_then(|g| g.clone());
        for rule in due_rules {
            self.logs.push(
                "INFO",
                "services::scheduler",
                &format!(
                    "executing scheduled rule '{}' action={:?}",
                    rule.id, rule.action
                ),
            );
            if rule.action == ScheduleRuleAction::Reboot {
                self.trigger_reboot().await;
            } else if let Some(ref exec) = exec_opt {
                exec(rule).await;
            }
        }
    }

    async fn trigger_reboot(&self) {
        let res = self.runner.run("svc", ["power", "reboot"]).await;
        if res.is_err() {
            let _ = self.runner.run("reboot", std::iter::empty::<&str>()).await;
        }
    }

    pub async fn get_config(&self) -> AppResult<SchedulerConfig> {
        let cfg = self.config.read().await.clone();
        let st = self.state.snapshot();
        let next_run_at = if cfg.nightly_reboot_enabled {
            compute_next_run_rfc3339(&cfg.nightly_reboot_time, &cfg.timezone)
        } else {
            None
        };
        Ok(SchedulerConfig {
            nightly_reboot_enabled: cfg.nightly_reboot_enabled,
            nightly_reboot_time: cfg.nightly_reboot_time,
            timezone: cfg.timezone,
            last_run_at: st.last_run_at,
            next_run_at,
            rules: st.rules,
        })
    }

    pub async fn update_config(&self, req: SchedulerUpdateRequest) -> AppResult<SchedulerConfig> {
        parse_hhmm(&req.nightly_reboot_time)?;
        let tz = req.timezone.unwrap_or_else(|| "UTC".to_string());
        parse_tz_offset(&tz)?;

        let validated_rules = match req.rules {
            Some(list) => Some(validate_rules(list)?),
            None => None,
        };

        // Persist rules JSON first (if provided) so config.toml is not left partially updated on ENOSPC.
        let prev_rules = if let Some(rules) = validated_rules {
            let old = self
                .state
                .update(|st| std::mem::replace(&mut st.rules, rules))
                .await?;
            Some(old)
        } else {
            None
        };
        if let Err(e) = save_agent_config(&self.config, &self.config_path, |cfg| {
            cfg.nightly_reboot_enabled = req.nightly_reboot_enabled;
            cfg.nightly_reboot_time = req.nightly_reboot_time.clone();
            cfg.timezone = tz.clone();
        })
        .await
        {
            if let Some(old) = prev_rules {
                let _ = self.state.update(|st| st.rules = old).await;
            }
            return Err(e);
        }
        self.wake.notify_one();
        self.get_config().await
    }
}

fn validate_rules(rules: Vec<ScheduleRule>) -> AppResult<Vec<ScheduleRule>> {
    if rules.len() > MAX_SCHEDULE_RULES {
        return Err(AppError::bad_request(format!(
            "at most {MAX_SCHEDULE_RULES} schedule rules are allowed"
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(rules.len());
    for mut rule in rules {
        rule.id = validate_slug_id(&rule.id, "rule id", 32, true)?;
        if !seen.insert(rule.id.clone()) {
            return Err(AppError::bad_request(format!(
                "duplicate rule id '{}'",
                rule.id
            )));
        }
        rule.name = rule.name.trim().to_string();
        if rule.name.is_empty() || rule.name.len() > 64 {
            return Err(AppError::bad_request("rule name must be 1..=64 chars"));
        }
        if rule.hour > 23 || rule.minute > 59 {
            return Err(AppError::bad_request(
                "rule hour/minute out of range (0..23 / 0..59)",
            ));
        }
        if rule.days_of_week.iter().any(|&d| d > 6) {
            return Err(AppError::bad_request(
                "rule days_of_week entries must be 0..=6",
            ));
        }
        if let Some(soc) = rule.desk_cap_soc {
            check_range("desk_cap_soc", soc, 50, 90)?;
        }
        out.push(rule);
    }
    Ok(out)
}

pub fn parse_hhmm(raw: &str) -> AppResult<(u8, u8)> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if parts.len() != 2 || parts[0].len() != 2 || parts[1].len() != 2 {
        return Err(AppError::bad_request(
            "nightly_reboot_time must match HH:MM",
        ));
    }
    let hh = parts[0]
        .parse::<u8>()
        .map_err(|_| AppError::bad_request("invalid hour in nightly_reboot_time"))?;
    let mm = parts[1]
        .parse::<u8>()
        .map_err(|_| AppError::bad_request("invalid minute in nightly_reboot_time"))?;
    if hh > 23 || mm > 59 {
        return Err(AppError::bad_request(
            "nightly_reboot_time out of range (00:00..23:59)",
        ));
    }
    Ok((hh, mm))
}

pub fn parse_tz_offset(raw: &str) -> AppResult<UtcOffset> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("UTC") || trimmed.eq_ignore_ascii_case("GMT") {
        return Ok(UtcOffset::UTC);
    }
    let rest = trimmed
        .strip_prefix("UTC")
        .or_else(|| trimmed.strip_prefix("GMT"))
        .unwrap_or(trimmed);
    let sign = if let Some(r) = rest.strip_prefix('+') {
        (1i8, r)
    } else if let Some(r) = rest.strip_prefix('-') {
        (-1i8, r)
    } else {
        return Err(AppError::bad_request("timezone must be UTC or UTC±HH[:MM]"));
    };
    let (h_str, m_str) = sign.1.split_once(':').unwrap_or((sign.1, "0"));
    let h = h_str
        .parse::<i8>()
        .map_err(|_| AppError::bad_request("invalid timezone hour offset"))?;
    let m = m_str
        .parse::<i8>()
        .map_err(|_| AppError::bad_request("invalid timezone minute offset"))?;
    if !(0..=14).contains(&h) || !(0..=59).contains(&m) {
        return Err(AppError::bad_request("timezone offset out of range"));
    }
    UtcOffset::from_hms(sign.0 * h, sign.0 * m, 0)
        .map_err(|_| AppError::bad_request("invalid timezone offset"))
}

fn compute_next_run_rfc3339(hhmm: &str, tz: &str) -> Option<String> {
    let (hh, mm) = parse_hhmm(hhmm).ok()?;
    let offset = parse_tz_offset(tz).ok()?;
    let now_utc = OffsetDateTime::now_utc();
    let local_now = now_utc.to_offset(offset);
    let target_time = Time::from_hms(hh, mm, 0).ok()?;
    let mut target_local =
        PrimitiveDateTime::new(local_now.date(), target_time).assume_offset(offset);
    if target_local <= local_now {
        target_local += time::Duration::days(1);
    }
    Some(format_rfc3339_millis(
        target_local.to_offset(UtcOffset::UTC),
    ))
}

fn duration_until(now: OffsetDateTime, target: OffsetDateTime) -> Duration {
    let diff = target - now;
    if diff.is_negative() || diff.is_zero() {
        Duration::ZERO
    } else {
        diff.unsigned_abs()
    }
}

fn next_occurrence(
    local_now: OffsetDateTime,
    offset: UtcOffset,
    hour: u8,
    minute: u8,
    days_of_week: &[u8],
    ran_this_minute: bool,
) -> Option<Duration> {
    let target_time = Time::from_hms(hour, minute, 0).ok()?;
    let today = local_now.date();
    for day_offset in 0..=7i64 {
        let cand_date = today + time::Duration::days(day_offset);
        let cand_weekday = cand_date.weekday().number_days_from_sunday();
        if !days_of_week.is_empty() && !days_of_week.contains(&cand_weekday) {
            continue;
        }
        let cand_dt = PrimitiveDateTime::new(cand_date, target_time).assume_offset(offset);
        if day_offset == 0 && local_now.hour() == hour && local_now.minute() == minute {
            if !ran_this_minute {
                return Some(Duration::ZERO);
            }
            continue;
        }
        if cand_dt > local_now {
            return Some(duration_until(local_now, cand_dt));
        }
    }
    None
}

/// Computes the exact duration until the next enabled nightly reboot or schedule rule deadline,
/// or `None` when nothing is enabled (so the timer task can park indefinitely on `Notify`).
pub(crate) fn next_enabled_deadline(
    now_utc: OffsetDateTime,
    offset: UtcOffset,
    nightly_reboot_hhmm: Option<(u8, u8)>,
    last_run_date: Option<&str>,
    rules: &[ScheduleRule],
    rule_last_run_key: &BTreeMap<String, String>,
) -> Option<Duration> {
    let local_now = now_utc.to_offset(offset);
    let today = local_now.date();
    let today_key = format!(
        "{:04}-{:02}-{:02}",
        today.year(),
        u8::from(today.month()),
        today.day()
    );
    let mut best: Option<Duration> = None;

    if let Some((hh, mm)) = nightly_reboot_hhmm {
        let ran = last_run_date == Some(today_key.as_str());
        if let Some(d) = next_occurrence(local_now, offset, hh, mm, &[], ran) {
            best = Some(best.map_or(d, |cur| cur.min(d)));
        }
    }
    for rule in rules.iter().filter(|r| r.enabled) {
        let cur_key = format!("{today_key} {:02}:{:02}", rule.hour, rule.minute);
        let ran = rule_last_run_key.get(&rule.id).map(String::as_str) == Some(cur_key.as_str());
        if let Some(d) = next_occurrence(
            local_now,
            offset,
            rule.hour,
            rule.minute,
            &rule.days_of_week,
            ran,
        ) {
            best = Some(best.map_or(d, |cur| cur.min(d)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::Mutex;

    #[test]
    fn parses_hhmm_and_tz_offsets() {
        assert_eq!(parse_hhmm("04:00").unwrap(), (4, 0));
        assert!(parse_hhmm("24:00").is_err());
        assert_eq!(parse_tz_offset("UTC").unwrap(), UtcOffset::UTC);
        assert_eq!(
            parse_tz_offset("UTC-05:00").unwrap(),
            UtcOffset::from_hms(-5, 0, 0).unwrap()
        );
        assert!(compute_next_run_rfc3339("04:00", "UTC").is_some());
    }

    #[tokio::test]
    async fn multi_rule_scheduler_persists_validates_and_runs_once_per_minute() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let mgr = SchedulerManager::new(
            BinRunner::new(dir.path()),
            cfg,
            dir.path().to_path_buf(),
            LogRing::new(),
        );
        let fired = Arc::new(Mutex::new(Vec::<String>::new()));
        let fired_c = Arc::clone(&fired);
        mgr.set_rule_executor(Arc::new(move |rule| {
            let f = Arc::clone(&fired_c);
            Box::pin(async move {
                f.lock().await.push(rule.id);
            })
        }));

        let updated = mgr
            .update_config(SchedulerUpdateRequest {
                nightly_reboot_enabled: false,
                nightly_reboot_time: "04:00".into(),
                timezone: Some("UTC".into()),
                rules: Some(vec![ScheduleRule {
                    id: "night_ap_off".into(),
                    name: "Night AP Off".into(),
                    enabled: true,
                    days_of_week: vec![1, 2, 3, 4, 5],
                    hour: 23,
                    minute: 30,
                    action: ScheduleRuleAction::ToggleAp,
                    enabled_state: Some(false),
                    desk_cap_soc: None,
                    last_run_at: None,
                }]),
            })
            .await
            .unwrap();
        assert_eq!(updated.rules.len(), 1);

        // Wrong day does not fire
        mgr.evaluate_due_rules(0, 23, 30, "2026-12-20 23:30").await;
        assert!(fired.lock().await.is_empty());

        // Matching day + time fires exactly once per minute
        mgr.evaluate_due_rules(1, 23, 30, "2026-12-21 23:30").await;
        mgr.evaluate_due_rules(1, 23, 30, "2026-12-21 23:30").await;
        assert_eq!(fired.lock().await.as_slice(), &["night_ap_off"]);
    }

    #[tokio::test]
    async fn persisted_legacy_activate_scene_rules_are_skipped_without_losing_valid_rules() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("state");
        std::fs::create_dir_all(&state_dir).unwrap();
        let legacy_json = serde_json::json!({
            "last_run_at": "2026-12-20T04:00:00Z",
            "last_run_date": "2026-12-20",
            "rules": [
                {
                    "id": "legacy_scene",
                    "name": "Legacy Stealth",
                    "enabled": true,
                    "days_of_week": [1, 2, 3, 4, 5],
                    "hour": 23,
                    "minute": 0,
                    "action": "activate_scene",
                    "scene_id": "stealth"
                },
                {
                    "id": "valid_desk_cap",
                    "name": "Desk Cap 60",
                    "enabled": true,
                    "days_of_week": [],
                    "hour": 9,
                    "minute": 15,
                    "action": "desk_cap",
                    "scene_id": null,
                    "enabled_state": true,
                    "desk_cap_soc": 60
                }
            ],
            "rule_last_run_key": {
                "valid_desk_cap": "2026-12-20 09:15"
            }
        });
        std::fs::write(
            state_dir.join("scheduler.json"),
            serde_json::to_string_pretty(&legacy_json).unwrap(),
        )
        .unwrap();

        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let mgr = SchedulerManager::new(
            BinRunner::new(dir.path()),
            cfg,
            dir.path().to_path_buf(),
            LogRing::new(),
        );
        let loaded = mgr.get_config().await.unwrap();
        assert_eq!(loaded.last_run_at.as_deref(), Some("2026-12-20T04:00:00Z"));
        assert_eq!(loaded.rules.len(), 1);
        assert_eq!(loaded.rules[0].id, "valid_desk_cap");
        assert_eq!(loaded.rules[0].action, ScheduleRuleAction::DeskCap);
        assert_eq!(loaded.rules[0].desk_cap_soc, Some(60));
    }

    #[test]
    fn next_enabled_deadline_computes_exact_waits_and_parks_when_disabled() {
        // 2026-12-21 is Monday (weekday=1).
        let now = PrimitiveDateTime::new(
            time::Date::from_calendar_date(2026, time::Month::December, 21).unwrap(),
            Time::from_hms(3, 30, 15).unwrap(),
        )
        .assume_utc();
        let empty_runs = BTreeMap::new();

        // Nothing enabled -> None (park on Notify).
        assert_eq!(
            next_enabled_deadline(now, UtcOffset::UTC, None, None, &[], &empty_runs),
            None
        );

        // Nightly reboot at 04:00 -> 29m 45s from 03:30:15.
        assert_eq!(
            next_enabled_deadline(now, UtcOffset::UTC, Some((4, 0)), None, &[], &empty_runs),
            Some(Duration::from_secs(29 * 60 + 45))
        );

        // At 04:00:15 after already running today -> next day 04:00:00 (23h 59m 45s).
        let at_run = PrimitiveDateTime::new(
            time::Date::from_calendar_date(2026, time::Month::December, 21).unwrap(),
            Time::from_hms(4, 0, 15).unwrap(),
        )
        .assume_utc();
        assert_eq!(
            next_enabled_deadline(
                at_run,
                UtcOffset::UTC,
                Some((4, 0)),
                Some("2026-12-21"),
                &[],
                &empty_runs
            ),
            Some(Duration::from_secs(23 * 3600 + 59 * 60 + 45))
        );

        // Weekly rule on Wednesday (3) at 02:00 skips Tuesday; earlier Monday rule wins.
        let rules = vec![
            ScheduleRule {
                id: "wed_rule".into(),
                name: "Wednesday".into(),
                enabled: true,
                days_of_week: vec![3],
                hour: 2,
                minute: 0,
                action: ScheduleRuleAction::ToggleVpn,
                enabled_state: Some(true),
                desk_cap_soc: None,
                last_run_at: None,
            },
            ScheduleRule {
                id: "mon_rule".into(),
                name: "Monday".into(),
                enabled: true,
                days_of_week: vec![1],
                hour: 3,
                minute: 45,
                action: ScheduleRuleAction::ToggleAp,
                enabled_state: Some(false),
                desk_cap_soc: None,
                last_run_at: None,
            },
        ];
        assert_eq!(
            next_enabled_deadline(now, UtcOffset::UTC, Some((4, 0)), None, &rules, &empty_runs),
            Some(Duration::from_secs(14 * 60 + 45))
        );

        // Once mon_rule ran in its minute (03:45:10), next wake wraps 7 days (unless wed_rule is earlier).
        let at_mon = PrimitiveDateTime::new(
            time::Date::from_calendar_date(2026, time::Month::December, 21).unwrap(),
            Time::from_hms(3, 45, 10).unwrap(),
        )
        .assume_utc();
        let mut ran = BTreeMap::new();
        ran.insert("mon_rule".into(), "2026-12-21 03:45".into());
        // Only mon_rule enabled -> wraps to next Monday 03:45:00 (7d - 10s).
        assert_eq!(
            next_enabled_deadline(at_mon, UtcOffset::UTC, None, None, &rules[1..2], &ran),
            Some(Duration::from_secs(7 * 86_400 - 10))
        );
    }

    #[tokio::test]
    async fn timer_loop_parks_when_disabled_and_wakes_immediately_on_config_update() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let mgr = SchedulerManager::new(
            BinRunner::new(dir.path()),
            cfg,
            dir.path().to_path_buf(),
            LogRing::new(),
        );
        let fired = Arc::new(Mutex::new(Vec::<String>::new()));
        let fired_c = Arc::clone(&fired);
        mgr.set_rule_executor(Arc::new(move |rule| {
            let f = Arc::clone(&fired_c);
            Box::pin(async move {
                f.lock().await.push(rule.id);
            })
        }));

        let timer = {
            let m = mgr.clone();
            tokio::spawn(async move { m.timer_loop().await })
        };
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(fired.lock().await.is_empty());

        let now = OffsetDateTime::now_utc();
        let next_min = now + time::Duration::minutes(1);
        mgr.update_config(SchedulerUpdateRequest {
            nightly_reboot_enabled: false,
            nightly_reboot_time: "04:00".into(),
            timezone: Some("UTC".into()),
            rules: Some(vec![
                ScheduleRule {
                    id: "immediate_wake".into(),
                    name: "Immediate Wake".into(),
                    enabled: true,
                    days_of_week: vec![],
                    hour: now.hour(),
                    minute: now.minute(),
                    action: ScheduleRuleAction::ToggleAp,
                    enabled_state: Some(false),
                    desk_cap_soc: None,
                    last_run_at: None,
                },
                ScheduleRule {
                    id: "immediate_wake_rollover".into(),
                    name: "Immediate Wake Rollover".into(),
                    enabled: true,
                    days_of_week: vec![],
                    hour: next_min.hour(),
                    minute: next_min.minute(),
                    action: ScheduleRuleAction::ToggleAp,
                    enabled_state: Some(false),
                    desk_cap_soc: None,
                    last_run_at: None,
                },
            ]),
        })
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            while fired.lock().await.is_empty() {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("scheduler timer loop must wake immediately on config update");
        let ran = fired.lock().await.clone();
        assert!(
            ran.iter()
                .any(|id| id == "immediate_wake" || id == "immediate_wake_rollover"),
            "unexpected fired rules: {ran:?}"
        );
        timer.abort();
    }
}
