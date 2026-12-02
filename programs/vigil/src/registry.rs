//! Pure rules of the registry: weight-table invariants, the weight lookup the
//! health engine calls, event windows, calendar validation.
//!
//! Nothing here touches an account; the instructions call these functions
//! on the data they are about to write, and the health engine (P07) will call
//! [`Asset::weight_bps`] / [`weight_for_rows`] on data it has read.
//!
//! ## The two-clock seam
//!
//! The applicable weight is the **lowest** over a set of rows ([`RowSet`]).
//! [`exit_clock_rows`] fills that set from the exit clock alone: the current
//! session's row, the next session's row inside the `PRE` window, and `EVENT`
//! while an event window is open. The valuation slice (P05) reads Phoenix's
//! price regime and adds rows to the same set (spec 4.5: when the two clocks
//! disagree the most conservative row applies, e.g. `Row::Weekend` while
//! Phoenix prices internally), then calls [`weight_for_rows`]. Borrow freezes
//! (two-clock disagreement, `CORPORATE_ACTION`, pause switches) are decisions
//! of the borrowing slice and are not weights.

use crate::constants::{BPS, MAX_CALENDAR_CLOSURES, MAX_CALENDAR_EARLY_CLOSES, MAX_EVENT_WINDOWS};
use crate::error::VigilError;
use crate::sessions::{is_weekend, CalendarView, Session, SessionState};
use crate::state::{Asset, Calendar, TimeWindow, WeightPair, WeightTable};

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

/// Size tier of a value: 0 below the first threshold, 1 below the second, else 2.
pub fn size_tier(table: &WeightTable, value_usd: u64) -> usize {
    if value_usd < table.size_thresholds_usd[0] {
        0
    } else if value_usd < table.size_thresholds_usd[1] {
        1
    } else {
        2
    }
}

/// Unhedged weight in bps: the size tier of `value_usd` (micro-USD), the
/// lowest weight over `rows`. An empty set gives 0 (no credit).
pub fn weight_for_rows(table: &WeightTable, rows: RowSet, value_usd: u64, level: Level) -> u16 {
    let tier = size_tier(table, value_usd);
    lowest(table, rows, |row| row.tiers[tier].get(level))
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

    /// True while the admin-set corporate-action window contains `ts`.
    pub fn corporate_action_active(&self, ts: i64) -> bool {
        self.corporate_action.contains(ts)
    }

    /// The weight the health engine applies to this asset's unhedged value:
    /// `(asset, session state, value in USD, level) -> bps`, with the size
    /// tier, `EVENT` and `PRE` applied (exit clock only; see the module doc).
    pub fn weight_bps(&self, state: &SessionState, value_usd: u64, level: Level) -> u16 {
        let rows = exit_clock_rows(state, self.event_active(state.ts));
        weight_for_rows(&self.weights, rows, value_usd, level)
    }

    /// `w_hedged` under the same rows as [`Asset::weight_bps`].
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
    use crate::state::WeightRow;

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

    #[test]
    fn the_size_tier_follows_the_thresholds() {
        let t = table();
        let rows = RowSet::single(Row::Open);
        assert_eq!(weight_for_rows(&t, rows, 0, Level::Initial), 8000);
        assert_eq!(
            weight_for_rows(&t, rows, 99_999_999_999, Level::Initial),
            8000
        );
        assert_eq!(
            weight_for_rows(&t, rows, 100_000_000_000, Level::Initial),
            7500
        );
        assert_eq!(
            weight_for_rows(&t, rows, 999_999_999_999, Level::Maintenance),
            8000
        );
        assert_eq!(
            weight_for_rows(&t, rows, 1_000_000_000_000, Level::Initial),
            7000
        );
        assert_eq!(
            weight_for_rows(&t, rows, u64::MAX, Level::Maintenance),
            7500
        );
    }

    #[test]
    fn pre_takes_the_lower_of_the_two_sessions() {
        let t = table();
        let w =
            |s: SessionState| weight_for_rows(&t, exit_clock_rows(&s, false), 0, Level::Initial);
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
        assert_eq!(weight_for_rows(&t, rows, 0, Level::Initial), 4000);
        // An event row above the session row does not raise the weight.
        let mut t2 = t;
        t2.rows[Row::Event as usize] = t2.rows[Row::Open as usize];
        let rows = exit_clock_rows(&state(Session::Weekend, Session::Night, false), true);
        assert_eq!(weight_for_rows(&t2, rows, 0, Level::Initial), 5000);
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
        };
        asset.event_windows[0] = TimeWindow {
            start: 1_000,
            end: 1_500,
        };
        let s = state(Session::Open, Session::Extended, false);
        assert_eq!(asset.weight_bps(&s, 0, Level::Initial), 4000);
        let later = SessionState { ts: 1_500, ..s };
        assert_eq!(asset.weight_bps(&later, 0, Level::Initial), 8000);
        // A window beyond the count is ignored.
        asset.event_window_count = 0;
        assert_eq!(asset.weight_bps(&s, 0, Level::Initial), 8000);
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
