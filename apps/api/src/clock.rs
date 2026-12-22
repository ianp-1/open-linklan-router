use std::time::Duration;

use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

pub fn boottime_duration() -> Duration {
    #[cfg(target_os = "linux")]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid stack-allocated timespec passed to clock_gettime.
        let rc = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
        if rc == 0 && ts.tv_sec >= 0 && ts.tv_nsec >= 0 {
            return Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32);
        }
    }
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

pub fn boottime_secs() -> u64 {
    boottime_duration().as_secs()
}

pub fn boottime_millis() -> u128 {
    boottime_duration().as_millis()
}

pub fn format_rfc3339_millis(dt: OffsetDateTime) -> String {
    let ms = dt.millisecond();
    let truncated = dt.replace_millisecond(ms).unwrap_or(dt);
    let s = truncated
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00.000Z".to_string());
    ensure_fractional_z(&s)
}

pub fn now_rfc3339() -> String {
    format_rfc3339_millis(OffsetDateTime::now_utc())
}

pub fn now_unix_secs() -> u64 {
    OffsetDateTime::now_utc().unix_timestamp().max(0) as u64
}

pub fn secs_from_now_rfc3339(secs: u64) -> String {
    let dt = OffsetDateTime::now_utc() + time::Duration::seconds(secs as i64);
    format_rfc3339_millis(dt)
}

fn ensure_fractional_z(raw: &str) -> String {
    if let Some(stem) = raw.strip_suffix('Z') {
        if stem.contains('.') {
            return raw.to_string();
        }
        return format!("{stem}.000Z");
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boottime_and_rfc3339_format_valid() {
        let _ = boottime_secs();
        let ts = now_rfc3339();
        assert!(ts.ends_with('Z'));
        assert!(ts.contains('.'));
    }
}
