//! The program's exit clock against the Python session logic the risk model
//! was calibrated with, and its own properties over 2026 and 2027.
//!
//! `tests/fixtures/sessions/python-session-vectors.csv` is exported by
//! `risk/scripts/export_session_vectors.py` from `vigil_risk.sessions` (and
//! pinned by `risk/tests/test_session_vectors.py`). Python labels an instant
//! with the **close-to-open interval** around it (`OPEN`, `OVERNIGHT`,
//! `WEEKEND`) and, separately, an extended-hours phase (`pre`, `regular`,
//! `post`, `closed`). The program labels it with the four sessions of its
//! exit clock (`OPEN`, `EXTENDED`, `NIGHT`, `WEEKEND`). The comparison maps one onto
//! the other and **classifies every disagreement**; a disagreement outside the
//! named classes fails the test. Nothing is aligned silently: the classes and
//! their counts are printed and pinned.

use std::path::PathBuf;

use vigil::sessions::{
    days_from_civil, session_at, session_state, to_local, Session, SessionError, EARLY_CLOSE,
    EXTENDED_END, EXTENDED_START, REGULAR_CLOSE, REGULAR_OPEN, SECONDS_PER_DAY,
};
use vigil_tests::calendar_data::nyse_calendar;

/// 2026-01-01T00:00Z and 2028-01-01T00:00Z.
fn start() -> i64 {
    days_from_civil(2026, 1, 1) * SECONDS_PER_DAY
}
fn end() -> i64 {
    days_from_civil(2028, 1, 1) * SECONDS_PER_DAY
}

struct Row {
    ts: i64,
    session: String,
    phase: String,
    pre_close: bool,
    kind: String,
}

fn rows() -> Vec<Row> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/sessions/python-session-vectors.csv");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("ts,session,phase,pre_close,kind"));
    lines
        .map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            assert_eq!(f.len(), 5, "{line}");
            Row {
                ts: f[0].parse().expect("ts"),
                session: f[1].to_string(),
                phase: f[2].to_string(),
                pre_close: f[3] == "1",
                kind: f[4].to_string(),
            }
        })
        .collect()
}

/// Why the two sides label an instant differently, when they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Disagreement {
    /// Python `WEEKEND` (the closed interval runs from the regular close), the
    /// program `EXTENDED`: post-market, 16:00 to 20:00, before a closed day.
    PostMarketBeforeClosure,
    /// Python `WEEKEND`, the program `NIGHT`: from 20:00 on the eve of the
    /// reopening day to 04:00 (the exit clock's `WEEKEND` ends Sunday 20:00).
    NightBeforeReopen,
    /// Python `WEEKEND`, the program `EXTENDED`: pre-market, 04:00 to 09:30,
    /// of the reopening day.
    PreMarketOfReopen,
}

/// Compare one row; `Ok(None)` when both sides agree, `Ok(Some(class))` for
/// a classified disagreement, `Err` for anything else.
fn compare(
    row: &Row,
    rust: Session,
    rust_pre: bool,
    rust_next: Session,
) -> Result<Option<Disagreement>, String> {
    let (_, sod) = to_local(row.ts).map_err(|e| format!("{e:?}"))?;
    let detail = || {
        format!(
            "ts {} ({} {} pre_close {}) vs program {rust:?} pre {rust_pre} next {rust_next:?}, local second {sod}",
            row.ts, row.session, row.phase, row.pre_close
        )
    };
    match (row.session.as_str(), rust) {
        ("OPEN", Session::Open) => {
            // Python's PRE_CLOSE (last 15 minutes of OPEN) is the program's
            // PRE before a boundary out of OPEN.
            if row.pre_close != rust_pre || (rust_pre && rust_next == Session::Open) {
                return Err(format!("PRE differs: {}", detail()));
            }
            Ok(None)
        }
        ("OVERNIGHT", Session::Extended) if row.phase == "pre" || row.phase == "post" => Ok(None),
        ("OVERNIGHT", Session::Night) if row.phase == "closed" => Ok(None),
        ("WEEKEND", Session::Weekend) => Ok(None),
        ("WEEKEND", Session::Extended)
            if row.phase == "post" && (REGULAR_CLOSE..EXTENDED_END).contains(&sod) =>
        {
            Ok(Some(Disagreement::PostMarketBeforeClosure))
        }
        ("WEEKEND", Session::Night)
            if row.phase == "closed" && !(EXTENDED_START..EXTENDED_END).contains(&sod) =>
        {
            Ok(Some(Disagreement::NightBeforeReopen))
        }
        ("WEEKEND", Session::Extended)
            if row.phase == "pre" && (EXTENDED_START..REGULAR_OPEN).contains(&sod) =>
        {
            Ok(Some(Disagreement::PreMarketOfReopen))
        }
        _ => Err(format!("unclassified: {}", detail())),
    }
}

#[test]
fn every_python_vector_is_recomputed_and_every_disagreement_is_classified() {
    let calendar = nyse_calendar();
    let view = calendar.view();
    let rows = rows();
    assert!(rows.len() > 15_000, "{} rows", rows.len());

    let mut agree = 0usize;
    let mut classes: std::collections::BTreeMap<Disagreement, (usize, i64, i64)> =
        Default::default();
    let mut unexplained = Vec::new();
    let mut by_kind: std::collections::BTreeMap<String, usize> = Default::default();
    for row in &rows {
        assert!(
            (start()..end()).contains(&row.ts),
            "ts {} outside 2026-2027",
            row.ts
        );
        *by_kind.entry(row.kind.clone()).or_default() += 1;
        let state = session_state(&view, row.ts)
            .unwrap_or_else(|error| panic!("no session at {} ({error:?})", row.ts));
        match compare(row, state.session, state.pre, state.next_session) {
            Ok(None) => agree += 1,
            Ok(Some(class)) => {
                let entry = classes.entry(class).or_insert((0, row.ts, row.ts));
                entry.0 += 1;
                entry.1 = entry.1.min(row.ts);
                entry.2 = entry.2.max(row.ts);
            }
            Err(message) => unexplained.push(message),
        }
    }
    println!("SESSIONS | {} vectors | by kind {by_kind:?}", rows.len());
    println!("SESSIONS | agree {agree}");
    for (class, (count, first, last)) in &classes {
        println!("SESSIONS | {class:?} | {count} | first ts {first} | last ts {last}");
    }
    for message in unexplained.iter().take(20) {
        println!("SESSIONS | UNEXPLAINED | {message}");
    }
    assert!(
        unexplained.is_empty(),
        "{} disagreements outside the named classes",
        unexplained.len()
    );
    // The classified disagreements are part of the record: pinned, so that a
    // change on either side shows up here.
    let counts: Vec<(Disagreement, usize)> = classes.iter().map(|(c, v)| (*c, v.0)).collect();
    assert_eq!(
        counts,
        vec![
            (Disagreement::PostMarketBeforeClosure, PINNED_POST_MARKET),
            (Disagreement::NightBeforeReopen, PINNED_NIGHT),
            (Disagreement::PreMarketOfReopen, PINNED_PRE_MARKET),
        ]
    );
    assert_eq!(
        agree + PINNED_POST_MARKET + PINNED_NIGHT + PINNED_PRE_MARKET,
        rows.len()
    );
}

const PINNED_POST_MARKET: usize = 494;
const PINNED_NIGHT: usize = 656;
const PINNED_PRE_MARKET: usize = 412;

/// Every boundary from 2026-01-01T00:00Z to the last one the calendar can
/// place (Friday 2027-12-31 20:00 ET), with the session before it.
fn boundary_walk() -> Vec<(i64, Session)> {
    let calendar = nyse_calendar();
    let view = calendar.view();
    let mut out = Vec::new();
    let mut ts = start();
    loop {
        match session_state(&view, ts) {
            Ok(state) => {
                assert!(state.next_boundary > ts, "boundaries move forward");
                assert_ne!(state.next_session, state.session);
                // The session holds until the boundary and changes exactly there.
                assert_eq!(
                    session_at(&view, state.next_boundary - 1),
                    Ok(state.session)
                );
                assert_eq!(
                    session_at(&view, state.next_boundary),
                    Ok(state.next_session)
                );
                let (_, sod) = to_local(state.next_boundary).expect("local");
                assert!(
                    [
                        EXTENDED_START,
                        REGULAR_OPEN,
                        EARLY_CLOSE,
                        REGULAR_CLOSE,
                        EXTENDED_END
                    ]
                    .contains(&sod),
                    "boundary at local second {sod}"
                );
                out.push((state.next_boundary, state.next_session));
                ts = state.next_boundary;
            }
            Err(error) => {
                assert_eq!(error, SessionError::CalendarNotCovered);
                // Only the weekend that starts at the very end of the coverage.
                assert_eq!(session_at(&view, ts), Ok(Session::Weekend));
                assert!(ts >= end() - SECONDS_PER_DAY, "ran out at {ts}");
                break;
            }
        }
    }
    out
}

#[test]
fn sessions_partition_2026_and_2027_and_boundaries_are_monotonic() {
    let calendar = nyse_calendar();
    let view = calendar.view();
    let walk = boundary_walk();
    assert!(
        walk.windows(2).all(|w| w[0].0 < w[1].0),
        "strictly increasing"
    );
    assert!(
        walk.windows(2).all(|w| w[0].1 != w[1].1),
        "every boundary changes the session"
    );
    let first_session = session_at(&view, start()).expect("start");
    // Each instant lies in exactly one segment [b_i, b_{i+1}), whose session it has.
    let session_of = |ts: i64| -> Session {
        match walk.partition_point(|(b, _)| *b <= ts) {
            0 => first_session,
            i => walk[i - 1].1,
        }
    };
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let last = walk.last().expect("boundaries").0;
    let mut counts = [0usize; 4];
    for _ in 0..200_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let ts = start() + (state % (last - start()) as u64) as i64;
        let session = session_at(&view, ts).expect("never fails inside 2026-2027");
        assert_eq!(session, session_of(ts), "ts {ts}");
        let state_at = session_state(&view, ts).expect("state");
        assert_eq!(state_at.pre, state_at.next_boundary - ts <= 900);
        counts[session as usize] += 1;
    }
    println!(
        "PROPERTY | {} boundaries 2026-01-01 to 2027-12-31 20:00 ET | samples per session (O, E, N, W) {counts:?}",
        walk.len()
    );
    assert!(counts.iter().all(|&c| c > 0));
    // Every instant of the two years in UTC has a session (the walk ends
    // after the last one, 2027-12-31 20:00 ET = 2028-01-01 01:00Z).
    assert!(last >= end());
}

#[test]
fn a_calendar_that_has_run_out_never_answers_open() {
    let calendar = nyse_calendar();
    let view = calendar.view();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    // Midnight ET (EST, UTC-5) at both ends of the coverage, 2025-12-01 to 2027-12-31.
    let after = days_from_civil(2028, 1, 1) * SECONDS_PER_DAY + 5 * 3_600;
    let before = days_from_civil(2025, 12, 1) * SECONDS_PER_DAY + 5 * 3_600;
    let mut errors = 0;
    for i in 0..20_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let offset = (state % (400 * SECONDS_PER_DAY as u64)) as i64;
        let ts = if i % 2 == 0 {
            after + offset
        } else {
            before - 1 - offset
        };
        match session_at(&view, ts) {
            Err(SessionError::CalendarNotCovered) => errors += 1,
            Ok(session @ (Session::Weekend | Session::Night)) => {
                // Only a Saturday or Sunday is known without the calendar: before
                // 20:00 it is WEEKEND; after, it depends on the next day, which
                // is known only if it is also a weekend day or inside the coverage
                // (Sunday 2025-11-30 evening -> NIGHT, Monday 2025-12-01 is covered).
                let (day, _) = to_local(ts).expect("local");
                assert!(vigil::sessions::is_weekend(day), "ts {ts}: {session:?}");
            }
            other => panic!("ts {ts}: {other:?} outside the coverage"),
        }
        assert!(
            session_state(&view, ts).is_err() || ts < after,
            "no state after the coverage"
        );
    }
    assert!(errors > 10_000);
    // 2027-12-31 is a full trading day (New Year 2028 is not observed); Monday 2028-01-03 is unknown.
    let friday_afternoon = days_from_civil(2027, 12, 31) * SECONDS_PER_DAY + 20 * 3_600; // 15:00 ET
    assert_eq!(session_at(&view, friday_afternoon), Ok(Session::Open));
    assert_eq!(
        session_at(
            &view,
            days_from_civil(2028, 1, 3) * SECONDS_PER_DAY + 15 * 3_600
        ),
        Err(SessionError::CalendarNotCovered)
    );
}
