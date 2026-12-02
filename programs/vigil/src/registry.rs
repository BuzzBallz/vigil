//! Pure rules of the registry: weight-table invariants, the bracketed credit
//! function the health engine calls, event windows, calendar validation.
//!
//! Nothing here touches an account; the instructions call these functions
//! on the data they are about to write, and valuation (`crate::valuation`)
//! calls [`credit_for_rows`] / [`hedged_weight_for_rows`] on data it has read.
//!
//! ## Bracketed size tiers (spec 4.4, decision of 2 Dec)
//!
//! Each slice of a position's unhedged value takes the weight of its own
//! tier, as in a tax schedule: `[0, t0)` at tier 0, `[t0, t1)` at tier 1,
//! the rest at tier 2. The credit of a row is
//! `floor((w0 * s0 + w1 * s1 + w2 * s2) / 10_000)` in micro-USD, one floor
//! for the whole sum, so a rounding never raises it; it is non-decreasing in
//! the value, never above it, and one more micro-USD of value adds at most
//! one micro-USD of credit. Across a [`RowSet`] the credit is the minimum
//! over the rows, which keeps all three properties.
//!
//! ## The two-clock seam
//!
//! The applicable rows form a [`RowSet`]. [`exit_clock_rows`] fills it from
//! the exit clock alone: the current session's row, the next session's row
//! inside the `PRE` window, and `EVENT` while an event window is open.
//! `valuation::combine_clocks` adds Phoenix's price regime (spec 4.5).

use crate::constants::{BPS, MAX_CALENDAR_CLOSURES, MAX_CALENDAR_EARLY_CLOSES, MAX_EVENT_WINDOWS};
use crate::error::VigilError;
use crate::sessions::{is_weekend, CalendarView, Session, SessionState};
use crate::state::{Asset, Calendar, TimeWindow, WeightPair, WeightRow, WeightTable};

/// Row of the weight table, in storage order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Open = 0,
    Extended = 1,
    Night = 2,
    Weekend = 3,
    Event = 4,
}

impl Row {
    pub const ALL: [Row; 5] = [
        Row::Open,
        Row::Extended,
        Row::Night,
        Row::Weekend,
        Row::Event,
    ];

    pub fn of_session(session: Session) -> Self {
        match session {
            Session::Open => Row::Open,
            Session::Extended => Row::Extended,
            Session::Night => Row::Night,
            Session::Weekend => Row::Weekend,
        }
    }
}

/// Initial (borrow, withdraw) or maintenance (liquidation) weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Initial,
    Maintenance,
}

impl WeightPair {
    pub fn get(&self, level: Level) -> u16 {
        match level {
            Level::Initial => self.initial,
            Level::Maintenance => self.maintenance,
        }
    }
}

/// A set of rows; the applicable weight is the lowest among them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowSet(u8);

impl RowSet {
    pub fn single(row: Row) -> Self {
        Self(1 << row as u8)
    }

    #[must_use]
    pub fn with(self, row: Row) -> Self {
        Self(self.0 | 1 << row as u8)
    }

    #[must_use]
    pub fn union(self, other: RowSet) -> Self {
        Self(self.0 | other.0)
    }

    pub fn contains(&self, row: Row) -> bool {
        self.0 & (1 << row as u8) != 0
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }
}

/// Rows that apply from the exit clock and the asset's event overlay.
pub fn exit_clock_rows(state: &SessionState, event_active: bool) -> RowSet {
    let mut rows = RowSet::single(Row::of_session(state.session));
    if state.pre {
        rows = rows.with(Row::of_session(state.next_session));
    }
    if event_active {
        rows = rows.with(Row::Event);
    }
    rows
}

/// Credit in micro-USD of `value_usd` (micro-USD) under one row, bracketed
/// by size tier (see the module doc). A weight above 10,000 bps is read as
/// 10,000 and a second threshold below the first as equal to it, so even a
/// table that skipped validation never yields credit above the value.
pub fn bracket_credit(table: &WeightTable, row: &WeightRow, value_usd: u64, level: Level) -> u64 {
    let t0 = table.size_thresholds_usd[0];
    let t1 = table.size_thresholds_usd[1].max(t0);
    let slices = [
        value_usd.min(t0),
        value_usd.min(t1).saturating_sub(t0),
        value_usd.saturating_sub(t1),
    ];
    let mut weighted: u128 = 0;
    for (slice, pair) in slices.iter().zip(row.tiers.iter()) {
        let w = u128::from(pair.get(level).min(BPS));
        // slice < 2^64, w <= 10^4 < 2^14: each product < 2^78, the sum of three < 2^80.
        weighted += u128::from(*slice) * w;
    }
    // weighted <= value * 10_000, so the quotient fits in a u64.
    u64::try_from(weighted / u128::from(BPS)).unwrap_or(value_usd)
}

/// Bracketed credit in micro-USD: the minimum of [`bracket_credit`] over
/// `rows`. An empty set gives 0 (no credit).
pub fn credit_for_rows(table: &WeightTable, rows: RowSet, value_usd: u64, level: Level) -> u64 {
    let mut out: Option<u64> = None;
    for row in Row::ALL {
        if rows.contains(row) {
            let c = bracket_credit(table, &table.rows[row as usize], value_usd, level);
            out = Some(out.map_or(c, |current| current.min(c)));
        }
    }
    out.unwrap_or(0)
}

/// `w_hedged` in bps: the lowest over `rows`. An empty set gives 0.
pub fn hedged_weight_for_rows(table: &WeightTable, rows: RowSet, level: Level) -> u16 {
    lowest(table, rows, |row| row.hedged.get(level))
}

fn lowest(
    table: &WeightTable,
    rows: RowSet,
    pick: impl Fn(&crate::state::WeightRow) -> u16,
) -> u16 {
    let mut out: Option<u16> = None;
    for row in Row::ALL {
        if rows.contains(row) {
            let w = pick(&table.rows[row as usize]);
            out = Some(out.map_or(w, |current| current.min(w)));
        }
    }
    out.unwrap_or(0)
}

impl Asset {
    /// True while one of the asset's event windows contains `ts`.
    pub fn event_active(&self, ts: i64) -> bool {
        self.event_windows
            .iter()
            .take(usize::from(self.event_window_count))
            .any(|window| window.contains(ts))
    }

    /// True while the admin-set corporate-action window contains `ts`
    /// (announced actions; the detected window is `corporate_action_until`).
    pub fn corporate_action_active(&self, ts: i64) -> bool {
        self.corporate_action.contains(ts)
    }

    /// Bracketed credit of this asset's unhedged value under the exit clock
    /// alone: `(asset, session state, value in micro-USD, level) -> micro-USD`,
    /// with `EVENT` and `PRE` applied. Valuation adds Phoenix's clock
    /// (`valuation::value_position`).
    pub fn credit(&self, state: &SessionState, value_usd: u64, level: Level) -> u64 {
        let rows = exit_clock_rows(state, self.event_active(state.ts));
        credit_for_rows(&self.weights, rows, value_usd, level)
    }

    /// `w_hedged` under the same rows as [`Asset::credit`].
    pub fn hedged_weight_bps(&self, state: &SessionState, level: Level) -> u16 {
        let rows = exit_clock_rows(state, self.event_active(state.ts));
        hedged_weight_for_rows(&self.weights, rows, level)
    }
}

/// Invariants of a weight table, checked before it is written:
/// - every weight is at most 10,000 bps;
/// - initial <= maintenance in every cell, hedged cells included;
/// - weights do not increase with the size tier;
/// - `w_hedged` >= the unhedged weight of the same row and level (tier 0,
///   hence every tier);
/// - thresholds are above zero and strictly increasing.
pub fn validate_weight_table(table: &WeightTable) -> Result<(), VigilError> {
    let [t0, t1] = table.size_thresholds_usd;
    if t0 == 0 || t0 >= t1 {
        return Err(VigilError::InvalidSizeThresholds);
    }
    for row in &table.rows {
        for pair in row.tiers.iter().chain(core::iter::once(&row.hedged)) {
            if pair.initial > BPS || pair.maintenance > BPS {
                return Err(VigilError::WeightAboveOne);
            }
            if pair.initial > pair.maintenance {
                return Err(VigilError::InitialAboveMaintenance);
            }
        }
        for pair in row.tiers.windows(2) {
            if pair[1].initial > pair[0].initial || pair[1].maintenance > pair[0].maintenance {
                return Err(VigilError::WeightIncreasesWithSize);
            }
        }
        if row.hedged.initial < row.tiers[0].initial
            || row.hedged.maintenance < row.tiers[0].maintenance
        {
            return Err(VigilError::HedgedBelowUnhedged);
        }
    }
    Ok(())
}

/// Event windows as written by the admin: at most 8, each `start < end`,
/// starts strictly increasing.
pub fn validate_event_windows(windows: &[TimeWindow]) -> Result<(), VigilError> {
    if windows.len() > MAX_EVENT_WINDOWS {
        return Err(VigilError::TooManyEventWindows);
    }
    for window in windows {
        if window.start >= window.end {
            return Err(VigilError::InvalidTimeWindow);
        }
    }
    if windows
        .windows(2)
        .any(|pair| pair[0].start >= pair[1].start)
    {
        return Err(VigilError::EventWindowsNotSorted);
    }
    Ok(())
}

/// Keep the windows that have not ended at `now`, in order. Returns how many were removed.
pub fn prune_expired(windows: &mut [TimeWindow], count: &mut u8, now: i64) -> u8 {
    let live = usize::from(*count).min(windows.len());
    let mut kept = 0usize;
    for i in 0..live {
        if windows[i].end > now {
            windows[kept] = windows[i];
            kept += 1;
        }
    }
    for window in windows.iter_mut().skip(kept) {
        *window = TimeWindow::default();
    }
    let removed = live - kept;
    // `kept <= live <= MAX_EVENT_WINDOWS`, so both fit in a u8.
    *count = u8::try_from(kept).unwrap_or(u8::MAX);
    u8::try_from(removed).unwrap_or(u8::MAX)
}

/// A corporate-action window: `start < end`, or `{0, 0}` to clear it.
pub fn validate_corporate_action(window: &TimeWindow) -> Result<(), VigilError> {
    if *window == TimeWindow::default() || window.start < window.end {
        Ok(())
    } else {
        Err(VigilError::InvalidTimeWindow)
    }
}

fn validate_day_list(list: &[u32], first_day: u32, last_day: u32) -> Result<(), VigilError> {
    if list.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(VigilError::CalendarDatesNotSorted);
    }
    for &day in list {
        if is_weekend(i64::from(day)) {
            return Err(VigilError::CalendarWeekendDate);
        }
        if day < first_day || day > last_day {
            return Err(VigilError::CalendarDateOutsideCoverage);
        }
    }
    Ok(())
}

/// A whole calendar: `first_day <= last_day`; each list sorted, unique,
/// weekdays only, inside the coverage, within capacity; no date in both lists.
pub fn validate_calendar(
    first_day: u32,
    last_day: u32,
    closures: &[u32],
    early_closes: &[u32],
) -> Result<(), VigilError> {
    if first_day > last_day {
        return Err(VigilError::InvalidCalendarCoverage);
    }
    if closures.len() > MAX_CALENDAR_CLOSURES || early_closes.len() > MAX_CALENDAR_EARLY_CLOSES {
        return Err(VigilError::CalendarCapacityExceeded);
    }
    validate_day_list(closures, first_day, last_day)?;
    validate_day_list(early_closes, first_day, last_day)?;
    if closures
        .iter()
        .any(|day| early_closes.binary_search(day).is_ok())
    {
        return Err(VigilError::CalendarDateInBothLists);
    }
    Ok(())
}

impl Calendar {
    pub fn closures(&self) -> &[u32] {
        let n = usize::from(self.closure_count).min(self.closures.len());
        &self.closures[..n]
    }

    pub fn early_closes(&self) -> &[u32] {
        let n = usize::from(self.early_close_count).min(self.early_closes.len());
        &self.early_closes[..n]
    }

    /// The view the exit clock reads.
    pub fn view(&self) -> CalendarView<'_> {
        CalendarView {
            first_day: self.first_day,
            last_day: self.last_day,
            closures: self.closures(),
            early_closes: self.early_closes(),
        }
    }

    /// Overwrite the dates. The caller has validated them.
    pub fn write_dates(
        &mut self,
        first_day: u32,
        last_day: u32,
        closures: &[u32],
        early_closes: &[u32],
    ) -> Result<(), VigilError> {
        validate_calendar(first_day, last_day, closures, early_closes)?;
        self.first_day = first_day;
        self.last_day = last_day;
        self.closures = [0; MAX_CALENDAR_CLOSURES];
        self.early_closes = [0; MAX_CALENDAR_EARLY_CLOSES];
        self.closures[..closures.len()].copy_from_slice(closures);
        self.early_closes[..early_closes.len()].copy_from_slice(early_closes);
        self.closure_count =
            u8::try_from(closures.len()).map_err(|_| VigilError::CalendarCapacityExceeded)?;
        self.early_close_count =
            u8::try_from(early_closes.len()).map_err(|_| VigilError::CalendarCapacityExceeded)?;
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or(VigilError::MathOverflow)?;
        Ok(())
    }

    /// Extend the coverage to `new_last_day` and add dates after the old
    /// coverage. Dates already covered can only change through a replace.
    pub fn append_dates(
        &mut self,
        new_last_day: u32,
        closures: &[u32],
        early_closes: &[u32],
    ) -> Result<(), VigilError> {
        if new_last_day < self.last_day {
            return Err(VigilError::InvalidCalendarCoverage);
        }
        let after_old = |list: &[u32]| list.iter().all(|&day| day > self.last_day);
        if !after_old(closures) || !after_old(early_closes) {
            return Err(VigilError::CalendarDateOutsideCoverage);
        }
        let merge = |old: &[u32], new: &[u32]| -> Result<([u32; 64], usize), VigilError> {
            let mut out = [0u32; 64];
            let total = old.len() + new.len();
            if total > out.len() {
                return Err(VigilError::CalendarCapacityExceeded);
            }
            out[..old.len()].copy_from_slice(old);
            out[old.len()..total].copy_from_slice(new);
            Ok((out, total))
        };
        let (closures_all, nc) = merge(self.closures(), closures)?;
        let (early_all, ne) = merge(self.early_closes(), early_closes)?;
        let first_day = self.first_day;
        self.write_dates(
            first_day,
            new_last_day,
            &closures_all[..nc],
            &early_all[..ne],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::days_from_civil;

    fn pair(initial: u16, maintenance: u16) -> WeightPair {
        WeightPair {
            initial,
            maintenance,
        }
    }

    /// A valid table: row r tier t = (8000 - 1000 r - 500 t, +500), hedged (9500, 9800).
    fn table() -> WeightTable {
        let mut rows = [WeightRow::default(); 5];
        for (r, row) in rows.iter_mut().enumerate() {
            for (t, cell) in row.tiers.iter_mut().enumerate() {
                let initial = 8000 - 1000 * r as u16 - 500 * t as u16;
                *cell = pair(initial, initial + 500);
            }
            row.hedged = pair(9500, 9800);
        }
        WeightTable {
            size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
            rows,
        }
    }

    fn state(session: Session, next: Session, pre: bool) -> SessionState {
        SessionState {
            ts: 1_000,
            session,
            next_boundary: 2_000,
            next_session: next,
            pre,
        }
    }

    #[test]
    fn a_valid_table_passes_and_each_invariant_is_enforced() {
        assert_eq!(validate_weight_table(&table()), Ok(()));
        assert_eq!(
            validate_weight_table(&WeightTable {
                size_thresholds_usd: [1, 2],
                ..Default::default()
            }),
            Ok(()),
            "all-zero weights are valid (no credit)"
        );

        let mut t = table();
        t.rows[2].hedged = pair(9500, 10_001);
        assert_eq!(validate_weight_table(&t), Err(VigilError::WeightAboveOne));

        let mut t = table();
        t.rows[1].tiers[2] = pair(6001, 6000);
        assert_eq!(
            validate_weight_table(&t),
            Err(VigilError::InitialAboveMaintenance)
        );
        let mut t = table();
        t.rows[1].hedged = pair(9900, 9800);
        assert_eq!(
            validate_weight_table(&t),
            Err(VigilError::InitialAboveMaintenance)
        );

        let mut t = table();
        t.rows[3].tiers[2] = pair(5001, 5600); // tier 1 is (4500, 5000)
        assert_eq!(
            validate_weight_table(&t),
            Err(VigilError::WeightIncreasesWithSize)
        );
        let mut t = table();
        t.rows[0].tiers[1].maintenance = 8_600; // tier 0 maintenance is 8500
        assert_eq!(
            validate_weight_table(&t),
            Err(VigilError::WeightIncreasesWithSize)
        );

        let mut t = table();
        t.rows[0].hedged = pair(7999, 9000); // tier 0 initial is 8000
        assert_eq!(
            validate_weight_table(&t),
            Err(VigilError::HedgedBelowUnhedged)
        );

        for thresholds in [[0, 5], [5, 5], [6, 5]] {
            let mut t = table();
            t.size_thresholds_usd = thresholds;
            assert_eq!(
                validate_weight_table(&t),
                Err(VigilError::InvalidSizeThresholds)
            );
        }
    }

    /// Credit of 10,000 micro-USD, inside tier 0 of `table()`: numerically
    /// the tier-0 weight in bps. The single-weight lookup these tests were
    /// written against was replaced by the bracketed credit (2 Dec); the
    /// expected numbers are unchanged.
    const UNIT: u64 = 10_000;

    #[test]
    fn brackets_apply_each_tier_to_its_own_slice() {
        let t = table();
        let rows = RowSet::single(Row::Open);
        let c = |v: u64, level| credit_for_rows(&t, rows, v, level);
        // Tier 0 only: 80%.
        assert_eq!(c(0, Level::Initial), 0);
        assert_eq!(c(UNIT, Level::Initial), 8000);
        assert_eq!(c(99_999_999_999, Level::Initial), 79_999_999_999);
        // $100,000 exactly: all of it in tier 0 (the old lookup gave 75% here).
        assert_eq!(c(100_000_000_000, Level::Initial), 80_000_000_000);
        // $100,000 + 1: the extra micro-USD at 75% rounds the sum down.
        assert_eq!(c(100_000_000_001, Level::Initial), 80_000_000_000);
        // $1M: 80% of the first $100k + 75% of the next $900k.
        assert_eq!(
            c(1_000_000_000_000, Level::Initial),
            80_000_000_000 + 675_000_000_000
        );
        // $2M: + 70% of the last $1M; maintenance is 500 bps higher per tier.
        assert_eq!(
            c(2_000_000_000_000, Level::Initial),
            80_000_000_000 + 675_000_000_000 + 700_000_000_000
        );
        assert_eq!(
            c(2_000_000_000_000, Level::Maintenance),
            85_000_000_000 + 720_000_000_000 + 750_000_000_000
        );
        // No overflow at the top of the range, and never above the value.
        assert!(c(u64::MAX, Level::Maintenance) < u64::MAX / 10_000 * 8_500 + 1);
        assert_eq!(
            credit_for_rows(&t, RowSet::default(), UNIT, Level::Initial),
            0
        );
    }

    /// Deterministic xorshift for the property tests.
    fn rng(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// A random table that passes `validate_weight_table`.
    fn random_table(state: &mut u64) -> WeightTable {
        let mut t = WeightTable {
            size_thresholds_usd: [0, 0],
            ..Default::default()
        };
        let t0 = 1 + rng(state) % 1_000_000_000_000;
        t.size_thresholds_usd = [t0, t0 + 1 + rng(state) % 10_000_000_000_000];
        for row in t.rows.iter_mut() {
            let mut prev_i = (rng(state) % 10_001) as u16;
            let mut prev_m = prev_i + (rng(state) % u64::from(BPS - prev_i + 1)) as u16;
            for cell in row.tiers.iter_mut() {
                *cell = pair(prev_i, prev_m);
                let i = (rng(state) % (u64::from(prev_i) + 1)) as u16;
                let m = i.max((rng(state) % (u64::from(prev_m) + 1)) as u16);
                prev_i = i;
                prev_m = m.max(i);
            }
            row.hedged = pair(BPS, BPS);
        }
        assert_eq!(validate_weight_table(&t), Ok(()));
        t
    }

    fn random_rows(state: &mut u64) -> RowSet {
        let mut rows = RowSet::default();
        for row in Row::ALL {
            if rng(state).is_multiple_of(2) {
                rows = rows.with(row);
            }
        }
        if rows.is_empty() {
            rows = RowSet::single(Row::Weekend);
        }
        rows
    }

    #[test]
    fn credit_properties_hold_on_random_tables() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..3_000 {
            let t = random_table(&mut state);
            let rows = random_rows(&mut state);
            let level = if rng(&mut state).is_multiple_of(2) {
                Level::Initial
            } else {
                Level::Maintenance
            };
            // Values around the thresholds and at random.
            let [t0, t1] = t.size_thresholds_usd;
            let mut values = vec![0, 1, t0 - 1, t0, t0 + 1, t1 - 1, t1, t1 + 1, u64::MAX - 1];
            for _ in 0..8 {
                values.push(rng(&mut state) % (t1 * 3));
            }
            for v in values {
                let c = credit_for_rows(&t, rows, v, level);
                let next = credit_for_rows(&t, rows, v + 1, level);
                assert!(c <= v, "credit above value");
                assert!(next >= c, "credit fell when value rose");
                assert!(next - c <= 1, "marginal credit above one");
                // A larger step is monotone too.
                let far = v.saturating_add(rng(&mut state) % t1);
                assert!(credit_for_rows(&t, rows, far, level) >= c);
            }
        }
    }

    #[test]
    fn equal_tier_weights_give_the_old_single_weight_result() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..5_000 {
            let mut t = random_table(&mut state);
            for row in t.rows.iter_mut() {
                let w = row.tiers[0];
                row.tiers = [w; 3];
            }
            let rows = random_rows(&mut state);
            let v = rng(&mut state) >> (rng(&mut state) % 64);
            for level in [Level::Initial, Level::Maintenance] {
                // The old lookup: one weight w for the whole value, floor(v * w / 10^4).
                let w = Row::ALL
                    .iter()
                    .filter(|r| rows.contains(**r))
                    .map(|r| t.rows[*r as usize].tiers[0].get(level))
                    .min()
                    .unwrap();
                let old = (u128::from(v) * u128::from(w) / u128::from(BPS)) as u64;
                assert_eq!(credit_for_rows(&t, rows, v, level), old);
            }
        }
    }

    #[test]
    fn pre_takes_the_lower_of_the_two_sessions() {
        let t = table();
        let w =
            |s: SessionState| credit_for_rows(&t, exit_clock_rows(&s, false), UNIT, Level::Initial);
        // Falling: OPEN (8000) before WEEKEND (5000).
        assert_eq!(w(state(Session::Open, Session::Weekend, false)), 8000);
        assert_eq!(w(state(Session::Open, Session::Weekend, true)), 5000);
        // Rising: WEEKEND before NIGHT (6000): the current, lower one stays.
        assert_eq!(w(state(Session::Weekend, Session::Night, true)), 5000);
        assert_eq!(w(state(Session::Night, Session::Weekend, false)), 6000);
    }

    #[test]
    fn event_takes_the_lower_of_the_event_and_session_rows() {
        let t = table();
        let rows = exit_clock_rows(&state(Session::Open, Session::Extended, false), true);
        assert_eq!(credit_for_rows(&t, rows, UNIT, Level::Initial), 4000);
        // An event row above the session row does not raise the weight.
        let mut t2 = t;
        t2.rows[Row::Event as usize] = t2.rows[Row::Open as usize];
        let rows = exit_clock_rows(&state(Session::Weekend, Session::Night, false), true);
        assert_eq!(credit_for_rows(&t2, rows, UNIT, Level::Initial), 5000);
        // Hedged weights follow the same rows.
        let mut t3 = t;
        t3.rows[Row::Event as usize].hedged = pair(9000, 9100);
        let rows = exit_clock_rows(&state(Session::Open, Session::Extended, false), true);
        assert_eq!(hedged_weight_for_rows(&t3, rows, Level::Maintenance), 9100);
        assert_eq!(
            hedged_weight_for_rows(&t3, RowSet::default(), Level::Initial),
            0
        );
    }

    #[test]
    fn asset_weight_uses_its_own_event_windows() {
        let mut asset = Asset {
            pool: Default::default(),
            mint: Default::default(),
            token_program: Default::default(),
            decimals: 8,
            class: crate::state::AssetClass::Stock,
            issuer_id: 0,
            valuation: crate::state::ValuationKind::PhoenixIndex {
                perp_asset_index: 39,
            },
            perp: crate::state::PerpLink {
                perp_asset_index: 39,
                orderbook: Default::default(),
                spline_collection: Default::default(),
            },
            status: Default::default(),
            cap_raw: 0,
            total_escrowed_raw: 0,
            params_version: 1,
            weights: table(),
            event_windows: [TimeWindow::default(); MAX_EVENT_WINDOWS],
            event_window_count: 1,
            corporate_action: TimeWindow::default(),
            bump: 0,
            last_multiplier: crate::constants::MULTIPLIER_SCALE,
            corporate_action_until: 0,
            corporate_action_multiplier: 0,
            deviation_limit_bps: 100,
            band_margin_bps: 50,
            corporate_action_threshold_bps: 100,
            hedge: crate::state::HedgeParams::default(),
        };
        asset.event_windows[0] = TimeWindow {
            start: 1_000,
            end: 1_500,
        };
        let s = state(Session::Open, Session::Extended, false);
        assert_eq!(asset.credit(&s, UNIT, Level::Initial), 4000);
        let later = SessionState { ts: 1_500, ..s };
        assert_eq!(asset.credit(&later, UNIT, Level::Initial), 8000);
        // A window beyond the count is ignored.
        asset.event_window_count = 0;
        assert_eq!(asset.credit(&s, UNIT, Level::Initial), 8000);
        assert_eq!(asset.hedged_weight_bps(&s, Level::Initial), 9500);
    }

    #[test]
    fn event_windows_validation_and_pruning() {
        let w = |start, end| TimeWindow { start, end };
        assert_eq!(validate_event_windows(&[]), Ok(()));
        assert_eq!(validate_event_windows(&[w(1, 2), w(3, 9), w(4, 5)]), Ok(()));
        assert_eq!(
            validate_event_windows(&[w(2, 2)]),
            Err(VigilError::InvalidTimeWindow)
        );
        assert_eq!(
            validate_event_windows(&[w(3, 4), w(1, 2)]),
            Err(VigilError::EventWindowsNotSorted)
        );
        assert_eq!(
            validate_event_windows(&[w(1, 2), w(1, 3)]),
            Err(VigilError::EventWindowsNotSorted)
        );
        let nine: Vec<_> = (0..9).map(|i| w(i, i + 1)).collect();
        assert_eq!(
            validate_event_windows(&nine),
            Err(VigilError::TooManyEventWindows)
        );

        let mut windows = [TimeWindow::default(); MAX_EVENT_WINDOWS];
        windows[..4].copy_from_slice(&[w(1, 10), w(2, 5), w(3, 20), w(4, 6)]);
        let mut count = 4;
        assert_eq!(prune_expired(&mut windows, &mut count, 6), 2);
        assert_eq!(count, 2);
        assert_eq!(&windows[..3], &[w(1, 10), w(3, 20), TimeWindow::default()]);
        assert_eq!(prune_expired(&mut windows, &mut count, 6), 0);
        assert_eq!(prune_expired(&mut windows, &mut count, 100), 2);
        assert_eq!(count, 0);

        assert_eq!(validate_corporate_action(&w(0, 0)), Ok(()));
        assert_eq!(validate_corporate_action(&w(5, 6)), Ok(()));
        assert_eq!(
            validate_corporate_action(&w(6, 6)),
            Err(VigilError::InvalidTimeWindow)
        );
    }

    fn d(y: i64, m: u32, day: u32) -> u32 {
        days_from_civil(y, m, day) as u32
    }

    #[test]
    fn calendar_validation() {
        let (first, last) = (d(2026, 12, 1), d(2027, 12, 31));
        let closures = [d(2026, 12, 25), d(2027, 1, 1)];
        let early = [d(2026, 12, 24)];
        assert_eq!(validate_calendar(first, last, &closures, &early), Ok(()));
        assert_eq!(
            validate_calendar(last, first, &[], &[]),
            Err(VigilError::InvalidCalendarCoverage)
        );
        assert_eq!(
            validate_calendar(first, last, &[d(2027, 1, 1), d(2026, 12, 25)], &[]),
            Err(VigilError::CalendarDatesNotSorted)
        );
        assert_eq!(
            validate_calendar(first, last, &[d(2026, 12, 25), d(2026, 12, 25)], &[]),
            Err(VigilError::CalendarDatesNotSorted)
        );
        // 2026-12-26 is a Saturday.
        assert_eq!(
            validate_calendar(first, last, &[d(2026, 12, 26)], &[]),
            Err(VigilError::CalendarWeekendDate)
        );
        assert_eq!(
            validate_calendar(first, last, &[], &[d(2027, 1, 2)]),
            Err(VigilError::CalendarWeekendDate)
        );
        assert_eq!(
            validate_calendar(first, last, &[d(2028, 1, 3)], &[]),
            Err(VigilError::CalendarDateOutsideCoverage)
        );
        assert_eq!(
            validate_calendar(first, last, &[d(2026, 12, 24)], &early),
            Err(VigilError::CalendarDateInBothLists)
        );
        let too_many: Vec<u32> = (0..400)
            .map(|i| first + i)
            .filter(|&x| !is_weekend(i64::from(x)))
            .take(MAX_CALENDAR_CLOSURES + 1)
            .collect();
        assert_eq!(
            validate_calendar(first, last, &too_many, &[]),
            Err(VigilError::CalendarCapacityExceeded)
        );
    }

    fn empty_calendar() -> Calendar {
        Calendar {
            pool: Default::default(),
            first_day: 0,
            last_day: 0,
            closure_count: 0,
            early_close_count: 0,
            closures: [0; MAX_CALENDAR_CLOSURES],
            early_closes: [0; MAX_CALENDAR_EARLY_CLOSES],
            revision: 0,
            bump: 0,
        }
    }

    #[test]
    fn calendar_append_extends_only_forward() {
        let mut cal = empty_calendar();
        cal.write_dates(
            d(2026, 12, 1),
            d(2026, 12, 31),
            &[d(2026, 12, 25)],
            &[d(2026, 12, 24)],
        )
        .unwrap();
        assert_eq!(cal.revision, 1);
        cal.append_dates(
            d(2027, 12, 31),
            &[d(2027, 1, 1), d(2027, 11, 25)],
            &[d(2027, 11, 26)],
        )
        .unwrap();
        assert_eq!(
            cal.closures(),
            &[d(2026, 12, 25), d(2027, 1, 1), d(2027, 11, 25)]
        );
        assert_eq!(cal.early_closes(), &[d(2026, 12, 24), d(2027, 11, 26)]);
        assert_eq!(
            (cal.first_day, cal.last_day, cal.revision),
            (d(2026, 12, 1), d(2027, 12, 31), 2)
        );
        let before = cal.closures().to_vec();
        // A date inside the old coverage cannot be appended.
        assert_eq!(
            cal.append_dates(d(2028, 1, 31), &[d(2027, 12, 24)], &[]),
            Err(VigilError::CalendarDateOutsideCoverage)
        );
        // The coverage cannot shrink.
        assert_eq!(
            cal.append_dates(d(2027, 6, 1), &[], &[]),
            Err(VigilError::InvalidCalendarCoverage)
        );
        // A date beyond the new coverage is refused.
        assert_eq!(
            cal.append_dates(d(2028, 1, 10), &[d(2028, 1, 17)], &[]),
            Err(VigilError::CalendarDateOutsideCoverage)
        );
        assert_eq!(
            cal.closures(),
            before.as_slice(),
            "failed appends change nothing"
        );
        assert_eq!(cal.revision, 2);
    }
}
