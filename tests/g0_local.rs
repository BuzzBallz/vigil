//! G0, local half. G0 was the project's first check, that a program-derived
//! address can own and fund a Phoenix trader account. Here the Vigil program,
//! compiled to SBF, owns two Phoenix trader accounts through PDAs and operates them by CPI, on LiteSVM against
//! the mainnet Phoenix binaries.
//!
//! `g0_scenario` walks steps a to g of the check in order and asserts each one.
//! The other tests isolate the negative cases of `link_phoenix` and the admin
//! restriction, each next to a positive control.
//!
//! Two things are produced with `set_account` because no instruction can
//! produce them here: a trader account whose swap-protection bit is cleared
//! (only the authority can clear it, and Vigil never does), and a trader
//! account Phoenix has not activated (the fixture exchange is not gated).
//!
//! Vigil is loaded as mainnet deploys it (upgradeable loader); the admin of
//! these tests is written into its ProgramData as upgrade authority, since
//! only the upgrade authority may call `init_pool` (decision of 2 Dec,
//! `docs/g0-predeploy.md`).
//!
//! Since the health slice the pool's USDC is lent, not minted
//! into its account, the owner borrows (`borrow`, against 100 TSLAx listed on
//! the fixture's SOL perp) instead of the admin funding (`fund_trade`), and
//! the cash comes back by `repay` from the trading account instead of
//! `defund`. Since the hedging slice the hedge is opened and released by the
//! permissionless `rebalance_hedge` (the owner's carry floor sets its size;
//! the margin arrives by direct deposit and comes back by the hedge
//! account's own withdrawal), not by the admin's `move_to_hedge`,
//! `hedge_order` and `move_from_hedge`.

use phoenix_cpi::ix::{IocOrder, Side, TraderIndex};
use phoenix_cpi::{
    PHOENIX_PROGRAM_ID, PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP, SPL_TOKEN_PROGRAM_ID,
};
use phoenix_rise_ix::prelude as px;
use solana_account::Account;
use solana_instruction::error::InstructionError;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use vigil::error::VigilError;
use vigil::state::{MarginAccount, Pool};
use vigil::RepaySource;
use vigil_tests::client::{self, error_code, MarginKeys, PoolKeys};
use vigil_tests::desk::{self, Desk, SEEDS, T0};
use vigil_tests::harness::{
    assert_custom_error, assert_instruction_error, associated_token_address, create_ata_idempotent,
    program_compute_units, World,
};

const ADMIN: &str = SEEDS.admin;
const USER: &str = SEEDS.user;
const REGISTRAR: &str = SEEDS.registrar;
const OUTSIDER: &str = "vigil-outsider";
/// 100 TSLAx (8 decimals) at $150: $15,000 of collateral, $12,000 of initial credit.
const COLLATERAL: u64 = 100 * 100_000_000;

const USDC: u64 = 1_000_000;
const POOL_DEPOSIT: u64 = 10_000 * USDC;
const FUND_AMOUNT: u64 = 5_000 * USDC;
/// 0.01 BTC on the fixture's BTC market (4 base-lot decimals).
const USER_LOTS: u64 = 100;
/// The owner's carry floor: 10% of the $15,000 of TSLAx, a 10 SOL short
/// (1,000 lots of the SOL perp the asset is linked to).
const FLOOR_BPS: u16 = 1_000;
const HEDGE_LOTS: u64 = 1_000;
/// The fixture exchange's deposit cooldown, in slots (0 on mainnet).
const FIXTURE_DEPOSIT_COOLDOWN_SLOTS: u64 = 150;
/// Phoenix `WithdrawDepositCooldownActive`.
const PHOENIX_DEPOSIT_COOLDOWN_ACTIVE: u32 = 37_123;

// Offsets inside a trader account, used only to forge the negative cases.
const OFFSET_KEY: usize = 24;
const OFFSET_AUTHORITY: usize = 56;
const OFFSET_FLAGS: usize = 96;
const OFFSET_MAX_POSITIONS: usize = 112;
const OFFSET_PREFERENCE_BITS: usize = 116;
const OFFSET_POSITION_AUTHORITY: usize = 120;
const OFFSET_SUBACCOUNT_INDEX: usize = 155;
/// Phoenix `MarginInsufficientCollateral`.
const PHOENIX_INSUFFICIENT_COLLATERAL: u32 = 20_484;
/// Anchor `ConstraintTokenMint`.
const ANCHOR_CONSTRAINT_TOKEN_MINT: u32 = 2014;
/// Anchor `ConstraintSeeds`.
const ANCHOR_CONSTRAINT_SEEDS: u32 = 2006;

struct Actors {
    admin: Pubkey,
    user: Pubkey,
    registrar: Pubkey,
    outsider: Pubkey,
}

struct Setup {
    world: World,
    actors: Actors,
    pool: PoolKeys,
    keys: MarginKeys,
    /// The collateral mint (TSLAx) and the owner's USDC account.
    tsla: Pubkey,
    user_usdc: Pubkey,
    cu: Vec<(String, u64)>,
}

/// The outsider's USDC account (the rebalance fee's destination; the
/// fee is 0 on the desk's assets).
fn outsider_usdc(s: &Setup) -> Pubkey {
    associated_token_address(&s.actors.outsider, &s.world.usdc_mint)
}

impl Setup {
    /// The exchange set up at `desk::T0` (a weekday `OPEN`), the pool lent
    /// `POOL_DEPOSIT` USDC by a lender, the calendar loaded, the margin
    /// account opened with 100 TSLAx of collateral. Nothing registered on
    /// Phoenix yet.
    fn new() -> Self {
        let mut d = Desk::build(T0, POOL_DEPOSIT, false);
        let tsla = d.list_tslax();
        d.deposit(&tsla, COLLATERAL);
        let cu = std::mem::take(&mut d.cu);
        let Desk {
            mut world,
            admin,
            user,
            registrar,
            pool,
            keys,
            user_usdc,
            ..
        } = d;
        let outsider = world.add_signer(OUTSIDER, 10_000_000_000);
        let usdc = world.usdc_mint;
        world.send_ok(
            "outsider USDC account",
            vec![create_ata_idempotent(&outsider, &outsider, &usdc)],
            OUTSIDER,
        );
        Self {
            world,
            actors: Actors {
                admin,
                user,
                registrar,
                outsider,
            },
            pool,
            keys,
            tsla: tsla.address,
            user_usdc,
            cu,
        }
    }

    fn borrow_ix(&self, amount: u64) -> Instruction {
        client::borrow(&self.world, &self.actors.user, &[self.tsla], amount)
    }

    /// `rebalance_hedge` of the owner's TSLAx position, sent by the outsider.
    fn rebalance_ix(&self) -> Instruction {
        client::rebalance_hedge(
            &self.world,
            &self.actors.outsider,
            &outsider_usdc(self),
            &self.actors.user,
            &self.tsla,
            &[self.tsla],
        )
    }

    fn floor_ix(&self, floor_bps: u16) -> Instruction {
        client::set_hedge_floor(&self.world, &self.actors.user, &self.tsla, floor_bps)
    }

    fn repay_ix(&self, amount: u64, source: RepaySource) -> Instruction {
        client::repay(
            &self.world,
            &self.actors.user,
            &self.user_usdc,
            amount,
            source,
        )
    }

    /// The owner's debt, rounded up, by the pool's pure function.
    fn debt(&self) -> u64 {
        let pool = self.pool_state();
        let mut ledger = pool.ledger;
        let now = self
            .world
            .ctx
            .svm
            .get_sysvar::<solana_clock::Clock>()
            .unix_timestamp;
        vigil::lending::accrue(&mut ledger, &pool.lending, now).expect("accrue");
        u64::try_from(
            ledger
                .debt_of(self.margin_state().debt_shares)
                .expect("debt"),
        )
        .expect("u64")
    }

    /// Entry index of TSLAx's perp (the fixture's SOL) in Phoenix's map.
    fn sol_index(&self) -> u32 {
        let asset: vigil::state::Asset = client::read_account(
            &self.world,
            &client::asset_address(&self.pool.pool, &self.tsla),
        );
        asset.perp.perp_asset_index
    }

    /// Warp, then give the fixture's perps three fresh oracle writes again.
    fn warp_by(&mut self, slots: u64) {
        self.world.warp_by(slots);
        desk::freshen_oracles(&mut self.world, &Default::default());
    }

    /// Send one Vigil instruction alone, require success, record its compute units.
    fn vigil_ok(&mut self, label: &str, instruction: Instruction, signer: &str) -> u64 {
        let meta = self.world.send_ok(label, vec![instruction], signer);
        let cu = program_compute_units(&meta.logs, &vigil::ID);
        self.cu.push((label.to_string(), cu));
        cu
    }

    /// Step a: both trader accounts registered by a payer that is neither authority.
    fn register_both(&mut self) -> (u64, u64) {
        let registrar = self.actors.registrar;
        let mut units = [0u64; 2];
        for (i, (authority, trader)) in [
            (self.keys.trade_authority, self.keys.trade_trader),
            (self.keys.hedge_authority, self.keys.hedge_trader),
        ]
        .into_iter()
        .enumerate()
        {
            let register =
                phoenix_cpi::ix::register_trader(&registrar, &authority, &trader, 128, 0, 0, 0);
            // The authority is a PDA: it holds no key and signs nothing here.
            assert!(!register.accounts[4].is_signer);
            let meta = self
                .world
                .send_ok("RegisterTrader", vec![register], REGISTRAR);
            units[i] = program_compute_units(&meta.logs, &PHOENIX_PROGRAM_ID);
        }
        (units[0], units[1])
    }

    fn link(&mut self) -> u64 {
        let link = client::link_phoenix(&self.world, &self.actors.user);
        self.vigil_ok("link_phoenix", link, USER)
    }

    fn pool_state(&self) -> Pool {
        client::read_account(&self.world, &self.pool.pool)
    }

    fn margin_state(&self) -> MarginAccount {
        client::read_account(&self.world, &self.keys.margin_account)
    }

    fn collateral(&self, trader: &Pubkey) -> i64 {
        self.world.trader(trader).quote_lot_collateral
    }

    fn btc_order(&self, side: Side, lots: u64, limit_usd: f64, reduce_only: bool) -> IocOrder {
        IocOrder {
            reduce_only,
            min_base_lots_to_fill: lots,
            ..IocOrder::market(side, lots, Some(self.world.price_ticks("BTC", limit_usd)))
        }
    }

    /// Run `body` with one trader account's bytes altered, then restore them.
    fn with_forged_trader<R>(
        &mut self,
        trader: Pubkey,
        forge: impl FnOnce(&mut Account),
        body: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let original = self
            .world
            .account(&trader)
            .expect("the trader account to forge should exist");
        let mut forged = original.clone();
        forge(&mut forged);
        self.world.set_account(trader, forged);
        let out = body(self);
        self.world.set_account(trader, original);
        out
    }

    fn expect_link_error(&mut self, label: &str, trade: Pubkey, hedge: Pubkey, error: VigilError) {
        let link = client::link_phoenix_with(&self.world, &self.actors.user, &trade, &hedge);
        let failed = self.world.send_err(label, vec![link], USER);
        assert_custom_error(label, &failed, 0, error_code(error));
        assert!(
            !self.margin_state().linked,
            "{label}: a rejected link must not link"
        );
    }
}

fn put_u32(account: &mut Account, offset: usize, value: u32) {
    account.data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_u32(account: &Account, offset: usize) -> u32 {
    u32::from_le_bytes(
        account.data[offset..offset + 4]
            .try_into()
            .expect("4 bytes"),
    )
}

// ---------------------------------------------------------------------------
// The G0 scenario
// ---------------------------------------------------------------------------

#[test]
fn g0_scenario() {
    let mut s = Setup::new();
    let (admin, user, outsider) = (s.actors.admin, s.actors.user, s.actors.outsider);
    let keys = s.keys;
    let pool_keys = s.pool;
    let btc = s.world.market("BTC");

    // -- setup facts -------------------------------------------------------
    let pool = s.pool_state();
    assert_eq!(pool.admin, admin);
    assert_eq!(pool.usdc_mint, s.world.usdc_mint);
    assert_eq!(pool.phusd_mint, s.world.phusd_mint);
    assert_eq!(pool.phoenix_global_vault, s.world.phusd_global_vault);
    assert_eq!(pool.perp_asset_map, s.world.perp_asset_map);
    assert_eq!(pool.withdraw_queue, s.world.withdraw_queue);
    assert_eq!(s.world.token_owner(&pool_keys.usdc_vault), pool_keys.pool);
    assert_eq!(
        s.world.token_owner(&pool_keys.phusd_transit),
        pool_keys.pool
    );
    assert_eq!(s.world.token_owner(&keys.trade_phusd), keys.trade_authority);
    assert_eq!(s.world.token_amount(&pool_keys.usdc_vault), POOL_DEPOSIT);
    assert_eq!(s.pool_state().ledger.cash, POOL_DEPOSIT, "lent, so booked");
    let margin = s.margin_state();
    assert_eq!((margin.pool, margin.owner), (pool_keys.pool, user));
    assert!(!margin.linked);
    // The two authorities are PDAs: no account, no key.
    assert!(s.world.account(&keys.trade_authority).is_none());
    assert!(s.world.account(&keys.hedge_authority).is_none());
    assert!(!keys.trade_authority.is_on_curve() && !keys.hedge_authority.is_on_curve());

    // -- a. register both trader accounts, payer != authority --------------
    assert!(s.world.account(&keys.trade_trader).is_none());
    assert!(s.world.account(&keys.hedge_trader).is_none());
    let (cu_register_trade, cu_register_hedge) = s.register_both();
    for (trader, authority) in [
        (keys.trade_trader, keys.trade_authority),
        (keys.hedge_trader, keys.hedge_authority),
    ] {
        let header = s.world.trader(&trader);
        assert_eq!(header.authority, authority);
        assert_eq!(header.key, trader);
        assert_eq!(
            header.position_authority, authority,
            "no delegate after registration"
        );
        assert_eq!((header.pda_index, header.subaccount_index), (0, 0));
        assert_eq!(header.max_positions, 128);
        // We passed preference bits 0; Phoenix set DisablePositionAuthoritySwap itself.
        assert_eq!(
            header.preference_bits,
            PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP
        );
        // The fixture exchange is not gated: a fresh account is already active.
        assert_eq!(header.capability_flags, 0x3e);
        assert_eq!(header.quote_lot_collateral, 0);
    }
    assert_ne!(s.actors.registrar, keys.trade_authority);
    assert_ne!(s.actors.registrar, keys.hedge_authority);

    // -- b. link_phoenix: three rejections, then the link ------------------
    let stranger_trader = s.world.ctx.actor_trader("taker0");
    s.expect_link_error(
        "b: wrong account in the trade slot",
        stranger_trader,
        keys.hedge_trader,
        VigilError::TraderAddressMismatch,
    );
    s.with_forged_trader(
        keys.trade_trader,
        |account| {
            account.data[OFFSET_AUTHORITY..OFFSET_AUTHORITY + 32]
                .copy_from_slice(Pubkey::new_from_array([0x5a; 32]).as_ref())
        },
        |s| {
            s.expect_link_error(
                "b: wrong authority in the trade account",
                keys.trade_trader,
                keys.hedge_trader,
                VigilError::TraderAuthorityMismatch,
            )
        },
    );
    s.with_forged_trader(
        keys.trade_trader,
        |account| {
            let bits = get_u32(account, OFFSET_PREFERENCE_BITS);
            put_u32(
                account,
                OFFSET_PREFERENCE_BITS,
                bits & !PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP,
            );
        },
        |s| {
            assert!(!s
                .world
                .trader(&keys.trade_trader)
                .position_authority_swap_disabled());
            s.expect_link_error(
                "b: swap-protection bit cleared on the trade account",
                keys.trade_trader,
                keys.hedge_trader,
                VigilError::PositionAuthoritySwapEnabled,
            )
        },
    );
    // The forged bytes were restored: the very same accounts now link.
    let cu_link = s.link();
    let trade = s.world.trader(&keys.trade_trader);
    let hedge = s.world.trader(&keys.hedge_trader);
    assert_eq!(
        trade.position_authority, user,
        "the wallet is the delegate of the trade account"
    );
    assert_eq!(
        trade.authority, keys.trade_authority,
        "the PDA stays the authority"
    );
    assert_eq!(
        hedge.position_authority, keys.hedge_authority,
        "the hedge account has no delegate"
    );
    assert!(trade.position_authority_swap_disabled() && hedge.position_authority_swap_disabled());
    let margin = s.margin_state();
    assert!(margin.linked);
    assert_eq!(margin.trade_trader, keys.trade_trader);
    assert_eq!(margin.hedge_trader, keys.hedge_trader);

    // -- c. borrow, then the wallet trades directly on Phoenix ------------
    let ember_vault_start = s.world.token_amount(&phoenix_cpi::EMBER_VAULT);
    // FUND_AMOUNT is half the pool: exactly the 50% borrowing ceiling.
    let fund = s.borrow_ix(FUND_AMOUNT);
    let cu_fund = s.vigil_ok("borrow", fund, USER);
    assert_eq!(s.debt(), FUND_AMOUNT);
    let fund_slot = s.world.slot();
    assert_eq!(
        s.world.token_amount(&pool_keys.usdc_vault),
        POOL_DEPOSIT - FUND_AMOUNT
    );
    assert_eq!(s.collateral(&keys.trade_trader), FUND_AMOUNT as i64);
    assert_eq!(s.collateral(&keys.hedge_trader), 0);
    assert_eq!(s.world.token_amount(&pool_keys.phusd_transit), 0);
    assert_eq!(s.world.token_amount(&keys.trade_phusd), 0);
    assert_eq!(
        s.world.token_amount(&phoenix_cpi::EMBER_VAULT),
        ember_vault_start + FUND_AMOUNT
    );
    assert_eq!(
        s.world.trader(&keys.trade_trader).last_deposit_slot,
        fund_slot
    );
    assert_eq!(s.pool_state().usdc_funded, FUND_AMOUNT);
    assert_eq!(s.margin_state().usdc_funded, FUND_AMOUNT);

    assert!(s.world.open_positions(&keys.trade_trader).is_empty());
    let buy = s.btc_order(Side::Bid, USER_LOTS, 101_000.0, false);
    let direct_buy = s
        .world
        .direct_market_order(&user, &keys.trade_trader, "BTC", &buy);
    assert_eq!(
        direct_buy.program_id, PHOENIX_PROGRAM_ID,
        "top-level Phoenix instruction, no Vigil"
    );
    let meta = s
        .world
        .send_ok("c: delegate market order", vec![direct_buy], USER);
    let cu_delegate_order = program_compute_units(&meta.logs, &PHOENIX_PROGRAM_ID);
    let positions = s.world.open_positions(&keys.trade_trader);
    assert_eq!(positions.len(), 1, "one open position after the fill");
    assert_eq!(
        positions[0].1,
        i128::from(USER_LOTS),
        "long 100 lots: the order filled in full"
    );
    let trade_collateral_after_buy = s.collateral(&keys.trade_trader);
    assert!(
        trade_collateral_after_buy < FUND_AMOUNT as i64,
        "the taker fee was charged"
    );

    // The scenario runs on the fixture's 150-slot deposit cooldown (mainnet:
    // 0). It once made the admin's `move_to_hedge` (deposit into the trading
    // account, then transfer to the hedge account) impossible; the hedge is
    // now funded by a direct deposit into the hedge account (step e), and
    // only the hedge's margin return has to wait (step g).

    // -- d. the delegate cannot withdraw, transfer out, or re-delegate -----
    let user_phusd = associated_token_address(&user, &s.world.phusd_mint);
    let create_ata = create_ata_idempotent(&user, &user, &s.world.phusd_mint);
    s.world
        .send_ok("d: user PhUSD account", vec![create_ata], USER);
    let user_trader = phoenix_cpi::find_trader_account(&user, 0, 0).0;
    let register_user =
        phoenix_cpi::ix::register_trader(&s.actors.registrar, &user, &user_trader, 128, 0, 0, 0);
    s.world.send_ok(
        "d: user's own trader account",
        vec![register_user],
        REGISTRAR,
    );

    let collateral_before_attacks = s.collateral(&keys.trade_trader);
    let index = TraderIndex::HEADERS_ONLY;
    let withdraw_to = |destination: &Pubkey| {
        phoenix_cpi::ix::withdraw_funds(
            &user,
            &keys.trade_trader,
            &s.world.perp_asset_map,
            &s.world.phusd_global_vault,
            destination,
            index,
            &s.world.withdraw_queue,
            USDC,
        )
    };
    let transfer_to = |destination: &Pubkey| {
        phoenix_cpi::ix::transfer_collateral(
            &user,
            &keys.trade_trader,
            destination,
            &s.world.perp_asset_map,
            index,
            None,
            USDC,
        )
    };
    let enable_swaps: Instruction = px::create_update_trader_preference_bits_ix(
        px::UpdateTraderPreferenceBitsParams::builder()
            .trader_wallet(user)
            .trader_account(keys.trade_trader)
            .toggle(
                px::TraderPreferenceToggleTarget::PositionAuthoritySwap,
                true,
            )
            .build()
            .expect("preference params"),
    )
    .expect("preference instruction")
    .into();
    let attacks: Vec<(&str, Instruction)> = vec![
        (
            "d: delegate withdraws to its own PhUSD account",
            withdraw_to(&user_phusd),
        ),
        (
            "d: delegate withdraws to the authority's PhUSD account",
            withdraw_to(&keys.trade_phusd),
        ),
        (
            "d: delegate transfers collateral to its own trader account",
            transfer_to(&user_trader),
        ),
        (
            "d: delegate transfers collateral to a third party",
            transfer_to(&stranger_trader),
        ),
        (
            "d: delegate transfers collateral to the hedge account",
            transfer_to(&keys.hedge_trader),
        ),
        (
            "d: delegate re-delegates to an outsider",
            phoenix_cpi::ix::delegate_trader(&user, &keys.trade_trader, &outsider),
        ),
        (
            "d: delegate opens the position-authority swap gate",
            enable_swaps,
        ),
    ];
    for (label, attack) in attacks {
        let failed = s.world.send_err(label, vec![attack], USER);
        assert_instruction_error(label, &failed, 0, InstructionError::IncorrectAuthority);
    }
    assert_eq!(s.collateral(&keys.trade_trader), collateral_before_attacks);
    assert_eq!(s.world.token_amount(&user_phusd), 0);
    assert_eq!(s.collateral(&user_trader), 0);
    let trade = s.world.trader(&keys.trade_trader);
    assert_eq!(trade.position_authority, user);
    assert!(trade.position_authority_swap_disabled());
    // Positive controls for d are steps e (transfer by the PDA), f (delegate
    // change by the PDA) and g (withdraw by the PDA): the same instructions
    // succeed on the same account when the authority signs.

    // -- e. the owner's carry floor, rebalance_hedge by anyone; the wallet has no rights there
    // Hedge margin is pool money: new debt, deposited straight into the hedge
    // account (pool -> Ember -> the hedge authority's PhUSD account ->
    // Phoenix deposit signed by the hedge PDA), in the same instruction as
    // the order, on the fixture's cooldown; the trading account is untouched.
    let cu_floor = s.vigil_ok("set_hedge_floor", s.floor_ix(FLOOR_BPS), USER);
    assert!(s.world.open_positions(&keys.hedge_trader).is_empty());
    let pool_usdc_before_hedge = s.world.token_amount(&pool_keys.usdc_vault);
    let cu_hedge_open = s.vigil_ok("rebalance_hedge (open short)", s.rebalance_ix(), OUTSIDER);
    let hedge_margin = pool_usdc_before_hedge - s.world.token_amount(&pool_keys.usdc_vault);
    // 15% (the OPEN row's `hedge_margin`) of 1,000 lots at $1.50.
    assert_eq!(hedge_margin, 225 * USDC);
    assert_eq!(s.collateral(&keys.trade_trader), collateral_before_attacks);
    assert_eq!(s.debt(), FUND_AMOUNT + hedge_margin);
    let hedge_phusd = client::hedge_phusd_address(&keys.margin_account);
    assert_eq!(s.world.token_owner(&hedge_phusd), keys.hedge_authority);
    assert_eq!(s.world.token_amount(&hedge_phusd), 0);
    let positions = s.world.open_positions(&keys.hedge_trader);
    assert_eq!(positions.len(), 1);
    assert_eq!(
        positions[0].1,
        -i128::from(HEDGE_LOTS),
        "short 1,000 lots: the CPI order filled"
    );
    let hedge_collateral_after_open = s.collateral(&keys.hedge_trader);
    assert!(
        hedge_collateral_after_open < hedge_margin as i64,
        "taker fee"
    );

    let sol_symbol = "SOL";
    let cover = IocOrder {
        min_base_lots_to_fill: HEDGE_LOTS,
        ..IocOrder::market(
            Side::Bid,
            HEDGE_LOTS,
            Some(s.world.price_ticks(sol_symbol, 151.0)),
        )
    };
    let direct_on_hedge =
        s.world
            .direct_market_order(&user, &keys.hedge_trader, sol_symbol, &cover);
    let failed = s.world.send_err(
        "e: wallet order on the hedge account",
        vec![direct_on_hedge],
        USER,
    );
    assert_instruction_error("e", &failed, 0, InstructionError::IncorrectAuthority);
    assert_eq!(s.world.open_positions(&keys.hedge_trader), positions);
    assert_eq!(
        s.collateral(&keys.hedge_trader),
        hedge_collateral_after_open
    );

    // -- f. the wallet closes its position, then loses its rights ----------
    let close = s.btc_order(Side::Ask, USER_LOTS, 99_000.0, true);
    let direct_close = s
        .world
        .direct_market_order(&user, &keys.trade_trader, "BTC", &close);
    s.world
        .send_ok("f: delegate closes its position", vec![direct_close], USER);
    assert!(s.world.open_positions(&keys.trade_trader).is_empty());
    let trade_collateral_flat = s.collateral(&keys.trade_trader);
    let user_trading_cost = FUND_AMOUNT as i64 - trade_collateral_flat;
    assert!(
        user_trading_cost > 0 && user_trading_cost < 50 * USDC as i64,
        "round trip on 0.01 BTC costs the spread and two taker fees, got {user_trading_cost}"
    );

    // Migrated with the recovery slice: the admin's `revoke_delegate` is gone;
    // the delegate is revoked by `sweep`, which anyone may send once the
    // account would be unhealthy even fully hedged. SOL (TSLAx's perp) gaps
    // to $30 for the call, then comes back.
    let sol_index = s.sol_index();
    desk::freshen_oracles(
        &mut s.world,
        &std::collections::BTreeMap::from([(sol_index, 30_000)]),
    );
    let sweep = client::sweep(&s.world, &s.actors.outsider, &user, &[s.tsla], None);
    let cu_revoke = s.vigil_ok("sweep (opens it: revokes the delegate)", sweep, OUTSIDER);
    s.world.refresh_prices();
    desk::freshen_oracles(&mut s.world, &Default::default());
    assert_eq!(s.margin_state().recovery, vigil::RecoveryState::Sweeping);
    let trade = s.world.trader(&keys.trade_trader);
    assert_eq!(
        trade.position_authority, keys.trade_authority,
        "delegate reset to the PDA"
    );
    assert!(trade.position_authority_swap_disabled());

    let after_revoke = s.btc_order(Side::Bid, USER_LOTS, 101_000.0, false);
    let direct_after_revoke =
        s.world
            .direct_market_order(&user, &keys.trade_trader, "BTC", &after_revoke);
    let failed = s.world.send_err(
        "f: wallet order after the revoke",
        vec![direct_after_revoke],
        USER,
    );
    assert_instruction_error("f", &failed, 0, InstructionError::IncorrectAuthority);
    assert!(s.world.open_positions(&keys.trade_trader).is_empty());
    assert_eq!(s.collateral(&keys.trade_trader), trade_collateral_flat);
    // A revoked owner cannot link itself back.
    let relink = client::link_phoenix(&s.world, &user);
    let failed = s
        .world
        .send_err("f: re-link after the revoke", vec![relink], USER);
    assert_custom_error(
        "f: re-link",
        &failed,
        0,
        error_code(VigilError::AlreadyLinked),
    );

    // -- g. positions closed, defund, balances reconcile -------------------
    // The owner lowers its floor; anyone releases the hedge: a reduce-only
    // buy, then the margin back to the pool by the hedge account's own
    // withdrawal. Within the fixture's 150-slot cooldown of the margin's
    // deposit Phoenix refuses that withdrawal (37123) and the whole release
    // reverts; after it, it goes through.
    s.vigil_ok("set_hedge_floor (0)", s.floor_ix(0), USER);
    let early = s.rebalance_ix();
    let failed = s.world.send_err(
        "g: release within the deposit cooldown",
        vec![early],
        OUTSIDER,
    );
    assert_custom_error("cooldown", &failed, 0, PHOENIX_DEPOSIT_COOLDOWN_ACTIVE);
    assert_eq!(
        s.world.open_positions(&keys.hedge_trader).len(),
        1,
        "the release reverted whole"
    );
    s.warp_by(FIXTURE_DEPOSIT_COOLDOWN_SLOTS + 1);
    let pool_usdc_before_release = s.world.token_amount(&pool_keys.usdc_vault);
    let cu_hedge_close = s.vigil_ok("rebalance_hedge (release)", s.rebalance_ix(), OUTSIDER);
    assert!(s.world.open_positions(&keys.hedge_trader).is_empty());
    let release = s.world.token_amount(&pool_keys.usdc_vault) - pool_usdc_before_release;
    let hedge_collateral_end = s.collateral(&keys.hedge_trader);
    assert_eq!(hedge_collateral_end, 0, "the hedge account holds nothing");
    let hedge_trading_cost = hedge_margin as i64 - release as i64;
    assert!(
        hedge_trading_cost > 0 && hedge_trading_cost < 25 * USDC as i64,
        "round trip on 10 SOL costs the spread and two taker fees, got {hedge_trading_cost}"
    );
    assert_eq!(s.collateral(&keys.trade_trader), trade_collateral_flat);
    assert_eq!(s.debt(), FUND_AMOUNT + hedge_margin - release);

    // The trading account's cash repays the rest it can, from Phoenix to the pool.
    let defund_amount =
        u64::try_from(s.collateral(&keys.trade_trader)).expect("positive collateral");
    let pool_usdc_before_defund = s.world.token_amount(&pool_keys.usdc_vault);
    let defund = s.repay_ix(defund_amount, RepaySource::TradeAccount);
    let cu_defund = s.vigil_ok("repay (trading account)", defund, USER);
    let usdc_returned = s.world.token_amount(&pool_keys.usdc_vault) - pool_usdc_before_defund;
    let withdrawal_fee = defund_amount - usdc_returned;
    assert_eq!(
        withdrawal_fee, 0,
        "the fixture exchange charges no withdrawal fee"
    );
    assert_eq!(s.collateral(&keys.trade_trader), 0);
    assert_eq!(s.world.token_amount(&pool_keys.phusd_transit), 0);
    assert_eq!(s.world.token_amount(&keys.trade_phusd), 0);
    assert_eq!(s.world.token_amount(&user_phusd), 0);
    // What is still owed is exactly what the two accounts spent trading.
    let residual = s.debt();
    assert_eq!(
        residual as i64,
        user_trading_cost + hedge_trading_cost + withdrawal_fee as i64
    );
    // The owner repays it from the wallet.
    s.world.mint_usdc(s.user_usdc, residual);
    let repay = s.repay_ix(residual, RepaySource::Wallet);
    let cu_repay_wallet = s.vigil_ok("repay (wallet)", repay, USER);
    assert_eq!(s.debt(), 0);
    assert_eq!(s.margin_state().debt_shares, 0);
    let pool_usdc_end = s.world.token_amount(&pool_keys.usdc_vault);

    // Every atom of the pool's deposit is accounted for.
    let accounted = pool_usdc_end as i64 - residual as i64
        + s.collateral(&keys.trade_trader)
        + hedge_collateral_end
        + user_trading_cost
        + hedge_trading_cost
        + withdrawal_fee as i64;
    assert_eq!(
        accounted, POOL_DEPOSIT as i64,
        "pool USDC − wallet repayment + Phoenix collateral + trading costs"
    );
    assert_eq!(pool_usdc_end, POOL_DEPOSIT, "the pool is whole again");
    assert_eq!(s.pool_state().ledger.cash, POOL_DEPOSIT);
    // Ember holds exactly the USDC that is still wrapped on our behalf.
    let returned = release + usdc_returned;
    assert_eq!(
        s.world.token_amount(&phoenix_cpi::EMBER_VAULT),
        ember_vault_start + FUND_AMOUNT + hedge_margin - returned
    );
    let pool = s.pool_state();
    let margin = s.margin_state();
    assert_eq!(
        (pool.usdc_funded, pool.usdc_defunded),
        (FUND_AMOUNT + hedge_margin, returned)
    );
    assert_eq!(
        (margin.usdc_funded, margin.usdc_defunded),
        (FUND_AMOUNT + hedge_margin, returned)
    );

    // -- receipt -----------------------------------------------------------
    println!("G0 | step | instruction | signer | result | CU");
    let rows: [(&str, &str, &str, u64); 12] = [
        (
            "a",
            "Phoenix RegisterTrader (trade PDA)",
            "registrar",
            cu_register_trade,
        ),
        (
            "a",
            "Phoenix RegisterTrader (hedge PDA)",
            "registrar",
            cu_register_hedge,
        ),
        ("b", "vigil link_phoenix", "user", cu_link),
        ("c", "vigil borrow (1 position)", "user", cu_fund),
        (
            "c",
            "Phoenix PlaceMarketOrder on trade account",
            "user (delegate)",
            cu_delegate_order,
        ),
        ("e", "vigil set_hedge_floor", "user", cu_floor),
        (
            "e",
            "vigil rebalance_hedge, deposit and open short",
            "outsider",
            cu_hedge_open,
        ),
        ("f", "vigil sweep (step A, revokes)", "outsider", cu_revoke),
        (
            "g",
            "vigil rebalance_hedge, reduce-only close and margin return",
            "outsider",
            cu_hedge_close,
        ),
        ("g", "vigil repay (trading account)", "user", cu_defund),
        ("g", "vigil repay (wallet)", "user", cu_repay_wallet),
        ("-", "vigil init_pool", "admin", s.cu[0].1),
    ];
    for (step, instruction, signer, cu) in rows {
        println!("G0 | {step} | {instruction} | {signer} | ok | {cu}");
    }
    if let Some((_, cu)) =
        s.cu.iter()
            .find(|(label, _)| label == "open_margin_account")
    {
        println!("G0 | - | vigil open_margin_account | user | ok | {cu}");
    }
    // CPI cost grows with the data length of every account handed to the
    // callee, so the fixture's sizes are part of what the CU figures mean.
    let size = |address: &Pubkey| s.world.account_data(address).len();
    println!(
        "G0 | fixture account sizes (bytes) | global config {} | perp asset map {} | \
         global trader index {} | active trader buffer {} | withdraw queue {} | \
         BTC orderbook {} | BTC spline collection {} | trader account {}",
        size(&phoenix_cpi::PHOENIX_GLOBAL_CONFIG),
        size(&s.world.perp_asset_map),
        size(&phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER),
        size(&phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER),
        size(&s.world.withdraw_queue),
        size(&btc.orderbook),
        size(&btc.spline_collection),
        size(&keys.trade_trader),
    );
    println!(
        "G0 | balances | pool start {POOL_DEPOSIT} | borrowed {FUND_AMOUNT} | to hedge {hedge_margin} | \
         user trading cost {user_trading_cost} | hedge trading cost {hedge_trading_cost} | \
         returned from Phoenix {returned} | withdrawal fee {withdrawal_fee} | repaid from the wallet {residual} | \
         pool end {pool_usdc_end} | left in hedge account {hedge_collateral_end}"
    );
}

// ---------------------------------------------------------------------------
// link_phoenix: every rejection, each on accounts that link once restored
// ---------------------------------------------------------------------------

#[test]
fn link_phoenix_rejects_unsafe_trader_accounts() {
    let mut s = Setup::new();
    let keys = s.keys;

    // Nothing registered yet: the accounts are not owned by Phoenix.
    s.expect_link_error(
        "unregistered accounts",
        keys.trade_trader,
        keys.hedge_trader,
        VigilError::TraderNotOwnedByPhoenix,
    );

    s.register_both();
    let stranger_trader = s.world.ctx.actor_trader("taker0");

    // A real Phoenix trader account, but someone else's.
    s.expect_link_error(
        "stranger in the trade slot",
        stranger_trader,
        keys.hedge_trader,
        VigilError::TraderAddressMismatch,
    );
    s.expect_link_error(
        "stranger in the hedge slot",
        keys.trade_trader,
        stranger_trader,
        VigilError::TraderAddressMismatch,
    );
    // Our own two accounts, swapped.
    s.expect_link_error(
        "trade and hedge swapped",
        keys.hedge_trader,
        keys.trade_trader,
        VigilError::TraderAddressMismatch,
    );

    for (slot, trader) in [("trade", keys.trade_trader), ("hedge", keys.hedge_trader)] {
        // Right address, bytes written by another program.
        s.with_forged_trader(
            trader,
            |account| account.owner = SPL_TOKEN_PROGRAM_ID,
            |s| {
                s.expect_link_error(
                    &format!("{slot}: not owned by Phoenix"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderNotOwnedByPhoenix,
                )
            },
        );
        s.with_forged_trader(
            trader,
            |account| account.data[0] ^= 0xff,
            |s| {
                s.expect_link_error(
                    &format!("{slot}: wrong discriminant"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderDataInvalid,
                )
            },
        );
        s.with_forged_trader(
            trader,
            |account| {
                account.data[OFFSET_AUTHORITY..OFFSET_AUTHORITY + 32]
                    .copy_from_slice(Pubkey::new_from_array([0x5a; 32]).as_ref())
            },
            |s| {
                s.expect_link_error(
                    &format!("{slot}: wrong authority"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderAuthorityMismatch,
                )
            },
        );
        // What mainnet shows after RegisterTrader and before Phoenix's onboarder acts.
        s.with_forged_trader(
            trader,
            |account| put_u32(account, OFFSET_FLAGS, 0x6),
            |s| {
                s.expect_link_error(
                    &format!("{slot}: not activated (flags 0x6)"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderCapabilitiesInactive,
                )
            },
        );
        s.with_forged_trader(
            trader,
            |account| account.data[OFFSET_KEY] ^= 0xff,
            |s| {
                s.expect_link_error(
                    &format!("{slot}: key field is not the address"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderKeyMismatch,
                )
            },
        );
        s.with_forged_trader(
            trader,
            |account| account.data[OFFSET_SUBACCOUNT_INDEX] = 1,
            |s| {
                s.expect_link_error(
                    &format!("{slot}: header says subaccount 1"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderNotCrossAccount,
                )
            },
        );
        s.with_forged_trader(
            trader,
            |account| put_u32(account, OFFSET_MAX_POSITIONS, 1),
            |s| {
                s.expect_link_error(
                    &format!("{slot}: max_positions 1"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::TraderMaxPositionsOutOfRange,
                )
            },
        );
        s.with_forged_trader(
            trader,
            |account| {
                let bits = get_u32(account, OFFSET_PREFERENCE_BITS);
                put_u32(
                    account,
                    OFFSET_PREFERENCE_BITS,
                    bits & !PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP,
                );
            },
            |s| {
                s.expect_link_error(
                    &format!("{slot}: swap-protection bit cleared"),
                    keys.trade_trader,
                    keys.hedge_trader,
                    VigilError::PositionAuthoritySwapEnabled,
                )
            },
        );
    }

    // A delegate already in place: never on the hedge account, and on the
    // trade account only if it is the owner.
    let forge_delegate = |account: &mut Account| {
        account.data[OFFSET_POSITION_AUTHORITY..OFFSET_POSITION_AUTHORITY + 32]
            .copy_from_slice(Pubkey::new_from_array([0x6b; 32]).as_ref())
    };
    s.with_forged_trader(keys.hedge_trader, forge_delegate, |s| {
        s.expect_link_error(
            "hedge: already delegated",
            keys.trade_trader,
            keys.hedge_trader,
            VigilError::HedgeAccountDelegated,
        )
    });
    s.with_forged_trader(keys.trade_trader, forge_delegate, |s| {
        s.expect_link_error(
            "trade: delegated to a stranger",
            keys.trade_trader,
            keys.hedge_trader,
            VigilError::TradeAccountDelegatedToStranger,
        )
    });

    // Someone other than the owner cannot link the owner's margin account:
    // the margin account PDA is derived from the signer.
    let outsider = s.actors.outsider;
    let mut by_outsider = client::link_phoenix(&s.world, &s.actors.user);
    by_outsider.accounts[0].pubkey = outsider;
    let failed = s
        .world
        .send_err("link signed by an outsider", vec![by_outsider], OUTSIDER);
    assert_custom_error(
        "link signed by an outsider",
        &failed,
        0,
        ANCHOR_CONSTRAINT_SEEDS,
    );
    assert!(!s.margin_state().linked);

    // Positive control: after all of the above, the untouched accounts link.
    s.link();
    assert!(s.margin_state().linked);
    assert_eq!(
        s.world.trader(&keys.trade_trader).position_authority,
        s.actors.user
    );

    // And only once.
    let again = client::link_phoenix(&s.world, &s.actors.user);
    let failed = s.world.send_err("second link", vec![again], USER);
    assert_custom_error(
        "second link",
        &failed,
        0,
        error_code(VigilError::AlreadyLinked),
    );
}

// ---------------------------------------------------------------------------
// Who may move pool funds and sign for the PDAs
// ---------------------------------------------------------------------------

/// Migrated with the hedging slice: the admin no longer operates the hedge.
/// `rebalance_hedge` is anyone's (the owner cannot block it), the carry floor
/// is the owner's alone, and the delegate revocation stays the admin's.
#[test]
fn only_the_owner_borrows_and_sets_the_floor_and_anyone_rebalances() {
    let mut s = Setup::new();
    let (admin, user) = (s.actors.admin, s.actors.user);

    // Before the link nothing can be borrowed.
    let early = s.borrow_ix(FUND_AMOUNT);
    let failed = s.world.send_err("borrow before link", vec![early], USER);
    assert_custom_error(
        "borrow before link",
        &failed,
        0,
        error_code(VigilError::NotLinked),
    );

    s.register_both();
    s.link();

    // Migrated with the recovery slice (the admin's `revoke_delegate` is
    // gone): the delegate is taken back only by `sweep`, under its condition,
    // whoever sends it; given back only to the owner, after a sweep.
    let failed = s.world.send_err(
        "sweep of a healthy account",
        vec![client::sweep(&s.world, &user, &user, &[s.tsla], None)],
        USER,
    );
    assert_custom_error(
        "sweep of a healthy account",
        &failed,
        0,
        error_code(VigilError::SweepNotAllowed),
    );
    let failed = s.world.send_err(
        "restore_delegate with no sweep",
        vec![client::restore_delegate(&s.world, &user, &[s.tsla])],
        USER,
    );
    assert_custom_error(
        "restore_delegate with no sweep",
        &failed,
        0,
        error_code(VigilError::RestoreNotAllowed),
    );
    let mut restore_by_outsider = client::restore_delegate(&s.world, &user, &[s.tsla]);
    restore_by_outsider.accounts[0].pubkey = s.actors.outsider;
    let failed = s.world.send_err(
        "restore_delegate signed by an outsider",
        vec![restore_by_outsider],
        OUTSIDER,
    );
    assert_custom_error(
        "restore by an outsider",
        &failed,
        0,
        ANCHOR_CONSTRAINT_SEEDS,
    );
    // The carry floor: someone else signing derives another margin account
    // (none exists), so Anchor's seed check refuses it.
    let mut floor_by_outsider = s.floor_ix(FLOOR_BPS);
    floor_by_outsider.accounts[0].pubkey = s.actors.outsider;
    let failed = s.world.send_err(
        "set_hedge_floor signed by an outsider",
        vec![floor_by_outsider],
        OUTSIDER,
    );
    assert_custom_error("floor by an outsider", &failed, 0, ANCHOR_CONSTRAINT_SEEDS);
    assert_eq!(s.margin_state().hedge_floor_bps[0], 0);
    // `rebalance_hedge` takes no signature of the owner's: its only signer
    // is the caller, and the owner appears only inside PDA seeds.
    let rebalance = s.rebalance_ix();
    assert_eq!(
        rebalance
            .accounts
            .iter()
            .filter(|m| m.is_signer)
            .map(|m| m.pubkey)
            .collect::<Vec<_>>(),
        vec![s.actors.outsider]
    );
    assert!(rebalance.accounts.iter().all(|m| m.pubkey != user));
    // Someone else signing `borrow` derives another margin account (none exists).
    let mut by_outsider = s.borrow_ix(FUND_AMOUNT);
    by_outsider.accounts[0].pubkey = s.actors.outsider;
    let failed = s
        .world
        .send_err("borrow signed by an outsider", vec![by_outsider], OUTSIDER);
    assert!(vigil_tests::harness::instruction_error(&failed).is_some());
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), POOL_DEPOSIT);
    assert_eq!(s.collateral(&s.keys.trade_trader), 0);
    assert_eq!(
        s.world.trader(&s.keys.trade_trader).position_authority,
        user
    );

    // Argument checks.
    let zero = s.borrow_ix(0);
    let failed = s.world.send_err("borrow zero", vec![zero], USER);
    assert_custom_error(
        "borrow zero",
        &failed,
        0,
        error_code(VigilError::ZeroAmount),
    );
    let over = s.floor_ix(10_001);
    let failed = s.world.send_err("floor above 100%", vec![over], USER);
    assert_custom_error(
        "floor above 100%",
        &failed,
        0,
        error_code(VigilError::InvalidHedgeFloor),
    );
    // (Every hedge order carries a limit price by construction: the order of
    // `rebalance_hedge` is built from the valuation price and the asset's
    // slippage cap, never from an argument; tests/hedge.rs checks the limit.)

    // Accounts that are not the ones recorded at init_pool or link_phoenix.
    let fund_template = s.borrow_ix(FUND_AMOUNT);
    let position_of = |key: &Pubkey| {
        fund_template
            .accounts
            .iter()
            .position(|meta| meta.pubkey == *key)
            .expect("account present in borrow")
    };
    let taker = s.world.ctx.actor("taker0");
    let taker_phusd: Pubkey = taker.phoenix_token_account.parse().expect("pubkey");
    let substitutions = [
        (
            "another PhUSD token account as Phoenix global vault",
            position_of(&s.world.phusd_global_vault),
            taker_phusd,
            VigilError::PoolAccountMismatch,
        ),
        (
            "the hedge account as trading account",
            position_of(&s.keys.trade_trader),
            s.keys.hedge_trader,
            VigilError::MarginAccountMismatch,
        ),
        (
            "a stranger's trader account as trading account",
            position_of(&s.keys.trade_trader),
            s.world.ctx.actor_trader("taker0"),
            VigilError::MarginAccountMismatch,
        ),
    ];
    for (label, position, substitute, error) in substitutions {
        let mut forged = fund_template.clone();
        forged.accounts[position].pubkey = substitute;
        let failed = s.world.send_err(label, vec![forged], USER);
        assert_custom_error(label, &failed, 0, error_code(error));
    }
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), POOL_DEPOSIT);

    // Positive control: the same instructions pass with the right signers.
    let fund = s.borrow_ix(FUND_AMOUNT);
    s.vigil_ok("borrow", fund, USER);
    assert_eq!(s.collateral(&s.keys.trade_trader), FUND_AMOUNT as i64);
    // The delegate taken back by an outsider's sweep once SOL gaps to $30
    // (migrated from the admin's `revoke_delegate`).
    let sol_index = s.sol_index();
    desk::freshen_oracles(
        &mut s.world,
        &std::collections::BTreeMap::from([(sol_index, 30_000)]),
    );
    let sweep = client::sweep(&s.world, &s.actors.outsider, &user, &[s.tsla], None);
    s.vigil_ok("sweep", sweep, OUTSIDER);
    assert_eq!(
        s.world.trader(&s.keys.trade_trader).position_authority,
        s.keys.trade_authority
    );

    // A second pool for the same mint cannot be created over the first, not
    // by an outsider (who is not the upgrade authority either) ...
    let again = client::init_pool(&s.world, &s.actors.outsider);
    let failed = s.world.send_err("second init_pool", vec![again], OUTSIDER);
    assert!(
        vigil_tests::harness::instruction_error(&failed).is_some(),
        "re-initialising the pool must fail: {:?}",
        failed.err
    );
    assert_eq!(s.pool_state().admin, admin);
    // ... and not by the upgrade authority itself: the account already exists.
    let again = client::init_pool(&s.world, &admin);
    let failed = s.world.send_err(
        "second init_pool by the upgrade authority",
        vec![again],
        ADMIN,
    );
    assert!(
        vigil_tests::harness::instruction_error(&failed).is_some(),
        "re-initialising the pool must fail: {:?}",
        failed.err
    );
    assert_eq!(s.pool_state().admin, admin);
}

// ---------------------------------------------------------------------------
// repay from the trading account: only what Phoenix releases
// ---------------------------------------------------------------------------

#[test]
fn repay_from_the_trading_account_applies_exactly_what_phoenix_releases() {
    let mut s = Setup::new();
    s.register_both();
    s.link();
    let fund = s.borrow_ix(FUND_AMOUNT);
    s.vigil_ok("borrow", fund, USER);

    // Fixture only: the deposit cooldown also blocks withdrawals (0 slots on mainnet).
    let early = s.repay_ix(USDC, RepaySource::TradeAccount);
    let failed = s
        .world
        .send_err("repay inside the cooldown", vec![early], USER);
    assert_custom_error("cooldown", &failed, 0, PHOENIX_DEPOSIT_COOLDOWN_ACTIVE);
    s.warp_by(FIXTURE_DEPOSIT_COOLDOWN_SLOTS + 1);

    // Cash taken to the wallet first, so the trading account holds less than
    // the debt: repaying the whole debt from it, Phoenix refuses, nothing moves.
    let out = 500 * USDC;
    let take = client::withdraw_from_trade(&s.world, &s.actors.user, &s.user_usdc, &[s.tsla], out);
    s.vigil_ok("withdraw_from_trade", take, USER);
    let too_much = s.repay_ix(FUND_AMOUNT, RepaySource::TradeAccount);
    let failed = s
        .world
        .send_err("repay more than the collateral", vec![too_much], USER);
    assert_custom_error("too much", &failed, 0, PHOENIX_INSUFFICIENT_COLLATERAL);
    let zero = s.repay_ix(0, RepaySource::TradeAccount);
    let failed = s.world.send_err("repay zero", vec![zero], USER);
    assert_custom_error("zero", &failed, 0, error_code(VigilError::ZeroAmount));
    assert_eq!(
        s.world.token_amount(&s.pool.usdc_vault),
        POOL_DEPOSIT - FUND_AMOUNT
    );
    assert_eq!(
        s.collateral(&s.keys.trade_trader),
        (FUND_AMOUNT - out) as i64
    );
    assert_eq!(s.pool_state().usdc_defunded, 0);
    assert_eq!(s.debt(), FUND_AMOUNT);

    // Positive control: a partial repayment, then the rest of the cash.
    let first = 2_000 * USDC;
    let partial = s.repay_ix(first, RepaySource::TradeAccount);
    s.vigil_ok("repay (partial)", partial, USER);
    assert_eq!(
        s.world.token_amount(&s.pool.usdc_vault),
        POOL_DEPOSIT - FUND_AMOUNT + first
    );
    assert_eq!(
        s.collateral(&s.keys.trade_trader),
        (FUND_AMOUNT - out - first) as i64
    );
    assert_eq!(s.pool_state().usdc_defunded, first);
    assert_eq!(s.margin_state().usdc_defunded, first);
    assert_eq!(s.debt(), FUND_AMOUNT - first);

    let rest = s.repay_ix(FUND_AMOUNT - out - first, RepaySource::TradeAccount);
    s.vigil_ok("repay (rest of the cash)", rest, USER);
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), POOL_DEPOSIT - out);
    assert_eq!(s.collateral(&s.keys.trade_trader), 0);
    assert_eq!(s.world.token_amount(&s.pool.phusd_transit), 0);
    assert_eq!(s.world.token_amount(&s.keys.trade_phusd), 0);
    assert_eq!(
        (s.pool_state().usdc_funded, s.pool_state().usdc_defunded),
        (FUND_AMOUNT, FUND_AMOUNT - out)
    );
    assert_eq!(s.debt(), out, "what went to the wallet is still owed");

    // Nothing left to take from the trading account.
    let again = s.repay_ix(1, RepaySource::TradeAccount);
    let failed = s
        .world
        .send_err("repay from an empty account", vec![again], USER);
    assert_custom_error("empty", &failed, 0, PHOENIX_INSUFFICIENT_COLLATERAL);
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), POOL_DEPOSIT - out);
    // The wallet pays back what it took.
    let repay = s.repay_ix(out, RepaySource::Wallet);
    s.vigil_ok("repay (wallet)", repay, USER);
    assert_eq!(s.debt(), 0);
    assert_eq!(s.world.token_amount(&s.pool.usdc_vault), POOL_DEPOSIT);
}

// ---------------------------------------------------------------------------
// init_pool binds the pool to Phoenix's own accounts
// ---------------------------------------------------------------------------

#[test]
fn init_pool_refuses_accounts_that_are_not_phoenix() {
    let mut world = World::with_vigil();
    let admin = world.add_signer(ADMIN, 10_000_000_000);
    world.set_vigil_upgrade_authority(Some(admin));
    let template = client::init_pool(&world, &admin);
    let position_of = |key: &Pubkey| {
        template
            .accounts
            .iter()
            .position(|meta| meta.pubkey == *key)
            .expect("account present in init_pool")
    };
    let taker_phusd: Pubkey = world
        .ctx
        .actor("taker0")
        .phoenix_token_account
        .parse()
        .expect("pubkey");
    let taker_usdc: Pubkey = world
        .ctx
        .actor("taker0")
        .fake_usdc_token_account
        .parse()
        .expect("pubkey");

    let cases = [
        (
            "a PhUSD token account that is not Phoenix's vault PDA",
            position_of(&world.phusd_global_vault),
            taker_phusd,
            error_code(VigilError::GlobalVaultMismatch),
        ),
        (
            "a token account of another mint as Phoenix vault",
            position_of(&world.phusd_global_vault),
            taker_usdc,
            ANCHOR_CONSTRAINT_TOKEN_MINT,
        ),
        (
            "a perp asset map not owned by Phoenix",
            position_of(&world.perp_asset_map),
            world.usdc_mint,
            error_code(VigilError::PoolAccountMismatch),
        ),
        (
            "a withdraw queue not owned by Phoenix",
            position_of(&world.withdraw_queue),
            world.usdc_mint,
            error_code(VigilError::PoolAccountMismatch),
        ),
    ];
    let pool = PoolKeys::derive(&world.usdc_mint);
    for (label, position, substitute, code) in cases {
        let mut forged = template.clone();
        forged.accounts[position].pubkey = substitute;
        let failed = world.send_err(label, vec![forged], ADMIN);
        assert_custom_error(label, &failed, 0, code);
        assert!(
            world.account(&pool.pool).is_none(),
            "{label}: no pool may exist"
        );
    }

    // Positive control.
    world.send_ok("init_pool", vec![template], ADMIN);
    let state: Pool = client::read_account(&world, &pool.pool);
    assert_eq!(state.admin, admin);
    assert_eq!(state.phoenix_global_vault, world.phusd_global_vault);
    assert_eq!(world.token_owner(&pool.usdc_vault), pool.pool);
    assert_eq!(world.token_owner(&pool.phusd_transit), pool.pool);
}
