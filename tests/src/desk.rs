//! A borrower's world on the fixture exchange, for the health and borrowing
//! scenarios (and the `g0_local`, pre-deploy and pool tests that moved to `borrow`):
//! the exchange set up on Wednesday 2 Dec 2026 15:00 UTC (10:00 ET, `OPEN`),
//! the pool created by the upgrade authority, a lender's USDC lent into it,
//! debt caps opened, the NYSE calendar loaded, the owner's margin account
//! opened, both Phoenix accounts registered and linked.
//!
//! The fixture exchange's map has one oracle write per perp (index 1), so
//! its prices read as stale to Vigil (three fresh writes needed). The desk
//! copies that write into the four other oracle slots at the current slot
//! ([`Desk::freshen_oracles`]) after every warp, and can forge a price on
//! every slot of an entry ([`Desk::set_price`]). Test assets are real mainnet
//! mints listed on a fixture perp (`TSLAx`, multiplier exactly 1.0, on `SOL`
//! at $150), or synthetic legacy mints for the multi-position cases.

use std::collections::BTreeMap;

use phoenix_cpi::{decode_perp_entry, perp_asset_map_slots_used, SPL_TOKEN_PROGRAM_ID};
use solana_account::Account;
use solana_clock::Clock;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::health::{VIEW_HEALTH_HEADER_LEN, VIEW_HEALTH_POSITION_LEN, VIEW_HEALTH_VERSION};
use vigil::sessions::{days_from_civil, SECONDS_PER_DAY};
use vigil::state::{
    AssetClass, HedgeParams, LendingParams, MarginAccount, PerpLink, Pool, ValuationKind,
    WeightPair, WeightRow, WeightTable,
};
use vigil::ListAssetParams;

use crate::calendar_data::nyse_calendar;
use crate::client::{self, MarginKeys, PoolKeys};
use crate::harness::{
    associated_token_address, create_ata_idempotent, program_compute_units, World,
};
use crate::mints::{load_mint, MintFixture};

pub const USDC: u64 = 1_000_000;
/// Wednesday 2 Dec 2026, 15:00 UTC = 10:00 ET: `OPEN`.
pub const T0: i64 = 1_796_223_600;
/// Byte offset of the deposit cooldown (u64, slots) in Phoenix's global
/// configuration (pinned against the SDK's decoder in [`Desk::set_deposit_cooldown`]).
pub const GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET: usize = 512;
/// Byte offset of the withdrawal fee (u64 quote lots) in Phoenix's withdraw
/// queue header (pinned against the SDK's decoder in [`Desk::set_withdrawal_fee`]).
pub const WITHDRAW_QUEUE_FEE_OFFSET: usize = 64;
/// Entry-relative offsets of a perp entry's mark and oracle writes.
const E_MARK_SLOT: usize = 32;
const E_SPOT: usize = 48;

/// Seconds since the epoch of `y-m-d h:min` UTC.
pub fn utc(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
    days_from_civil(y, m, d) * SECONDS_PER_DAY + h * 3_600 + min * 60
}

/// The weight table of the tests: row r (OPEN 0 .. EVENT 4), tier t:
/// initial `8000 − 1000 r − 500 t`, maintenance +500; hedged 9,500 / 9,800;
/// thresholds $100k and $1M.
pub fn weight_table() -> WeightTable {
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

/// The hedge parameters of the tests: `hedge_margin` (initial / maintenance)
/// 15% / 10% on the weekday rows, 20% / 19% on `WEEKEND` (a narrow band, so
/// a 1% rally needs a top-up), 30% / 25% on `EVENT`; slippage cap 1%, no
/// fee, liquidation bonus 1.5%.
pub fn hedge_params() -> HedgeParams {
    let cell = |initial, maintenance| WeightPair {
        initial,
        maintenance,
    };
    HedgeParams {
        margin_bps: [
            cell(1_500, 1_000),
            cell(1_500, 1_000),
            cell(1_500, 1_000),
            cell(2_000, 1_900),
            cell(3_000, 2_500),
        ],
        max_slippage_bps: 100,
        rebalance_fee_bps: 0,
        liq_bonus_bps: 150,
    }
}

/// A synthetic legacy SPL mint (`decimals`, initialized, no authority).
pub fn synthetic_mint(name: &str, seed: u8, decimals: u8) -> MintFixture {
    let mut data = vec![0u8; 82];
    data[44] = decimals;
    data[45] = 1;
    MintFixture {
        name: name.to_string(),
        address: Pubkey::new_from_array([seed; 32]),
        owner: SPL_TOKEN_PROGRAM_ID,
        lamports: 1_461_600,
        data,
        slot: 0,
    }
}

/// One position of `view_health`'s answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthPos {
    pub mint: Pubkey,
    pub amount: u64,
    pub multiplier: u64,
    pub price_init: u64,
    pub price_maint: u64,
    pub value_init: u64,
    pub value: u64,
    pub credit_init: u64,
    pub credit_maint: u64,
    pub hedged_init: u64,
    pub hedged_maint: u64,
    pub flags: u16,
    /// Byte 114 bit 0: the hedge exceeds the owner's floor; only the floor's
    /// share of the value earned relief in `credit_init` (rule of 3 Dec).
    pub relief_capped: bool,
}

/// `view_health`'s answer, decoded by the documented layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthView {
    pub flags: u16,
    pub session: u8,
    pub next_session: u8,
    pub session_override: u8,
    pub initial_ok: bool,
    pub healthy: bool,
    pub linked: bool,
    /// Status bit 3: some position's hedge relief was capped at its floor.
    pub relief_capped: bool,
    pub ts: i64,
    pub slot: u64,
    pub credit_init: u64,
    pub credit_maint: u64,
    pub equity: i64,
    pub debt: u64,
    pub initial_excess: i64,
    pub positions: Vec<HealthPos>,
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().expect("8 bytes"))
}

/// Decode `view_health`'s return data, checking its length and reserved bytes.
pub fn decode_health(data: &[u8]) -> HealthView {
    assert_eq!(data[0], VIEW_HEALTH_VERSION, "view_health version");
    let count = usize::from(data[1]);
    assert_eq!(
        data.len(),
        VIEW_HEALTH_HEADER_LEN + count * VIEW_HEALTH_POSITION_LEN,
        "view_health length"
    );
    assert_eq!(data[7] & !0b1111, 0, "reserved status bits");
    let positions = (0..count)
        .map(|i| {
            let p = &data[VIEW_HEALTH_HEADER_LEN + i * VIEW_HEALTH_POSITION_LEN..]
                [..VIEW_HEALTH_POSITION_LEN];
            assert_eq!(p[114] & !1, 0, "reserved bits of the position byte 114");
            assert_eq!(&p[115..120], &[0; 5], "reserved position bytes");
            HealthPos {
                mint: Pubkey::new_from_array(p[..32].try_into().expect("32 bytes")),
                amount: u64_at(p, 32),
                multiplier: u64_at(p, 40),
                price_init: u64_at(p, 48),
                price_maint: u64_at(p, 56),
                value_init: u64_at(p, 64),
                value: u64_at(p, 72),
                credit_init: u64_at(p, 80),
                credit_maint: u64_at(p, 88),
                hedged_init: u64_at(p, 96),
                hedged_maint: u64_at(p, 104),
                flags: u16::from_le_bytes([p[112], p[113]]),
                relief_capped: p[114] & 1 != 0,
            }
        })
        .collect();
    HealthView {
        flags: u16::from_le_bytes([data[2], data[3]]),
        session: data[4],
        next_session: data[5],
        session_override: data[6],
        initial_ok: data[7] & 1 != 0,
        healthy: data[7] & 2 != 0,
        linked: data[7] & 4 != 0,
        relief_capped: data[7] & 8 != 0,
        ts: u64_at(data, 8) as i64,
        slot: u64_at(data, 16),
        credit_init: u64_at(data, 24),
        credit_maint: u64_at(data, 32),
        equity: u64_at(data, 40) as i64,
        debt: u64_at(data, 48),
        initial_excess: u64_at(data, 56) as i64,
        positions,
    }
}

/// Five fresh oracle writes on every entry of the fixture map: the
/// fixture's own write (oracle 1) copied into oracles 0, 2, 3, 4 at the
/// current slot, or, for an entry in `prices`, that price on the mark and
/// all five. Asserts that the program's decoder then sees three fresh writes.
pub fn freshen_oracles(world: &mut World, prices: &BTreeMap<u32, u64>) {
    let slot = world.slot();
    let address = world.perp_asset_map;
    let mut account = world.account(&address).expect("perp asset map");
    let data = &mut account.data;
    let used = perp_asset_map_slots_used(data).expect("fixture map");
    for i in 0..used {
        let start = phoenix_cpi::PERP_ASSET_MAP_HEADER_LEN
            + i as usize * phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN;
        let e = &mut data[start..start + phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN];
        let own = u64::from_le_bytes(e[E_SPOT + 24..E_SPOT + 32].try_into().expect("8 bytes"));
        let forged = prices.get(&i).copied();
        let ticks = forged.unwrap_or(own);
        for k in 0..5 {
            if k == 1 && forged.is_none() {
                continue;
            }
            e[E_SPOT + 16 * k..E_SPOT + 16 * k + 8].copy_from_slice(&slot.to_le_bytes());
            e[E_SPOT + 16 * k + 8..E_SPOT + 16 * k + 16].copy_from_slice(&ticks.to_le_bytes());
        }
        if forged.is_some() {
            e[E_MARK_SLOT..E_MARK_SLOT + 8].copy_from_slice(&slot.to_le_bytes());
            e[E_MARK_SLOT + 8..E_MARK_SLOT + 16].copy_from_slice(&ticks.to_le_bytes());
        }
    }
    world.set_account(address, account);
    let map = world.account_data(&address);
    for i in 0..perp_asset_map_slots_used(&map).expect("fixture map") {
        let e = decode_perp_entry(&map, i).expect("fixture entry");
        let fresh = e
            .spot
            .iter()
            .filter(|p| p.ticks != 0 && p.slot <= slot && slot - p.slot <= 50)
            .count();
        assert!(fresh >= 3, "entry {i}: {fresh} fresh oracle writes");
    }
}

/// Phoenix's deposit cooldown in slots (the fixture's is 150, mainnet's 0),
/// written at its offset and read back through the SDK's decoder.
pub fn set_deposit_cooldown(world: &mut World, slots: u64) {
    let key = phoenix_cpi::PHOENIX_GLOBAL_CONFIG;
    let mut account = world.account(&key).expect("global config");
    account.data[GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET..GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET + 8]
        .copy_from_slice(&slots.to_le_bytes());
    world.set_account(key, account);
    let data = world.account_data(&key);
    let sdk = phoenix_rise_accounts::global_config::GlobalConfig::try_from_account_bytes(&data)
        .expect("SDK decodes the global config");
    assert_eq!(sdk.deposit_cooldown_period_in_slots(), slots);
}

/// The signer seeds of the desk's actors.
pub struct Seeds {
    pub admin: &'static str,
    pub user: &'static str,
    pub lender: &'static str,
    pub registrar: &'static str,
    /// A third party that calls `rebalance_hedge` (a keeper).
    pub keeper: &'static str,
}

pub const SEEDS: Seeds = Seeds {
    admin: "desk-admin",
    user: "desk-user",
    lender: "desk-lender",
    registrar: "desk-registrar",
    keeper: "desk-keeper",
};

/// The desk.
pub struct Desk {
    pub world: World,
    pub admin: Pubkey,
    pub user: Pubkey,
    pub lender: Pubkey,
    pub registrar: Pubkey,
    pub keeper: Pubkey,
    pub pool: PoolKeys,
    pub keys: MarginKeys,
    /// The owner's and the lender's USDC accounts (associated token accounts).
    pub user_usdc: Pubkey,
    pub lender_usdc: Pubkey,
    pub keeper_usdc: Pubkey,
    /// Deposited mints, in the margin account's slot order.
    pub held: Vec<Pubkey>,
    /// Forged prices (entry index → ticks), re-applied after every warp.
    pub prices: BTreeMap<u32, u64>,
    pub cu: Vec<(String, u64)>,
}

impl Desk {
    /// Pool with `lent` USDC lent by the lender, caps opened to 1M USDC,
    /// calendar, margin account opened and linked (no collateral yet).
    pub fn new(lent: u64) -> Self {
        Self::new_at(T0, lent)
    }

    pub fn new_at(start: i64, lent: u64) -> Self {
        Self::build(start, lent, true)
    }

    /// As [`Desk::new_at`]; with `link` false the two Phoenix accounts are
    /// neither registered nor linked (the `g0_local` tests do it step by step).
    pub fn build(start: i64, lent: u64, link: bool) -> Self {
        let mut world = World::with_vigil_at(start);
        let admin = world.add_signer(SEEDS.admin, 100_000_000_000);
        let user = world.add_signer(SEEDS.user, 100_000_000_000);
        let lender = world.add_signer(SEEDS.lender, 100_000_000_000);
        let registrar = world.add_signer(SEEDS.registrar, 100_000_000_000);
        let keeper = world.add_signer(SEEDS.keeper, 100_000_000_000);
        world.set_vigil_upgrade_authority(Some(admin));
        let pool = PoolKeys::derive(&world.usdc_mint);
        let keys = MarginKeys::derive(&pool.pool, &user);
        let usdc_mint = world.usdc_mint;
        let mut d = Self {
            user_usdc: associated_token_address(&user, &usdc_mint),
            lender_usdc: associated_token_address(&lender, &usdc_mint),
            keeper_usdc: associated_token_address(&keeper, &usdc_mint),
            world,
            admin,
            user,
            lender,
            registrar,
            keeper,
            pool,
            keys,
            held: Vec::new(),
            prices: BTreeMap::new(),
            cu: Vec::new(),
        };
        d.ok(
            "init_pool",
            client::init_pool(&d.world, &admin),
            SEEDS.admin,
        );
        d.ok(
            "init_calendar",
            client::init_calendar(&d.world, &admin, &nyse_calendar()),
            SEEDS.admin,
        );
        let params = LendingParams {
            max_total_lent: 1_000_000 * USDC,
            max_total_debt: 1_000_000 * USDC,
            max_debt_per_account: 1_000_000 * USDC,
            ..d.pool_state().lending
        };
        d.ok(
            "set_lending_params",
            client::set_lending_params(&d.world, &admin, params),
            SEEDS.admin,
        );
        d.world.send_ok(
            "keeper USDC account",
            vec![create_ata_idempotent(&keeper, &keeper, &usdc_mint)],
            SEEDS.keeper,
        );
        for (who, seed) in [(user, SEEDS.user), (lender, SEEDS.lender)] {
            d.ok(
                "allow_owner",
                client::allow_owner(&d.world, &admin, &who),
                SEEDS.admin,
            );
            d.world.send_ok(
                "USDC account",
                vec![create_ata_idempotent(&who, &who, &usdc_mint)],
                seed,
            );
        }
        if lent > 0 {
            d.world.mint_usdc(d.lender_usdc, lent);
            let lend = client::lend(&d.world, &lender, &d.lender_usdc, lent);
            d.ok("lend", lend, SEEDS.lender);
        }
        d.ok(
            "open_margin_account",
            client::open_margin_account(&d.world, &user),
            SEEDS.user,
        );
        if link {
            for (authority, trader) in [
                (keys.trade_authority, keys.trade_trader),
                (keys.hedge_authority, keys.hedge_trader),
            ] {
                let register =
                    phoenix_cpi::ix::register_trader(&registrar, &authority, &trader, 128, 0, 0, 0);
                d.world
                    .send_ok("RegisterTrader", vec![register], SEEDS.registrar);
            }
            d.ok(
                "link_phoenix",
                client::link_phoenix(&d.world, &user),
                SEEDS.user,
            );
        }
        d.freshen_oracles();
        d
    }

    /// Send one instruction, require success, record and return its Vigil CU.
    pub fn ok(&mut self, label: &str, ix: Instruction, signer: &str) -> u64 {
        let meta = self.world.send_ok(label, vec![ix], signer);
        let cu = program_compute_units(&meta.logs, &vigil::ID);
        self.cu.push((label.to_string(), cu));
        cu
    }

    pub fn pool_state(&self) -> Pool {
        client::read_account(&self.world, &self.pool.pool)
    }

    pub fn margin_state(&self) -> MarginAccount {
        client::read_account(&self.world, &self.keys.margin_account)
    }

    /// Cash collateral of a trader account, quote lots.
    pub fn collateral(&self, trader: &Pubkey) -> i64 {
        self.world.trader(trader).quote_lot_collateral
    }

    pub fn now(&self) -> i64 {
        self.world.ctx.svm.get_sysvar::<Clock>().unix_timestamp
    }

    /// Move the Clock's unix time (the slot is unchanged).
    pub fn set_time(&mut self, unix_timestamp: i64) {
        let mut clock: Clock = self.world.ctx.svm.get_sysvar();
        clock.unix_timestamp = unix_timestamp;
        self.world.ctx.svm.set_sysvar(&clock);
    }

    /// Advance the slot (Phoenix refreshes its prices), then freshen ours.
    pub fn warp_by(&mut self, slots: u64) {
        self.world.warp_by(slots);
        self.freshen_oracles();
    }

    /// Move the SOL market to `ticks`: the forged oracle price
    /// ([`Desk::set_price`]) and the fixture's maker levels, cancelled and
    /// placed again around the new price (bids 40 and 50 SOL at $0.50 and
    /// $1 below, asks the same above, as the fixture places them around
    /// $150), so the book follows the price as it does on mainnet. A forged
    /// oracle alone leaves the makers at $150, and the fixture's spline holds
    /// no liquidity of its own (`tests/recovery.rs`).
    pub fn move_price(&mut self, symbol: &str, ticks: u64) {
        assert_eq!(symbol, "SOL", "maker levels are written for SOL only");
        // Phoenix's own oracle state first (its mark keeps components the
        // forged bytes do not reach), then the forged writes on top.
        let usd = ticks as f64 / 1_000.0;
        self.world.ctx.update_oracle_prices(&[
            phoenix_rise_litesvm_test::FixtureOraclePriceUpdate::mark_and_spot_usd(symbol, usd),
        ]);
        self.set_price(symbol, Some(ticks));
        let maker = self.world.ctx.actor_pubkey("orderbookTrader");
        let trader = self.world.ctx.actor_trader("orderbookTrader");
        let m = self.world.market(symbol);
        let cancel = phoenix_cpi::ix::cancel_all(
            &maker,
            &trader,
            &self.world.perp_asset_map,
            self.world.trader_index.index(),
            &m.orderbook,
            &m.spline_collection,
        );
        let mut ixs = vec![cancel];
        for (offset, lots) in [(500u64, 4_000u64), (1_000, 5_000)] {
            for (bid, price) in [(true, ticks - offset), (false, ticks + offset)] {
                ixs.push(maker_level(self, &maker, &trader, symbol, bid, price, lots));
            }
        }
        self.world
            .send_ok("maker levels moved", ixs, "orderbook-trader");
        // Phoenix rewrote the mark while placing the levels: forge it again.
        self.freshen_oracles();
    }

    /// Entry index of a fixture perp by symbol.
    pub fn entry_index(&self, symbol: &str) -> u32 {
        let map = self.world.account_data(&self.world.perp_asset_map);
        let used = perp_asset_map_slots_used(&map).expect("fixture map");
        (0..used)
            .find(|&i| {
                decode_perp_entry(&map, i)
                    .map(|e| e.symbol_str() == symbol.as_bytes())
                    .unwrap_or(false)
            })
            .unwrap_or_else(|| panic!("no perp {symbol} in the fixture map"))
    }

    fn edit_map(&mut self, f: impl FnOnce(&mut Vec<u8>)) {
        let address = self.world.perp_asset_map;
        let mut account = self.world.account(&address).expect("perp asset map");
        f(&mut account.data);
        self.world.set_account(address, account);
    }

    /// Five fresh oracle writes on every entry ([`freshen_oracles`]).
    pub fn freshen_oracles(&mut self) {
        let prices = self.prices.clone();
        freshen_oracles(&mut self.world, &prices);
    }

    /// Forge the mark and all five oracle writes of `symbol` to `ticks`
    /// (`None`: back to the fixture's own price).
    pub fn set_price(&mut self, symbol: &str, ticks: Option<u64>) {
        let index = self.entry_index(symbol);
        match ticks {
            Some(t) => {
                self.prices.insert(index, t);
            }
            None => {
                self.prices.remove(&index);
                self.world.refresh_prices();
            }
        }
        self.freshen_oracles();
    }

    /// Rewrite one entry of the map (staleness, flags, ...).
    pub fn forge_entry(&mut self, symbol: &str, f: impl FnOnce(&mut [u8])) {
        let index = self.entry_index(symbol) as usize;
        self.edit_map(|data| {
            let start = phoenix_cpi::PERP_ASSET_MAP_HEADER_LEN
                + index * phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN;
            f(&mut data[start..start + phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN]);
        });
    }

    /// Phoenix's deposit cooldown in slots ([`set_deposit_cooldown`]).
    pub fn set_deposit_cooldown(&mut self, slots: u64) {
        set_deposit_cooldown(&mut self.world, slots);
    }

    /// Phoenix's withdrawal fee in quote lots (the fixture's is 0, mainnet's 500,000).
    pub fn set_withdrawal_fee(&mut self, quote_lots: u64) {
        let key = self.world.withdraw_queue;
        let mut account = self.world.account(&key).expect("withdraw queue");
        account.data[WITHDRAW_QUEUE_FEE_OFFSET..WITHDRAW_QUEUE_FEE_OFFSET + 8]
            .copy_from_slice(&quote_lots.to_le_bytes());
        self.world.set_account(key, account);
        let data = self.world.account_data(&key);
        let sdk =
            phoenix_rise_accounts::withdraw_queue::WithdrawQueueHeader::try_from_account_bytes(
                &data,
            )
            .expect("SDK decodes the withdraw queue header");
        assert_eq!(sdk.withdrawal_fee().as_inner(), quote_lots);
    }

    /// List `mint` on the fixture perp `symbol` with [`weight_table`].
    pub fn list(&mut self, mint: &MintFixture, symbol: &str) {
        self.world.install_mint(mint);
        let index = self.entry_index(symbol);
        let market = self.world.market(symbol);
        let params = ListAssetParams {
            class: AssetClass::Stock,
            issuer_id: 1,
            valuation: ValuationKind::PhoenixIndex {
                perp_asset_index: index,
            },
            perp: PerpLink {
                perp_asset_index: index,
                orderbook: market.orderbook,
                spline_collection: market.spline_collection,
            },
            cap_raw: u64::MAX,
        };
        let admin = self.admin;
        self.ok(
            &format!("list_asset {}", mint.name),
            client::list_asset(&self.world, &admin, &mint.address, params),
            SEEDS.admin,
        );
        self.ok(
            "set_weight_table",
            client::set_weight_table(
                &self.world,
                &admin,
                &mint.address,
                weight_table(),
                1,
                [3; 32],
                hedge_params(),
            ),
            SEEDS.admin,
        );
    }

    /// `TSLAx` (Token-2022, multiplier exactly 1.0, 8 decimals) listed on `SOL`.
    pub fn list_tslax(&mut self) -> MintFixture {
        let mint = load_mint("TSLAx");
        self.list(&mint, "SOL");
        mint
    }

    /// Give the owner `amount` raw tokens of `mint` and deposit them.
    pub fn deposit(&mut self, mint: &MintFixture, amount: u64) {
        let user = self.user;
        let ata = crate::mints::associated_token_address_for(&user, &mint.address, &mint.owner);
        let source = if self.world.account(&ata).is_some() {
            let held = self.world.token_amount(&ata);
            self.world.set_token_amount(&ata, held + amount);
            ata
        } else {
            self.world
                .forge_token_balance(SEEDS.user, &user, &user, mint, amount)
        };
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
            SEEDS.user,
        );
        if !self.held.contains(&mint.address) {
            self.held.push(mint.address);
        }
    }

    /// The owner's token account of `mint`.
    pub fn user_token(&self, mint: &MintFixture) -> Pubkey {
        crate::mints::associated_token_address_for(&self.user, &mint.address, &mint.owner)
    }

    pub fn borrow_ix(&self, amount: u64) -> Instruction {
        client::borrow(&self.world, &self.user, &self.held, amount)
    }

    pub fn repay_ix(&self, amount: u64, source: vigil::RepaySource) -> Instruction {
        client::repay(&self.world, &self.user, &self.user_usdc, amount, source)
    }

    pub fn withdraw_from_trade_ix(&self, amount: u64) -> Instruction {
        client::withdraw_from_trade(&self.world, &self.user, &self.user_usdc, &self.held, amount)
    }

    /// `rebalance_hedge` of the owner's position of `mint`, sent by the keeper.
    pub fn rebalance_ix(&self, mint: &Pubkey) -> Instruction {
        client::rebalance_hedge(
            &self.world,
            &self.keeper,
            &self.keeper_usdc,
            &self.user,
            mint,
            &self.held,
        )
    }

    /// `sweep` of the owner's margin account, sent by the keeper; with
    /// `market`, that fixture market's entry and accounts (step B).
    pub fn sweep_ix(&self, market: Option<&str>) -> Instruction {
        let market = market.map(|symbol| (self.entry_index(symbol), self.world.market(symbol)));
        client::sweep(&self.world, &self.keeper, &self.user, &self.held, market)
    }

    /// `restore_delegate`, signed by the owner.
    pub fn restore_ix(&self) -> Instruction {
        client::restore_delegate(&self.world, &self.user, &self.held)
    }

    /// The keeper's token account of `mint` (created empty on first use).
    pub fn keeper_token(&mut self, mint: &MintFixture) -> Pubkey {
        let keeper = self.keeper;
        let ata = crate::mints::associated_token_address_for(&keeper, &mint.address, &mint.owner);
        if self.world.account(&ata).is_none() {
            self.world
                .forge_token_balance(SEEDS.keeper, &keeper, &keeper, mint, 0);
        }
        ata
    }

    /// `liquidate(repay)` of the owner's position of `mint`, by the keeper
    /// (USDC from `keeper_usdc`, collateral into its account of `mint`).
    pub fn liquidate_ix(&mut self, mint: &MintFixture, repay: u64) -> Instruction {
        let collateral = self.keeper_token(mint);
        client::liquidate(
            &self.world,
            &self.keeper,
            &self.keeper_usdc,
            &collateral,
            &self.user,
            &mint.address,
            &mint.owner,
            &self.held,
            repay,
        )
    }

    /// `set_hedge_floor` of the owner's position of `mint`.
    pub fn floor_ix(&self, mint: &Pubkey, floor_bps: u16) -> Instruction {
        client::set_hedge_floor(&self.world, &self.user, mint, floor_bps)
    }

    /// The short of the hedge account on perp entry `asset_id`, base lots
    /// (positive), read with the SDK's decoder.
    pub fn short_lots(&self, asset_id: u32) -> u64 {
        self.world
            .open_positions(&self.keys.hedge_trader)
            .into_iter()
            .find(|(id, _)| *id == u64::from(asset_id))
            .map_or(0, |(_, base)| u64::try_from(-base.min(0)).expect("short"))
    }

    pub fn view_ix(&self, session_override: Option<u8>) -> Instruction {
        client::view_health(&self.world, &self.user, &self.held, session_override)
    }

    /// `view_health` as a transaction; returns the decoded answer and its CU.
    pub fn view(&mut self, session_override: Option<u8>) -> (HealthView, u64) {
        let ix = self.view_ix(session_override);
        // A budget first (eight positions and a hedge exceed the default
        // 200,000 units); the view stays last, so its return data is the
        // transaction's.
        let meta = self.world.send_ok(
            "view_health",
            vec![crate::harness::compute_unit_limit(1_400_000), ix],
            SEEDS.user,
        );
        assert_eq!(
            meta.return_data.program_id,
            vigil::ID,
            "view_health return data program"
        );
        (
            decode_health(&meta.return_data.data),
            program_compute_units(&meta.logs, &vigil::ID),
        )
    }

    pub fn health(&mut self) -> HealthView {
        self.view(None).0
    }

    /// Mint `amount` USDC to the owner's wallet.
    pub fn fund_user(&mut self, amount: u64) {
        let ata = self.user_usdc;
        self.world.mint_usdc(ata, amount);
    }

    /// Raw account bytes, for exact before/after comparisons.
    pub fn snapshot(&self, keys: &[Pubkey]) -> Vec<Option<Account>> {
        keys.iter().map(|k| self.world.account(k)).collect()
    }
}

/// A resting limit order of `trader` (signed by `signer`) on `symbol`.
fn maker_level(
    d: &Desk,
    signer: &Pubkey,
    trader: &Pubkey,
    symbol: &str,
    bid: bool,
    ticks: u64,
    lots: u64,
) -> Instruction {
    use phoenix_rise_ix::limit_order::{create_place_limit_order_ix, LimitOrderParams};
    use phoenix_rise_ix::types::Side;
    let m = d.world.market(symbol);
    let params = LimitOrderParams::builder()
        .trader(*signer)
        .trader_account(*trader)
        .perp_asset_map(d.world.perp_asset_map)
        .orderbook(m.orderbook)
        .spline_collection(m.spline_collection)
        .global_trader_index(d.world.trader_index.global_trader_index.clone())
        .active_trader_buffer(d.world.trader_index.active_trader_buffer.clone())
        .side(if bid { Side::Bid } else { Side::Ask })
        .price_in_ticks(ticks)
        .num_base_lots(lots)
        .symbol(symbol)
        .build()
        .expect("limit order params");
    create_place_limit_order_ix(params)
        .expect("limit order")
        .into()
}
