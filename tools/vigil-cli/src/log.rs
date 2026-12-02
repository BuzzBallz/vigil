//! Structured logs: one JSON object per line on stderr, with a UTC ISO 8601
//! timestamp, the level, the module and the message. Human output goes to
//! stdout. Nothing secret is ever passed here: no key, no keypair path, no
//! RPC URL.

use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::config::LogLevel;

static LEVEL: AtomicU8 = AtomicU8::new(1);

fn rank(level: LogLevel) -> u8 {
    match level {
        LogLevel::Debug => 0,
        LogLevel::Info => 1,
        LogLevel::Warn => 2,
        LogLevel::Error => 3,
    }
}

pub fn set_level(level: LogLevel) {
    LEVEL.store(rank(level), Ordering::Relaxed);
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` for milliseconds since the epoch.
pub fn iso8601_utc(millis: i64) -> String {
    let secs = millis.div_euclid(1_000);
    let ms = millis.rem_euclid(1_000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{ms:03}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

pub fn now_iso8601() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    iso8601_utc(millis)
}

fn emit(level: LogLevel, module: &str, msg: &str, fields: &[(&str, Value)]) {
    if rank(level) < LEVEL.load(Ordering::Relaxed) {
        return;
    }
    let mut line = Map::new();
    line.insert("ts".into(), Value::String(now_iso8601()));
    line.insert("level".into(), Value::String(level.as_str().into()));
    line.insert("module".into(), Value::String(module.into()));
    line.insert("msg".into(), Value::String(msg.into()));
    for (key, value) in fields {
        line.insert((*key).into(), value.clone());
    }
    let mut stderr = std::io::stderr().lock();
    // A log line that cannot be written must not stop the tool.
    let _ = writeln!(stderr, "{}", Value::Object(line));
}

pub fn debug(module: &str, msg: &str, fields: &[(&str, Value)]) {
    emit(LogLevel::Debug, module, msg, fields);
}
pub fn info(module: &str, msg: &str, fields: &[(&str, Value)]) {
    emit(LogLevel::Info, module, msg, fields);
}
pub fn warn(module: &str, msg: &str, fields: &[(&str, Value)]) {
    emit(LogLevel::Warn, module, msg, fields);
}
pub fn error(module: &str, msg: &str, fields: &[(&str, Value)]) {
    emit(LogLevel::Error, module, msg, fields);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_utc_iso8601() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00.000Z");
        // T0 of the desk: Wednesday 2 Dec 2026, 15:00 UTC.
        assert_eq!(iso8601_utc(1_796_223_600_123), "2026-12-02T15:00:00.123Z");
        assert_eq!(iso8601_utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }
}
