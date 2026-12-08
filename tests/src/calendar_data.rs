//! The NYSE calendar the tests load into the program's `Calendar` account.
//!
//! Coverage 2025-12-01 to 2027-12-31, from two committed files:
//! - `tests/fixtures/calendar/nyse-2026-12_2027-12.json`: the dates of
//!   `spec/calendar-2026-2027.json` (NYSE and Nasdaq pages read on 2026-12-01),
//!   for 2026-12-01 onward;
//! - `tests/fixtures/sessions/python-calendar.json`: the dates
//!   `vigil_risk.sessions` computes (exported by
//!   `risk/scripts/export_session_vectors.py`), for the days before.
//!
//! [`nyse_calendar`] checks that the two agree wherever both speak.

use std::path::PathBuf;

use vigil::sessions::{days_from_civil, CalendarView};

use crate::client::CalendarArgs;

/// Day number (days since 1970-01-01) of an ISO date `YYYY-MM-DD`.
pub fn day_number(iso: &str) -> u32 {
    let parts: Vec<&str> = iso.split('-').collect();
    assert_eq!(parts.len(), 3, "not an ISO date: {iso}");
    let y: i64 = parts[0].parse().expect("year");
    let m: u32 = parts[1].parse().expect("month");
    let d: u32 = parts[2].parse().expect("day");
    u32::try_from(days_from_civil(y, m, d)).expect("after 1970")
}

fn fixture(path: &str) -> serde_json::Value {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(path);
    let text = std::fs::read_to_string(&full)
        .unwrap_or_else(|error| panic!("read {}: {error}", full.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", full.display()))
}

fn days(value: &serde_json::Value, key: &str) -> Vec<u32> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} should be an array"))
        .iter()
        .map(|d| day_number(d.as_str().expect("ISO date string")))
        .collect()
}

/// NYSE closures and early closes, 2025-12-01 to 2027-12-31.
pub fn nyse_calendar() -> CalendarArgs {
    let spec = fixture("calendar/nyse-2026-12_2027-12.json");
    let python = fixture("sessions/python-calendar.json");
    let spec_first = day_number(spec["first_day"].as_str().expect("first_day"));
    let spec_last = day_number(spec["last_day"].as_str().expect("last_day"));
    let py_first = day_number(python["first_day"].as_str().expect("first_day"));
    let py_last = day_number(python["last_day"].as_str().expect("last_day"));
    assert!(py_first < spec_first && py_last >= spec_last);

    let (spec_closures, spec_early) = (days(&spec, "full_closures"), days(&spec, "early_closes"));
    let (py_closures, py_early) = (days(&python, "closures"), days(&python, "early_closes"));
    // The two sources agree on the window of `spec` (the fixture calendar).
    let window = |list: &[u32]| -> Vec<u32> {
        list.iter()
            .copied()
            .filter(|d| (spec_first..=spec_last).contains(d))
            .collect()
    };
    assert_eq!(
        window(&py_closures),
        spec_closures,
        "Python and NYSE closures differ"
    );
    assert_eq!(
        window(&py_early),
        spec_early,
        "Python and NYSE early closes differ"
    );

    let before =
        |list: &[u32]| -> Vec<u32> { list.iter().copied().filter(|d| *d < spec_first).collect() };
    let mut closures = before(&py_closures);
    closures.extend(spec_closures);
    let mut early_closes = before(&py_early);
    early_closes.extend(spec_early);
    CalendarArgs {
        first_day: py_first,
        last_day: spec_last,
        closures,
        early_closes,
    }
}

impl CalendarArgs {
    pub fn view(&self) -> CalendarView<'_> {
        CalendarView {
            first_day: self.first_day,
            last_day: self.last_day,
            closures: &self.closures,
            early_closes: &self.early_closes,
        }
    }
}
