//! Valuation on LiteSVM: `view_collateral` and `refresh_asset` against the
//! real mainnet `PerpAssetMap` (fetched at slot 476,510,927, 2026-12-02
//! 09:02:33 UTC, `tests/fixtures/perp-asset-map`) and the real mainnet mints
//! (`tests/fixtures/mints`), with the NYSE calendar loaded.
//!
//! The pool records the mainnet map's address (the fixture is installed at
//! it, owned by Phoenix). The internal regime, staleness, deviation, the band
//! and corporate actions are forged on those real bytes, field by field; every
//! refusal or flag sits next to a positive control on the same state. The
//! on-chain answer is compared with the host decode of the same bytes, and the
//! main scenario with an independent computation written out in the test.

use solana_clock::Clock;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::constants::{CORPORATE_ACTION_SECONDS, MULTIPLIER_SCALE};
use vigil::error::VigilError;
use vigil::instructions::valuation::{
    VIEW_HEADER_LEN, VIEW_NO_SESSION, VIEW_POSITION_LEN, VIEW_VERSION,
};
use vigil::sessions::{days_from_civil, session_state, SECONDS_PER_DAY};
use vigil::state::{
    Asset, AssetClass, PerpLink, TimeWindow, ValuationKind, WeightPair, WeightRow, WeightTable,
};
use vigil::valuation::{flag, value_position, ClockInputs, PositionValue};
use vigil::ListAssetParams;
use vigil_tests::calendar_data::nyse_calendar;
use vigil_tests::client::{self, error_code, MarginKeys, PoolKeys};
use vigil_tests::harness::{assert_custom_error, logs_contain, program_compute_units, World};
use vigil_tests::mints::{load_mint, mint_extension_offset, MintFixture, TOKEN_2022_PROGRAM_ID};
use vigil_tests::pam::{load_mainnet_pam, PamFixture};

const ADMIN: &str = "valuation-admin";
const USER: &str = "valuation-user";
const DAY: i64 = SECONDS_PER_DAY;
const EXT_SCALED_UI_AMOUNT: u16 = 25;

/// Entry-relative offsets of the fields forged below (crates/phoenix-cpi/src/perp_asset_map.rs).
const E_MARK_TICKS: usize = 40;
const E_SPOT_TICKS: usize = 56;
const E_FLAGS: usize = 1_472;
const E_LKI: usize = 1_488;
const E_LKI_EXPIRY: usize = 1_496;
const E_DISCRIMINANT_IN_ACCOUNT: usize = 0;

fn utc(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
    days_from_civil(y, m, d) * DAY + h * 3_600 + min * 60
}

fn weight_table() -> WeightTable {
    let mut rows = [WeightRow::default(); 5];
    for (r, row) in rows.iter_mut().enumerate() {
        for (t, cell) in row.tiers.iter_mut().enumerate() {
            let initial = 8000 - 1000 * r as u16 - 500 * t as u16;
            *cell = WeightPair {
                initial,
                maintenance: initial + 500,
            };
        }
        row.hedged = WeightPair {
            initial: 9500,
            maintenance: 9800,
        };
    }
    WeightTable {
        size_thresholds_usd: [100_000_000_000, 1_000_000_000_000],
        rows,
    }
}

/// Independent bracket credit of one row of `weight_table()`, in micro-USD.
fn bracket(row: usize, value: u64, maintenance: bool) -> u64 {
    let w = |tier: u64| -> u128 {
        let initial = 8000 - 1000 * row as u64 - 500 * tier;
        u128::from(if maintenance { initial + 500 } else { initial })
    };
    let (t0, t1) = (100_000_000_000u64, 1_000_000_000_000u64);
    let s0 = value.min(t0);
    let s1 = value.min(t1).saturating_sub(t0);
    let s2 = value.saturating_sub(t1);
    ((u128::from(s0) * w(0) + u128::from(s1) * w(1) + u128::from(s2) * w(2)) / 10_000) as u64
}

/// One position of the view's return data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pos {
    mint: Pubkey,
    amount: u64,
    multiplier: u64,
    price_init: u64,
    price_maint: u64,
    value_init: u64,
    value: u64,
    credit_init: u64,
    credit_maint: u64,
    flags: u16,
}

/// The view's return data, decoded by the documented layout.
#[derive(Clone, Debug)]
struct View {
    flags: u16,
    session: u8,
    next_session: u8,
    ts: i64,
    slot: u64,
    totals: [u64; 4],
    positions: Vec<Pos>,
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

fn decode_view(data: &[u8]) -> View {
    assert_eq!(data[0], VIEW_VERSION);
    let count = usize::from(data[1]);
    assert_eq!(
        data.len(),
        VIEW_HEADER_LEN + count * VIEW_POSITION_LEN,
        "return data length"
    );
    assert_eq!(&data[6..8], &[0, 0], "reserved header bytes");
    let positions = (0..count)
        .map(|i| {
            let p = &data[VIEW_HEADER_LEN + i * VIEW_POSITION_LEN..][..VIEW_POSITION_LEN];
            assert_eq!(&p[98..104], &[0; 6], "reserved position bytes");
            Pos {
                mint: Pubkey::new_from_array(p[..32].try_into().unwrap()),
                amount: u64_at(p, 32),
                multiplier: u64_at(p, 40),
                price_init: u64_at(p, 48),
                price_maint: u64_at(p, 56),
                value_init: u64_at(p, 64),
                value: u64_at(p, 72),
                credit_init: u64_at(p, 80),
                credit_maint: u64_at(p, 88),
                flags: u16::from_le_bytes([p[96], p[97]]),
            }
        })
        .collect();
    View {
        flags: u16::from_le_bytes([data[2], data[3]]),
        session: data[4],
        next_session: data[5],
        ts: u64_at(data, 8) as i64,
        slot: u64_at(data, 16),
        totals: [
            u64_at(data, 24),
            u64_at(data, 32),
            u64_at(data, 40),
            u64_at(data, 48),
        ],
        positions,
    }
}

struct Desk {
    world: World,
    admin: Pubkey,
    user: Pubkey,
    pam: PamFixture,
    /// The map bytes currently installed (the fixture, possibly forged).
    map: Vec<u8>,
    /// Deposited mints in slot order.
    held: Vec<Pubkey>,
}

impl Desk {
    fn new() -> Self {
        let mut world = World::with_vigil();
        let admin = world.add_signer(ADMIN, 1_000_000_000_000);
        let user = world.add_signer(USER, 1_000_000_000_000);
        world.set_vigil_upgrade_authority(Some(admin));
        let pam = load_mainnet_pam();
        world.install_pam(pam.address, pam.data.clone(), pam.lamports);
        // The pool records the mainnet map, as the mainnet pool will.
        world.perp_asset_map = pam.address;
        let map = pam.data.clone();
        let mut d = Self {
            world,
            admin,
            user,
            pam,
            map,
            held: Vec::new(),
        };
        d.ok("init_pool", client::init_pool(&d.world, &d.admin), ADMIN);
        d.ok(
            "allow_owner",
            client::allow_owner(&d.world, &d.admin, &d.user),
            ADMIN,
        );
        d.ok(
            "open_margin_account",
            client::open_margin_account(&d.world, &d.user),
            USER,
        );
        d.ok(
            "init_calendar",
            client::init_calendar(&d.world, &d.admin, &nyse_calendar()),
            ADMIN,
        );
        // Every test runs at the fetch's slot and time unless it warps the clock:
        // listing reads the multipliers in force then.
        d.at_fetch();
        d
    }

    fn ok(&mut self, label: &str, ix: Instruction, signer: &str) -> u64 {
        let meta = self.world.send_ok(label, vec![ix], signer);
        let cu = program_compute_units(&meta.logs, &vigil::ID);
        println!("CU | {label} | {cu}");
        cu
    }

    fn err(&mut self, label: &str, ix: Instruction, signer: &str, code: VigilError) {
        let failed = self.world.send_err(label, vec![ix], signer);
        assert_custom_error(label, &failed, 0, error_code(code));
    }

    fn pool(&self) -> Pubkey {
        PoolKeys::derive(&self.world.usdc_mint).pool
    }

    /// List `mint` on the perp of `symbol` (index and orderbook from the API
    /// answers of the fixture) and write the weight table.
    fn list(&mut self, mint: &MintFixture, symbol: &str) {
        let index = self.pam.asset_id(symbol);
        let orderbook = self.pam.market_pubkey(symbol);
        self.list_with(mint, index, orderbook);
    }

    fn list_with(&mut self, mint: &MintFixture, index: u32, orderbook: Pubkey) {
        self.world.install_mint(mint);
        let params = ListAssetParams {
            class: AssetClass::Stock,
            issuer_id: 1,
            valuation: ValuationKind::PhoenixIndex {
                perp_asset_index: index,
            },
            perp: PerpLink {
                perp_asset_index: index,
                orderbook,
                spline_collection: Pubkey::new_from_array([8; 32]),
            },
            cap_raw: u64::MAX,
        };
        let (admin, address) = (self.admin, mint.address);
        self.ok(
            &format!("list_asset {}", mint.name),
            client::list_asset(&self.world, &admin, &address, params),
            ADMIN,
        );
        self.ok(
            "set_weight_table",
            client::set_weight_table(
                &self.world,
                &admin,
                &address,
                weight_table(),
                1,
                [3; 32],
                vigil::HedgeParams::default(),
            ),
            ADMIN,
        );
    }

    fn deposit(&mut self, mint: &MintFixture, amount: u64) {
        let user = self.user;
        let source = self
            .world
            .forge_token_balance(USER, &user, &user, mint, amount);
        self.ok(
            &format!("deposit {}", mint.name),
            client::deposit_collateral(
                &self.world,
                &user,
                &mint.address,
                &mint.owner,
                &source,
                amount,
            ),
            USER,
        );
        self.held.push(mint.address);
    }

    fn set_clock(&mut self, slot: u64, unix_timestamp: i64) {
        let mut clock: Clock = self.world.ctx.svm.get_sysvar();
        clock.slot = slot;
        clock.unix_timestamp = unix_timestamp;
        self.world.ctx.svm.set_sysvar(&clock);
    }

    /// The fetch's own instant: slot + 2, 2026-12-02 09:02:33 UTC (04:02 ET, EXTENDED).
    fn at_fetch(&mut self) -> i64 {
        let ts = self.pam.fetched_at_unix as i64;
        self.set_clock(self.pam.slot + 2, ts);
        ts
    }

    /// Rewrite entry `symbol` of the installed map.
    fn forge_entry(&mut self, symbol: &str, f: impl FnOnce(&mut [u8])) {
        let range = PamFixture::entry_range(self.pam.asset_id(symbol));
        f(&mut self.map[range]);
        let (address, lamports, map) = (self.pam.address, self.pam.lamports, self.map.clone());
        self.world.install_pam(address, map, lamports);
    }

    fn restore_map(&mut self) {
        self.map = self.pam.data.clone();
        let (address, lamports, map) = (self.pam.address, self.pam.lamports, self.map.clone());
        self.world.install_pam(address, map, lamports);
    }

    fn view_ix(&self) -> Instruction {
        client::view_collateral(&self.world, &self.user, &self.held)
    }

    fn view(&mut self, label: &str) -> (View, u64) {
        let ix = self.view_ix();
        let meta = self.world.send_ok(label, vec![ix], USER);
        assert_eq!(
            meta.return_data.program_id,
            vigil::ID,
            "{label}: return data program"
        );
        assert!(
            !logs_contain(&meta.logs, "Program data:"),
            "{label}: the view emits no event"
        );
        let cu = program_compute_units(&meta.logs, &vigil::ID);
        let view = decode_view(&meta.return_data.data);
        // Every position against the host computation on the same bytes.
        let clock: Clock = self.world.ctx.svm.get_sysvar();
        assert_eq!(
            (view.ts, view.slot),
            (clock.unix_timestamp, clock.slot),
            "{label}"
        );
        let mut totals = [0u64; 4];
        let mut flags = 0u16;
        for (pos, mint) in view.positions.iter().zip(&self.held) {
            let host = self.host_value(mint, pos.amount);
            assert_eq!(pos.mint, *mint, "{label}");
            assert_eq!(
                (
                    pos.multiplier,
                    pos.price_init,
                    pos.price_maint,
                    pos.value_init,
                    pos.value
                ),
                (
                    host.multiplier,
                    host.price_init,
                    host.price_maint,
                    host.value_init,
                    host.value
                ),
                "{label}: {mint} prices and values on chain vs host"
            );
            assert_eq!(
                (pos.credit_init, pos.credit_maint, pos.flags),
                (host.credit_init, host.credit_maint, host.flags),
                "{label}: {mint} credits and flags on chain vs host"
            );
            totals[0] += pos.value;
            totals[1] += pos.value_init;
            totals[2] += pos.credit_init;
            totals[3] += pos.credit_maint;
            flags |= pos.flags;
        }
        assert_eq!(view.positions.len(), self.held.len(), "{label}");
        assert_eq!(view.totals, totals, "{label}: totals");
        let pool: vigil::state::Pool = client::read_account(&self.world, &self.pool());
        if pool.borrowing_paused {
            flags |= flag::POOL_PAUSED | flag::BORROWING_FROZEN;
        }
        assert_eq!(view.flags, flags, "{label}: header flags");
        (view, cu)
    }

    fn asset(&self, mint: &Pubkey) -> Asset {
        client::read_account(&self.world, &client::asset_address(&self.pool(), mint))
    }

    /// `valuation::value_position` on the host, on the bytes LiteSVM holds now.
    fn host_value(&self, mint: &Pubkey, amount: u64) -> PositionValue {
        let asset = self.asset(mint);
        let mint_account = self.world.account(mint).unwrap();
        let map = self.world.account_data(&self.pam.address);
        let entry = phoenix_cpi::decode_perp_entry(&map, asset.perp.perp_asset_index).unwrap();
        let clock: Clock = self.world.ctx.svm.get_sysvar();
        let calendar = nyse_calendar();
        let inputs = ClockInputs::real(
            clock.slot,
            clock.unix_timestamp,
            session_state(&calendar.view(), clock.unix_timestamp),
        );
        value_position(
            &asset,
            &mint_account.data,
            mint_account.owner == TOKEN_2022_PROGRAM_ID,
            &entry,
            &inputs,
            amount,
            0,
        )
        .unwrap()
    }

    fn entry(&self, symbol: &str) -> phoenix_cpi::PerpPriceEntry {
        let map = self.world.account_data(&self.pam.address);
        phoenix_cpi::decode_perp_entry(&map, self.pam.asset_id(symbol)).unwrap()
    }
}

/// One position: 1,000 NVDAx shares ($152,920), the main scenario.
fn nvdax_desk() -> (Desk, MintFixture) {
    let mut d = Desk::new();
    let nvdax = load_mint("NVDAx");
    d.list(&nvdax, "NVDA");
    d.deposit(&nvdax, 100_000_000_000);
    (d, nvdax)
}

#[test]
fn external_regime_on_real_bytes_matches_an_independent_computation() {
    let (mut d, nvdax) = nvdax_desk();
    let now = d.at_fetch();
    let (view, cu) = d.view("view at fetch time");
    assert_eq!(
        (view.session, view.next_session),
        (1, 0),
        "EXTENDED, then OPEN"
    );
    let pos = view.positions[0];

    // Independent: index = median of the five spot writes (all fresh at slot + 2).
    let entry = d.entry("NVDA");
    let mut spot: Vec<u64> = entry.spot.iter().map(|p| p.ticks).collect();
    spot.sort_unstable();
    assert!(entry.spot.iter().all(|p| d.pam.slot + 2 - p.slot <= 50));
    let index = spot[2];
    let tick_usd_micro = entry.tick_size * 10u64.pow(entry.base_lot_decimals as u32);
    assert_eq!(tick_usd_micro, 10_000, "one NVDA tick is $0.01");
    assert_eq!(pos.price_maint, index * tick_usd_micro);
    assert_eq!(pos.price_init, entry.mark.ticks.min(index) * tick_usd_micro);
    // Multiplier: NVDAx's staged 1.0028 has been in force since 01:30 UTC.
    let scaled = vigil::token_ext::parse_mint(&nvdax.data, true)
        .unwrap()
        .scaled_ui_amount;
    let m = vigil::token_ext::effective_multiplier(scaled.as_ref(), now).unwrap();
    assert_eq!(m, 1_002_820_094_544);
    assert_eq!(pos.multiplier, m);
    let exact = |price: u64| -> u64 {
        (100_000_000_000u128 * u128::from(m) * u128::from(price)
            / (u128::from(MULTIPLIER_SCALE) * 100_000_000)) as u64
    };
    assert_eq!(pos.value, exact(pos.price_maint));
    assert_eq!(pos.value_init, exact(pos.price_init));
    // The float product, for scale: 1,000 shares x 1.00282 x $152.92 = $153,351.25.
    let float = 1_000.0 * 1.002_820_094_544 * (pos.price_maint as f64 / 1e6);
    assert!((pos.value as f64 / 1e6 - float).abs() < 0.01);
    assert!(
        pos.value as f64 / 1e6 <= float + 1e-6,
        "never above the exact value"
    );
    // EXTENDED row (1): brackets on the value at each price.
    assert_eq!(pos.credit_init, bracket(1, pos.value_init, false));
    assert_eq!(pos.credit_maint, bracket(1, pos.value, true));
    assert_eq!(pos.flags, 0);
    assert_eq!(view.flags, 0);
    println!(
        "G2 | NVDAx 1,000 | index ${:.2} mark ${:.2} | m {} | value ${:.2} | C_init ${:.2} | C_maint ${:.2} | {cu} CU",
        pos.price_maint as f64 / 1e6,
        entry.mark.ticks as f64 / 100.0,
        pos.multiplier,
        pos.value as f64 / 1e6,
        pos.credit_init as f64 / 1e6,
        pos.credit_maint as f64 / 1e6
    );
}

#[test]
fn every_session_through_warped_clocks() {
    let (mut d, _) = nvdax_desk();
    let slot = d.pam.slot + 2;
    // (label, instant, session code, row, expected flags)
    let cases: [(&str, i64, u8, Option<usize>, u16); 8] = [
        ("OPEN Wed 10:00 ET", utc(2026, 12, 2, 15, 0), 0, Some(0), 0),
        (
            "PRE Wed 15:50 ET (OPEN, next EXTENDED)",
            utc(2026, 12, 2, 20, 50),
            0,
            Some(1),
            flag::PRE,
        ),
        (
            "EXTENDED Wed 17:00 ET",
            utc(2026, 12, 2, 22, 0),
            1,
            Some(1),
            0,
        ),
        ("NIGHT Wed 22:00 ET", utc(2026, 12, 3, 3, 0), 2, Some(2), 0),
        (
            "WEEKEND Sat 12:00 ET, Phoenix external",
            utc(2026, 12, 5, 17, 0),
            3,
            None,
            flag::TWO_CLOCK_DISAGREEMENT | flag::BORROWING_FROZEN,
        ),
        (
            "Christmas 2026 (WEEKEND), Phoenix external",
            utc(2026, 12, 25, 17, 0),
            3,
            None,
            flag::TWO_CLOCK_DISAGREEMENT | flag::BORROWING_FROZEN,
        ),
        (
            "early close 2026-12-24 14:00 ET (WEEKEND), Phoenix external",
            utc(2026, 12, 24, 19, 0),
            3,
            None,
            flag::TWO_CLOCK_DISAGREEMENT | flag::BORROWING_FROZEN,
        ),
        (
            "2028-06-01, outside the calendar",
            utc(2028, 6, 1, 15, 0),
            VIEW_NO_SESSION,
            None,
            flag::CLOCK_UNAVAILABLE | flag::BORROWING_FROZEN,
        ),
    ];
    for (label, ts, session, row, flags) in cases {
        d.set_clock(slot, ts);
        let (view, cu) = d.view(label);
        let pos = view.positions[0];
        assert_eq!(view.session, session, "{label}");
        assert_eq!(pos.flags, flags, "{label}");
        // Disagreement or no clock: the lowest session row, WEEKEND (3) in this table.
        let row = row.unwrap_or(3);
        assert_eq!(
            pos.credit_init,
            bracket(row, pos.value_init, false),
            "{label}"
        );
        assert_eq!(pos.credit_maint, bracket(row, pos.value, true), "{label}");
        println!(
            "G2 | {label} | session {session} | row {row} | C_init ${:.2} | flags {:#06x} | {cu} CU",
            pos.credit_init as f64 / 1e6,
            pos.flags
        );
    }
}

/// Forge the internal regime on NVDA's real entry: flag bit 2, last known
/// index, its expiry, and the mark; the five spot writes take the mark's
/// value (in internal periods the oracles publish Phoenix's internal price,
/// as our read-only mainnet measurements of 1 to 2 Dec 2026 saw), keeping their real slots. The band (500 bps) is the
/// entry's own.
fn forge_internal(d: &mut Desk, lki: u64, mark: u64, expiry: i64) {
    d.forge_entry("NVDA", |e| {
        e[E_FLAGS] |= phoenix_cpi::ASSET_FLAG_AFTER_HOURS;
        e[E_LKI..E_LKI + 8].copy_from_slice(&lki.to_le_bytes());
        e[E_LKI_EXPIRY..E_LKI_EXPIRY + 8].copy_from_slice(&(expiry as u64).to_le_bytes());
        e[E_MARK_TICKS..E_MARK_TICKS + 8].copy_from_slice(&mark.to_le_bytes());
        for i in 0..5 {
            let at = E_SPOT_TICKS + 16 * i;
            e[at..at + 8].copy_from_slice(&mark.to_le_bytes());
        }
    });
}

#[test]
fn internal_regime_band_saturation_and_a_missed_transition() {
    let (mut d, _) = nvdax_desk();
    let saturday = utc(2026, 12, 5, 17, 0);
    d.set_clock(d.pam.slot + 2, saturday);
    let lki = d.entry("NVDA").mark.ticks; // 15,292
    assert_eq!(d.entry("NVDA").after_hours_radius_bps, 500);

    // Agreement: internal while the calendar says WEEKEND. P = min(mark, lki).
    forge_internal(&mut d, lki, lki + 100, saturday + 3_600);
    let (view, _) = d.view("internal, mark above lki");
    let pos = view.positions[0];
    assert_eq!(pos.flags, flag::INTERNAL_REGIME);
    assert_eq!(
        (pos.price_init, pos.price_maint),
        (lki * 10_000, lki * 10_000)
    );
    assert_eq!(pos.credit_init, bracket(3, pos.value_init, false));
    forge_internal(&mut d, lki, lki - 100, saturday + 3_600);
    let pos = d.view("internal, mark below lki").0.positions[0];
    assert_eq!(pos.price_maint, (lki - 100) * 10_000);

    // Band: radius floor(15,292 * 5%) = 764 ticks, margin ceil(15,292 * 0.5%) = 77:
    // saturated from |mark - lki| = 687 on, either side.
    for (mark, saturated) in [
        (lki + 686, false),
        (lki + 687, true),
        (lki - 686, false),
        (lki - 687, true),
    ] {
        forge_internal(&mut d, lki, mark, saturday + 3_600);
        let pos = d.view("band").0.positions[0];
        let band = if saturated { flag::BAND_SATURATED } else { 0 };
        assert_eq!(
            pos.flags,
            flag::INTERNAL_REGIME | band,
            "mark {mark}: the band alone does not freeze"
        );
    }

    // The keeper missed the reopen: expiry passed while the flag stays set.
    forge_internal(&mut d, lki, lki, saturday);
    let pos = d.view("expired last known index").0.positions[0];
    assert_eq!(
        pos.flags,
        flag::INTERNAL_REGIME | flag::STALE | flag::TWO_CLOCK_DISAGREEMENT | flag::BORROWING_FROZEN
    );
    // Stale value: the lowest price recorded in the entry (mark, spot writes, lki: all 15,292 here).
    assert_eq!(pos.price_maint, lki * 10_000);
    forge_internal(&mut d, lki, lki + 50, saturday);
    let pos = d.view("expired, mark above").0.positions[0];
    assert_eq!(pos.price_maint, lki * 10_000, "the lki, lowest recorded");
    // With a deviation between the mark and the internal index, the deviation flag joins.
    forge_internal(&mut d, lki, lki, saturday + 3_600);
    d.forge_entry("NVDA", |e| {
        e[E_MARK_TICKS..E_MARK_TICKS + 8].copy_from_slice(&(lki * 102 / 100).to_le_bytes())
    });
    let pos = d.view("internal deviation").0.positions[0];
    assert_eq!(
        pos.flags,
        flag::INTERNAL_REGIME | flag::DEVIATION | flag::BORROWING_FROZEN
    );

    // Internal on a weekday (calendar OPEN): disagreement, WEEKEND row, frozen.
    d.set_clock(d.pam.slot + 2, utc(2026, 12, 2, 15, 0));
    forge_internal(&mut d, lki, lki, utc(2026, 12, 2, 16, 0));
    let pos = d.view("internal on a weekday").0.positions[0];
    assert_eq!(
        pos.flags,
        flag::INTERNAL_REGIME | flag::TWO_CLOCK_DISAGREEMENT | flag::BORROWING_FROZEN
    );
    assert_eq!(pos.credit_init, bracket(3, pos.value_init, false));
    // Reopen bit: frozen.
    d.restore_map();
    d.forge_entry("NVDA", |e| e[E_FLAGS] |= phoenix_cpi::ASSET_FLAG_REOPEN);
    let pos = d.view("reopen").0.positions[0];
    assert_eq!(pos.flags, flag::REOPEN | flag::BORROWING_FROZEN);
    d.restore_map();
    assert_eq!(d.view("positive control").0.positions[0].flags, 0);
}

#[test]
fn stale_oracles_and_deviation_freeze_borrowing() {
    let (mut d, nvdax) = nvdax_desk();
    let now = d.at_fetch();
    let entry = d.entry("NVDA");
    let newest = entry.spot.iter().map(|p| p.slot).max().unwrap();
    let ages: Vec<u64> = entry.spot.iter().map(|p| d.pam.slot - p.slot).collect();
    println!("G2 | NVDA oracle ages at the fetch slot: {ages:?}");

    // Three writes fresh at 50 slots: positive control. Then past 50 for all but two.
    let mut sorted: Vec<u64> = entry.spot.iter().map(|p| p.slot).collect();
    sorted.sort_unstable();
    let third_newest = sorted[2];
    d.set_clock(third_newest + 50, now);
    assert_eq!(d.view("three fresh").0.positions[0].flags & flag::STALE, 0);
    d.set_clock(third_newest + 51, now);
    let pos = d.view("two fresh").0.positions[0];
    assert_eq!(pos.flags, flag::STALE | flag::BORROWING_FROZEN);
    let lowest = entry
        .spot
        .iter()
        .map(|p| p.ticks)
        .chain([entry.mark.ticks])
        .min()
        .unwrap();
    assert_eq!(
        (pos.price_init, pos.price_maint),
        (lowest * 10_000, lowest * 10_000)
    );
    d.set_clock(newest + 51, now);
    assert_ne!(d.view("none fresh").0.positions[0].flags & flag::STALE, 0);

    // Deviation: mark 2% above the index; limit 100 bps (default), then 300 bps.
    d.set_clock(d.pam.slot + 2, now);
    let index = entry.median_spot_ticks();
    d.forge_entry("NVDA", |e| {
        e[E_MARK_TICKS..E_MARK_TICKS + 8].copy_from_slice(&(index * 102 / 100).to_le_bytes())
    });
    let pos = d.view("deviation").0.positions[0];
    assert_eq!(pos.flags, flag::DEVIATION | flag::BORROWING_FROZEN);
    assert_eq!(pos.price_init, index * 10_000, "P_init = min(mark, index)");
    let admin = d.admin;
    d.ok(
        "set_valuation_guards 300",
        client::set_valuation_guards(&d.world, &admin, &nvdax.address, 300, 50, 100),
        ADMIN,
    );
    assert_eq!(d.view("deviation under 300 bps").0.positions[0].flags, 0);
    let asset = d.asset(&nvdax.address);
    assert_eq!(
        (
            asset.deviation_limit_bps,
            asset.band_margin_bps,
            asset.corporate_action_threshold_bps
        ),
        (300, 50, 100)
    );
    d.err(
        "guard above 10,000 bps",
        client::set_valuation_guards(&d.world, &admin, &nvdax.address, 10_001, 50, 100),
        ADMIN,
        VigilError::InvalidValuationGuard,
    );
    let user = d.user;
    d.err(
        "guards by a non-admin",
        client::set_valuation_guards(&d.world, &user, &nvdax.address, 300, 50, 100),
        USER,
        VigilError::NotPoolAdmin,
    );

    // Pool and asset switches freeze borrowing too, the value stays.
    d.ok(
        "pause borrowing",
        client::set_pool_switches(&d.world, &admin, true, false, true),
        ADMIN,
    );
    let (view, _) = d.view("pool paused");
    assert_eq!(view.flags, flag::POOL_PAUSED | flag::BORROWING_FROZEN);
    assert_eq!(view.positions[0].flags, 0);
}

/// Rewrite the ScaledUiAmount extension of an installed mint.
fn forge_multiplier(d: &mut Desk, mint: &MintFixture, multiplier: f64, ts: i64, new: f64) {
    let mut account = d.world.account(&mint.address).unwrap();
    let at = mint_extension_offset(&account.data, EXT_SCALED_UI_AMOUNT).expect("ScaledUiAmount");
    account.data[at + 32..at + 40].copy_from_slice(&multiplier.to_bits().to_le_bytes());
    account.data[at + 40..at + 48].copy_from_slice(&ts.to_le_bytes());
    account.data[at + 48..at + 56].copy_from_slice(&new.to_bits().to_le_bytes());
    d.world.set_account(mint.address, account);
}

#[test]
fn a_pending_split_opens_the_corporate_action_window_and_refresh_records_it() {
    let (mut d, nvdax) = nvdax_desk();
    let now = d.at_fetch();
    let scaled = vigil::token_ext::parse_mint(&nvdax.data, true)
        .unwrap()
        .scaled_ui_amount
        .unwrap();
    let m = f64::from_bits(scaled.new_multiplier_bits);
    let fixed = 1_002_820_094_544u64;
    assert_eq!(
        d.asset(&nvdax.address).last_multiplier,
        fixed,
        "baseline at listing"
    );
    let before = d.view("before").0.positions[0];

    // A 10:1 split staged one hour ahead.
    let split_at = now + 3_600;
    forge_multiplier(&mut d, &nvdax, m, split_at, m * 10.0);
    let pos = d.view("pending split, not refreshed").0.positions[0];
    assert_eq!(pos.flags, flag::CORPORATE_ACTION | flag::BORROWING_FROZEN);
    assert_eq!((pos.multiplier, pos.value), (fixed, before.value));
    d.ok(
        "refresh_asset",
        client::refresh_asset(&d.world, &nvdax.address),
        USER,
    );
    let asset = d.asset(&nvdax.address);
    assert_eq!(asset.last_multiplier, fixed);
    assert_eq!(
        asset.corporate_action_until,
        split_at + CORPORATE_ACTION_SECONDS
    );
    assert_eq!(asset.corporate_action_multiplier, fixed);

    // After the split: the mint says 10x, the value stays at the old multiplier.
    d.set_clock(d.pam.slot + 2, split_at + 60);
    let pos = d.view("split in force").0.positions[0];
    assert_eq!(pos.flags, flag::CORPORATE_ACTION | flag::BORROWING_FROZEN);
    assert_eq!(pos.multiplier, fixed);
    d.ok(
        "refresh after the split",
        client::refresh_asset(&d.world, &nvdax.address),
        USER,
    );
    let asset = d.asset(&nvdax.address);
    assert!(asset.last_multiplier > 10 * fixed - 10 && asset.last_multiplier <= 10 * fixed + 10);
    assert_eq!(
        asset.corporate_action_until,
        split_at + CORPORATE_ACTION_SECONDS
    );
    // 24 hours after it took effect: the new multiplier, no flag.
    d.set_clock(d.pam.slot + 2, split_at + CORPORATE_ACTION_SECONDS);
    let pos = d.view("window over").0.positions[0];
    assert_eq!(pos.flags & flag::CORPORATE_ACTION, 0);
    assert_eq!(pos.multiplier, asset.last_multiplier);
    assert!(
        pos.value > 9 * before.value,
        "valued at the new multiplier (same forged price)"
    );
}

#[test]
fn an_in_place_rewrite_and_a_small_change_on_real_mints() {
    let mut d = Desk::new();
    let bp = load_mint("NVDA_BP"); // Backpack: rewritten in place, timestamp 0
    let tsla = load_mint("TSLAx");
    d.list(&bp, "NVDA");
    d.list(&tsla, "TSLA");
    d.deposit(&bp, 10_000_000); // 10 shares, 6 decimals
    d.deposit(&tsla, 1_000_000_000); // 10 shares
    let now = d.at_fetch();
    assert_eq!(d.view("baseline").0.flags, 0);

    // In place, zero timestamp, x2: the window starts when first seen.
    let old = d.asset(&bp.address).last_multiplier;
    forge_multiplier(&mut d, &bp, 2.0, 0, 2.0);
    let (view, _) = d.view("rewrite seen");
    assert_eq!(
        view.positions[0].flags,
        flag::CORPORATE_ACTION | flag::BORROWING_FROZEN
    );
    assert_eq!(view.positions[0].multiplier, old, "the lower multiplier");
    assert_eq!(
        view.positions[1].flags, 0,
        "the other asset is not affected"
    );
    d.ok(
        "refresh",
        client::refresh_asset(&d.world, &bp.address),
        USER,
    );
    let asset = d.asset(&bp.address);
    assert_eq!(asset.last_multiplier, 2 * MULTIPLIER_SCALE);
    assert_eq!(asset.corporate_action_until, now + CORPORATE_ACTION_SECONDS);
    assert_eq!(asset.corporate_action_multiplier, old);

    // A dividend-sized change (+0.5%, staged in the past): only the stored value moves.
    let before = d.asset(&tsla.address);
    assert_eq!(before.last_multiplier, MULTIPLIER_SCALE);
    forge_multiplier(&mut d, &tsla, 1.0, now - 60, 1.005);
    let (view, _) = d.view("small change");
    assert_eq!(view.positions[1].flags, 0);
    let expected =
        vigil::token_ext::f64_bits_to_fixed_floor(1.005f64.to_bits(), MULTIPLIER_SCALE).unwrap();
    assert_eq!(view.positions[1].multiplier, expected);
    d.ok(
        "refresh small",
        client::refresh_asset(&d.world, &tsla.address),
        USER,
    );
    let after = d.asset(&tsla.address);
    assert_eq!(
        (after.last_multiplier, after.corporate_action_until),
        (view.positions[1].multiplier, 0)
    );

    // refresh_asset checks its mint.
    let wrong = client::refresh_asset(&d.world, &tsla.address);
    let mut wrong = wrong;
    wrong.accounts[1].pubkey = bp.address;
    d.err(
        "refresh with another mint",
        wrong,
        USER,
        VigilError::AssetNotListed,
    );
}

#[test]
fn an_event_window_applies_the_event_row() {
    let (mut d, nvdax) = nvdax_desk();
    let open = utc(2026, 12, 2, 15, 0);
    d.set_clock(d.pam.slot + 2, open);
    let admin = d.admin;
    d.ok(
        "set_event_windows",
        client::set_event_windows(
            &d.world,
            &admin,
            &nvdax.address,
            vec![TimeWindow {
                start: open - 60,
                end: open + 60,
            }],
        ),
        ADMIN,
    );
    let pos = d.view("event").0.positions[0];
    assert_eq!(pos.flags, flag::EVENT_ACTIVE);
    assert_eq!(
        pos.credit_init,
        bracket(4, pos.value_init, false),
        "EVENT row (lowest)"
    );
    d.set_clock(d.pam.slot + 2, open + 60);
    let pos = d.view("after the event").0.positions[0];
    assert_eq!(pos.flags, 0);
    assert_eq!(pos.credit_init, bracket(0, pos.value_init, false));
}

/// A copy of a real mint's bytes at a new address (8 distinct mints are
/// needed; seven fixtures exist and only six are xStocks-like Token-2022).
fn forged_copy(name: &str, seed: u8) -> MintFixture {
    let mut copy = load_mint(name);
    copy.name = format!("{name}-copy{seed}");
    copy.address = Pubkey::new_from_array([seed; 32]);
    copy
}

#[test]
fn compute_units_for_one_four_and_eight_positions() {
    let mut d = Desk::new();
    let positions: Vec<(MintFixture, &str, u64)> = vec![
        (load_mint("NVDAx"), "NVDA", 100_000_000_000),
        (load_mint("TSLAx"), "TSLA", 50_000_000_000),
        (load_mint("SPYx"), "SPY", 20_000_000_000),
        (load_mint("QQQx"), "QQQ", 20_000_000_000),
        (load_mint("NVDAon"), "NVDA", 100_000_000_000),
        (load_mint("NVDA_BP"), "NVDA", 100_000_000),
        (forged_copy("SPYx", 41), "AAPL", 30_000_000_000),
        (forged_copy("TSLAx", 42), "META", 10_000_000_000),
    ];
    let mut table = Vec::new();
    for (i, (mint, symbol, amount)) in positions.iter().enumerate() {
        d.list(mint, symbol);
        d.deposit(mint, *amount);
        if [1, 4, 8].contains(&(i + 1)) {
            d.at_fetch();
            let (view, cu) = d.view(&format!("{} positions", i + 1));
            assert_eq!(view.positions.len(), i + 1);
            table.push((i + 1, cu, view.totals));
        }
    }
    for (n, cu, totals) in &table {
        println!(
            "G2 CU | {n} positions | {cu} CU | value ${:.2} | C_init ${:.2} | C_maint ${:.2}",
            totals[0] as f64 / 1e6,
            totals[2] as f64 / 1e6,
            totals[3] as f64 / 1e6
        );
    }
    let eight = table.last().unwrap().1;
    assert!(
        eight < 200_000,
        "eight positions fit the default 200k budget: {eight}"
    );
}

#[test]
fn the_view_validates_its_accounts_and_writes_nothing() {
    let (mut d, nvdax) = nvdax_desk();
    d.at_fetch();
    let ix = d.view_ix();
    // Read-only: no signer, no writable account.
    assert!(ix.accounts.iter().all(|m| !m.is_signer && !m.is_writable));
    let watched = [
        client::asset_address(&d.pool(), &nvdax.address),
        MarginKeys::derive(&d.pool(), &d.user).margin_account,
        d.pam.address,
        nvdax.address,
    ];
    let before: Vec<_> = watched
        .iter()
        .map(|k| d.world.account(k).unwrap())
        .collect();
    d.view("positive control");
    let after: Vec<_> = watched
        .iter()
        .map(|k| d.world.account(k).unwrap())
        .collect();
    assert_eq!(before, after, "the view changes no account");

    // The pool's recorded map only.
    let fixture_map = Pubkey::new_unique();
    let account = d.world.account(&d.pam.address).unwrap();
    d.world.set_account(fixture_map, account);
    let mut wrong = d.view_ix();
    wrong.accounts[3].pubkey = fixture_map;
    d.err("another map", wrong, USER, VigilError::PerpAssetMapInvalid);
    // Owned by Phoenix only.
    let mut not_phoenix = d.world.account(&d.pam.address).unwrap();
    not_phoenix.owner = vigil::ID;
    d.world.set_account(d.pam.address, not_phoenix);
    d.err(
        "map not owned by Phoenix",
        d.view_ix(),
        USER,
        VigilError::PerpAssetMapInvalid,
    );
    d.restore_map();
    // A corrupted discriminant.
    d.map[E_DISCRIMINANT_IN_ACCOUNT] ^= 1;
    let (address, lamports, map) = (d.pam.address, d.pam.lamports, d.map.clone());
    d.world.install_pam(address, map, lamports);
    d.err(
        "bad discriminant",
        d.view_ix(),
        USER,
        VigilError::PerpAssetMapInvalid,
    );
    d.restore_map();

    // One (asset, mint) pair per position, in order.
    let mut missing = d.view_ix();
    missing.accounts.truncate(4);
    d.err(
        "no pair",
        missing,
        USER,
        VigilError::ValuationAccountsMismatch,
    );
    let mut extra = d.view_ix();
    extra.accounts.extend(extra.accounts[4..6].to_vec());
    d.err(
        "an extra pair",
        extra,
        USER,
        VigilError::ValuationAccountsMismatch,
    );
    let tsla = load_mint("TSLAx");
    d.list(&tsla, "TSLA");
    let mut swapped = d.view_ix();
    swapped.accounts[4].pubkey = client::asset_address(&d.pool(), &tsla.address);
    d.err("another asset", swapped, USER, VigilError::AssetNotListed);
    let mut wrong_mint = d.view_ix();
    wrong_mint.accounts[5].pubkey = tsla.address;
    d.err(
        "another mint",
        wrong_mint,
        USER,
        VigilError::ValuationAccountsMismatch,
    );
    let mut not_an_asset = d.view_ix();
    not_an_asset.accounts[4].pubkey = d.pool();
    d.err(
        "a pool as asset",
        not_an_asset,
        USER,
        VigilError::AssetNotListed,
    );

    // An asset linked to the right index with another perp's orderbook.
    let spyx = load_mint("SPYx");
    let tsla_book = d.pam.market_pubkey("TSLA");
    let spy_index = d.pam.asset_id("SPY");
    d.list_with(&spyx, spy_index, tsla_book);
    d.deposit(&spyx, 1_000_000_000);
    d.err(
        "orderbook mismatch",
        d.view_ix(),
        USER,
        VigilError::PerpLinkMismatch,
    );
    // An index past the used slots.
    let qqqx = load_mint("QQQx");
    let mut d2 = Desk::new();
    d2.list_with(&qqqx, 1_000, d2.pam.market_pubkey("QQQ"));
    d2.deposit(&qqqx, 1_000_000_000);
    d2.at_fetch();
    d2.err(
        "index out of range",
        d2.view_ix(),
        USER,
        VigilError::PerpEntryInvalid,
    );
}
