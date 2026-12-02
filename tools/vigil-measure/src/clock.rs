//! UTC timestamps without a date crate: the civil-date conversion of
//! H. Hinnant's `days_from_civil` / `civil_from_days`, proleptic Gregorian.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};

/// Milliseconds since the Unix epoch, now.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parts(unix_s: u64) -> (i64, u32, u32, u64, u64, u64) {
    let days = (unix_s / 86_400) as i64;
    let rem = unix_s % 86_400;
    let (y, mo, d) = civil_from_days(days);
    (y, mo, d, rem / 3_600, (rem % 3_600) / 60, rem % 60)
}

/// `2026-12-05T01:00:00Z`.
pub fn iso(unix_s: u64) -> String {
    let (y, mo, d, h, mi, s) = parts(unix_s);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `20261205T010000Z`, for file names.
pub fn compact(unix_s: u64) -> String {
    let (y, mo, d, h, mi, s) = parts(unix_s);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// Parse `YYYY-MM-DDTHH:MM:SSZ` (UTC only) into Unix seconds.
pub fn parse_iso(text: &str) -> Result<u64> {
    let b = text.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        bail!("expected a UTC time as YYYY-MM-DDTHH:MM:SSZ, got {text:?}");
    }
    let num = |range: std::ops::Range<usize>| -> Result<u32> {
        text[range.clone()]
            .parse::<u32>()
            .with_context(|| format!("bad number {:?} in {text:?}", &text[range]))
    };
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        bail!("out-of-range field in {text:?}");
    }
    let days = days_from_civil(i64::from(year), month, day);
    if civil_from_days(days) != (i64::from(year), month, day) {
        bail!("no such date: {text:?}");
    }
    let secs = days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second);
    u64::try_from(secs).context("a time before 1970")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_instants_round_trip() {
        // Fri 4 Dec 2026 20:00 ET (EST, UTC-5) is Sat 5 Dec 01:00 UTC.
        let t = parse_iso("2026-12-05T01:00:00Z").unwrap();
        assert_eq!(t, 1_796_432_400);
        assert_eq!(iso(t), "2026-12-05T01:00:00Z");
        assert_eq!(compact(t), "20261205T010000Z");
        // The night run's first pass, 2026-12-01T21:40:26Z.
        assert_eq!(iso(1_796_161_226), "2026-12-01T21:40:26Z");
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            parse_iso("2028-02-29T00:00:00Z").map(iso).unwrap(),
            "2028-02-29T00:00:00Z"
        );
    }

    #[test]
    fn malformed_times_are_refused() {
        for bad in [
            "2026-12-05 01:00:00Z",
            "2026-12-05T01:00:00",
            "2026-13-01T00:00:00Z",
            "2026-02-30T00:00:00Z",
            "2026-12-05T24:00:00Z",
        ] {
            assert!(parse_iso(bad).is_err(), "{bad}");
        }
    }
}
