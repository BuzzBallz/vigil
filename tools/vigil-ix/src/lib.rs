//! Host-side builders for Vigil instructions and its program-derived addresses.
//!
//! Shared by the LiteSVM tests (`tests/src/client.rs` wraps every builder
//! with the test world's addresses) and the operator CLI (`tools/vigil-cli`).
//! Nothing here reads a chain: every address that depends on the cluster is
//! in [`Network`], which the caller fills (mainnet constants, or the LiteSVM
//! fixture's addresses), and every list that depends on chain state (the
//! margin account's positions, the GTI and ATB arenas) is an argument.
//!
//! The builders were moved here from `tests/src/client.rs` without change of
//! account order, flags or data; `tests/idl.rs` still checks every one of
//! them against the IDL.

use anchor_lang::{InstructionData, ToAccountMetas};
use phoenix_cpi::ix::TraderIndex;
use phoenix_cpi::{
    EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT, HAWKEYE_PROGRAM_ID, PHOENIX_GLOBAL_CONFIG,
    PHOENIX_LOG_AUTHORITY, PHOENIX_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID,
};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use vigil::constants::{
    ALLOWED_SEED, ASSET_SEED, CALENDAR_SEED, ESCROW_SEED, HEDGE_PHUSD_SEED, HEDGE_SEED,
    LENDER_SEED, MARGIN_SEED, POOL_PHUSD_SEED, POOL_SEED, POOL_USDC_SEED, TRADE_PHUSD_SEED,
    TRADE_SEED,
};

/// SPL Associated Token Account program.
pub const ASSOCIATED_TOKEN_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
/// Compute Budget program.
pub const COMPUTE_BUDGET_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("ComputeBudget111111111111111111111111111111");
/// BPF Loader Upgradeable, the loader mainnet programs are deployed with.
pub const BPF_LOADER_UPGRADEABLE_ID: Pubkey =
    solana_pubkey::pubkey!("BPFLoaderUpgradeab1e11111111111111111111111");
/// Token-2022.
pub const TOKEN_2022_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
/// Length of the ProgramData metadata: u32 tag, u64 slot, `Option<Pubkey>`.
pub const PROGRAM_DATA_METADATA_LEN: usize = 45;

/// Offsets in a multi-arena header account (`MultiArenaHeaderView` then
/// `SuperblockView`): `num_arenas`, u16, counts the registered arenas,
/// header included.
pub const SUPERBLOCK_NUM_ARENAS: usize = 52;

/// The ProgramData account of an upgradeable program: PDA `[program_id]` under the loader.
pub fn program_data_address(program_id: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[program_id.as_ref()], &BPF_LOADER_UPGRADEABLE_ID).0
}

/// Orderbook and spline collection of one Phoenix market.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketKeys {
    pub orderbook: Pubkey,
    pub spline_collection: Pubkey,
}

/// Phoenix's global trader index and active trader buffer lists, header first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraderIndexKeys {
    pub global_trader_index: Vec<Pubkey>,
    pub active_trader_buffer: Vec<Pubkey>,
}

impl TraderIndexKeys {
    /// The single-header layout of mainnet and of the fixture.
    pub fn headers_only() -> Self {
        Self {
            global_trader_index: vec![phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER],
            active_trader_buffer: vec![phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER],
        }
    }

    /// The lists for `gti_arenas` and `atb_arenas` registered arenas (the
    /// `num_arenas` of each header, header included; at least 1).
    pub fn with_arenas(gti_arenas: u16, atb_arenas: u16) -> Self {
        let list = |header: Pubkey, count: u16, arena: fn(u16) -> Pubkey| {
            let mut keys = vec![header];
            keys.extend((1..count.max(1)).map(arena));
            keys
        };
        Self {
            global_trader_index: list(
                phoenix_cpi::GLOBAL_TRADER_INDEX_HEADER,
                gti_arenas,
                global_trader_index_arena,
            ),
            active_trader_buffer: list(
                phoenix_cpi::ACTIVE_TRADER_BUFFER_HEADER,
                atb_arenas,
                active_trader_buffer_arena,
            ),
        }
    }

    pub fn index(&self) -> TraderIndex<'_> {
        TraderIndex {
            global_trader_index: &self.global_trader_index,
            active_trader_buffer: &self.active_trader_buffer,
        }
    }

    /// The remaining accounts a Vigil instruction takes: GTI list, then ATB list, all writable.
    pub fn remaining_metas(&self) -> Vec<AccountMeta> {
        self.global_trader_index
            .iter()
            .chain(&self.active_trader_buffer)
            .map(|key| AccountMeta::new(*key, false))
            .collect()
    }
}

/// `num_arenas` of a GTI or ATB header account's data; `None` if too short.
pub fn header_num_arenas(data: &[u8]) -> Option<u16> {
    let bytes = data.get(SUPERBLOCK_NUM_ARENAS..SUPERBLOCK_NUM_ARENAS + 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Overflow arena `index` (1-based) of Phoenix's global trader index.
pub fn global_trader_index_arena(index: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[b"global_trader_index", &index.to_le_bytes()],
        &phoenix_cpi::PHOENIX_PROGRAM_ID,
    )
    .0
}

/// Overflow arena `index` (1-based) of Phoenix's active trader buffer.
pub fn active_trader_buffer_arena(index: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[b"active_trader_buffer", &index.to_le_bytes()],
        &phoenix_cpi::PHOENIX_PROGRAM_ID,
    )
    .0
}

/// The cluster-dependent addresses every builder needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub usdc_mint: Pubkey,
    pub phusd_mint: Pubkey,
    pub phusd_global_vault: Pubkey,
    pub perp_asset_map: Pubkey,
    pub withdraw_queue: Pubkey,
    /// The GTI and ATB lists clients must pass (read `num_arenas` first).
    pub trader_index: TraderIndexKeys,
}

impl Network {
    /// Mainnet-beta, with the single-header trader index lists (replace
    /// `trader_index` with what the headers say before building).
    pub fn mainnet() -> Self {
        use phoenix_cpi::ids::mainnet;
        Self {
            usdc_mint: mainnet::USDC_MINT,
            phusd_mint: mainnet::PHUSD_MINT,
            phusd_global_vault: mainnet::PHUSD_GLOBAL_VAULT,
            perp_asset_map: mainnet::PERP_ASSET_MAP,
            withdraw_queue: mainnet::WITHDRAW_QUEUE,
            trader_index: TraderIndexKeys::headers_only(),
        }
    }

    pub fn pool(&self) -> PoolKeys {
        PoolKeys::derive(&self.usdc_mint)
    }
}

/// Anchor's offset for `#[error_code]` enums.
pub fn error_code(error: vigil::error::VigilError) -> u32 {
    u32::from(error)
}

/// Addresses that depend only on the pool's USDC mint.
#[derive(Clone, Copy, Debug)]
pub struct PoolKeys {
    pub pool: Pubkey,
    pub usdc_vault: Pubkey,
    pub phusd_transit: Pubkey,
}

impl PoolKeys {
    pub fn derive(usdc_mint: &Pubkey) -> Self {
        let pool = Pubkey::find_program_address(&[POOL_SEED, usdc_mint.as_ref()], &vigil::ID).0;
        Self {
            pool,
            usdc_vault: Pubkey::find_program_address(&[POOL_USDC_SEED, pool.as_ref()], &vigil::ID)
                .0,
            phusd_transit: Pubkey::find_program_address(
                &[POOL_PHUSD_SEED, pool.as_ref()],
                &vigil::ID,
            )
            .0,
        }
    }
}

/// Addresses of one owner's margin account and of its two Phoenix accounts.
#[derive(Clone, Copy, Debug)]
pub struct MarginKeys {
    pub owner: Pubkey,
    pub margin_account: Pubkey,
    pub trade_authority: Pubkey,
    pub hedge_authority: Pubkey,
    pub trade_phusd: Pubkey,
    /// Phoenix PDA `["trader", trade_authority, [0, 0]]`.
    pub trade_trader: Pubkey,
    /// Phoenix PDA `["trader", hedge_authority, [0, 0]]`.
    pub hedge_trader: Pubkey,
}

impl MarginKeys {
    pub fn derive(pool: &Pubkey, owner: &Pubkey) -> Self {
        let pda = |seed: &[u8]| {
            Pubkey::find_program_address(&[seed, pool.as_ref(), owner.as_ref()], &vigil::ID).0
        };
        let margin_account = pda(MARGIN_SEED);
        let trade_authority = pda(TRADE_SEED);
        let hedge_authority = pda(HEDGE_SEED);
        Self {
            owner: *owner,
            margin_account,
            trade_authority,
            hedge_authority,
            trade_phusd: Pubkey::find_program_address(
                &[TRADE_PHUSD_SEED, margin_account.as_ref()],
                &vigil::ID,
            )
            .0,
            trade_trader: phoenix_cpi::find_trader_account(&trade_authority, 0, 0).0,
            hedge_trader: phoenix_cpi::find_trader_account(&hedge_authority, 0, 0).0,
        }
    }
}

fn instruction(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: vigil::ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

fn pool_of(net: &Network) -> Pubkey {
    PoolKeys::derive(&net.usdc_mint).pool
}

/// `["allowed", pool, owner]`.
pub fn allowed_address(pool: &Pubkey, owner: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[ALLOWED_SEED, pool.as_ref(), owner.as_ref()], &vigil::ID).0
}

/// `["asset", pool, mint]`.
pub fn asset_address(pool: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[ASSET_SEED, pool.as_ref(), mint.as_ref()], &vigil::ID).0
}

/// `["calendar", pool]`.
pub fn calendar_address(pool: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[CALENDAR_SEED, pool.as_ref()], &vigil::ID).0
}

/// `["escrow", margin_account, mint]`.
pub fn escrow_address(margin_account: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[ESCROW_SEED, margin_account.as_ref(), mint.as_ref()],
        &vigil::ID,
    )
    .0
}

/// `["lender", pool, owner]`.
pub fn lender_position_address(pool: &Pubkey, owner: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[LENDER_SEED, pool.as_ref(), owner.as_ref()], &vigil::ID).0
}

/// `["hedge_phusd", margin_account]`.
pub fn hedge_phusd_address(margin_account: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[HEDGE_PHUSD_SEED, margin_account.as_ref()], &vigil::ID).0
}

/// The associated token account of `owner` for `mint` under `token_program`.
pub fn associated_token_address_for(
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
) -> Pubkey {
    Pubkey::find_program_address(
        &[owner.as_ref(), token_program.as_ref(), mint.as_ref()],
        &ASSOCIATED_TOKEN_PROGRAM_ID,
    )
    .0
}

/// The associated token account of `owner` for `mint` (legacy SPL Token).
pub fn associated_token_address(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    associated_token_address_for(owner, mint, &SPL_TOKEN_PROGRAM_ID)
}

/// `CreateIdempotent` of the Associated Token Account program, for `mint`
/// under `token_program`.
pub fn create_ata_idempotent_for(
    payer: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: ASSOCIATED_TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(
                associated_token_address_for(owner, mint, token_program),
                false,
            ),
            AccountMeta::new_readonly(*owner, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            AccountMeta::new_readonly(*token_program, false),
        ],
        data: vec![1],
    }
}

/// `CreateIdempotent` of the Associated Token Account program (legacy SPL Token).
pub fn create_ata_idempotent(payer: &Pubkey, owner: &Pubkey, mint: &Pubkey) -> Instruction {
    create_ata_idempotent_for(payer, owner, mint, &SPL_TOKEN_PROGRAM_ID)
}

/// `SetComputeUnitLimit`.
pub fn compute_unit_limit(units: u32) -> Instruction {
    let mut data = vec![2u8];
    data.extend_from_slice(&units.to_le_bytes());
    Instruction {
        program_id: COMPUTE_BUDGET_PROGRAM_ID,
        accounts: Vec::new(),
        data,
    }
}

// ---------------------------------------------------------------------------
// The first instructions (`tests/g0_local.rs`).
// ---------------------------------------------------------------------------

pub fn init_pool(net: &Network, admin: &Pubkey) -> Instruction {
    let keys = PoolKeys::derive(&net.usdc_mint);
    instruction(
        vigil::accounts::InitPool {
            admin: *admin,
            program: vigil::ID,
            program_data: program_data_address(&vigil::ID),
            usdc_mint: net.usdc_mint,
            phusd_mint: net.phusd_mint,
            pool: keys.pool,
            usdc_vault: keys.usdc_vault,
            phusd_transit: keys.phusd_transit,
            phoenix_global_vault: net.phusd_global_vault,
            perp_asset_map: net.perp_asset_map,
            withdraw_queue: net.withdraw_queue,
            token_program: SPL_TOKEN_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::InitPool {},
    )
}

pub fn open_margin_account(net: &Network, owner: &Pubkey) -> Instruction {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction(
        vigil::accounts::OpenMarginAccount {
            owner: *owner,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            hedge_authority: keys.hedge_authority,
            phusd_mint: net.phusd_mint,
            trade_phusd: keys.trade_phusd,
            token_program: SPL_TOKEN_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
            allowed: allowed_address(&pool.pool, owner),
        },
        vigil::instruction::OpenMarginAccount {},
    )
}

/// `link_phoenix` with explicit trader accounts, so that negative tests can pass wrong ones.
pub fn link_phoenix_with(
    net: &Network,
    owner: &Pubkey,
    trade_trader: &Pubkey,
    hedge_trader: &Pubkey,
) -> Instruction {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    instruction(
        vigil::accounts::LinkPhoenix {
            owner: *owner,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            hedge_authority: keys.hedge_authority,
            trade_trader: *trade_trader,
            hedge_trader: *hedge_trader,
            phoenix_program: PHOENIX_PROGRAM_ID,
            phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
            phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        },
        vigil::instruction::LinkPhoenix {},
    )
}

pub fn link_phoenix(net: &Network, owner: &Pubkey) -> Instruction {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    link_phoenix_with(net, owner, &keys.trade_trader, &keys.hedge_trader)
}

/// The cash path between the pool and `owner`'s trading account.
pub fn cash_path(net: &Network, owner: &Pubkey) -> vigil::accounts::CashPath {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    vigil::accounts::CashPath {
        usdc_mint: net.usdc_mint,
        phusd_mint: net.phusd_mint,
        usdc_vault: pool.usdc_vault,
        phusd_transit: pool.phusd_transit,
        trade_phusd: keys.trade_phusd,
        trade_trader: keys.trade_trader,
        ember_program: EMBER_PROGRAM_ID,
        ember_state: EMBER_STATE,
        ember_vault: EMBER_VAULT,
        phoenix_program: PHOENIX_PROGRAM_ID,
        phoenix_log_authority: PHOENIX_LOG_AUTHORITY,
        phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        phoenix_global_vault: net.phusd_global_vault,
        perp_asset_map: net.perp_asset_map,
        withdraw_queue: net.withdraw_queue,
        token_program: SPL_TOKEN_PROGRAM_ID,
    }
}

/// Calendar, hedge account and Hawkeye, for `owner`'s margin account.
pub fn health_accounts(net: &Network, owner: &Pubkey) -> vigil::accounts::HealthAccounts {
    let pool = PoolKeys::derive(&net.usdc_mint);
    vigil::accounts::HealthAccounts {
        calendar: calendar_address(&pool.pool),
        hedge_trader: MarginKeys::derive(&pool.pool, owner).hedge_trader,
        hawkeye_program: HAWKEYE_PROGRAM_ID,
    }
}

/// Phoenix's map, global configuration and program, read-only.
pub fn phoenix_read(net: &Network) -> vigil::accounts::PhoenixRead {
    vigil::accounts::PhoenixRead {
        perp_asset_map: net.perp_asset_map,
        phoenix_global_config: PHOENIX_GLOBAL_CONFIG,
        phoenix_program: PHOENIX_PROGRAM_ID,
    }
}

/// One read-only `(asset, mint)` pair per mint, in the given order.
pub fn position_pairs(net: &Network, mints: &[Pubkey]) -> Vec<AccountMeta> {
    let pool = pool_of(net);
    mints
        .iter()
        .flat_map(|mint| {
            [
                AccountMeta::new_readonly(asset_address(&pool, mint), false),
                AccountMeta::new_readonly(*mint, false),
            ]
        })
        .collect()
}

/// The GTI and ATB lists, read-only (what Hawkeye's view needs).
pub fn index_readonly(index: &TraderIndexKeys) -> Vec<AccountMeta> {
    index
        .remaining_metas()
        .into_iter()
        .map(|meta| AccountMeta::new_readonly(meta.pubkey, false))
        .collect()
}

fn owner_cash(net: &Network, owner: &Pubkey, owner_usdc: &Pubkey) -> vigil::accounts::OwnerCash {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    vigil::accounts::OwnerCash {
        owner: *owner,
        pool: pool.pool,
        margin_account: keys.margin_account,
        allowed: allowed_address(&pool.pool, owner),
        trade_authority: keys.trade_authority,
        owner_usdc: *owner_usdc,
        cash: cash_path(net, owner),
        health: health_accounts(net, owner),
    }
}

/// `borrow(amount)`: `mints` are the margin account's non-empty positions in
/// slot order; the GTI and ATB lists follow their pairs.
pub fn borrow(net: &Network, owner: &Pubkey, mints: &[Pubkey], amount: u64) -> Instruction {
    // `owner_usdc` is unused by `borrow`; any account will do.
    let mut ix = instruction(
        owner_cash(net, owner, owner),
        vigil::instruction::Borrow { amount },
    );
    ix.accounts.extend(position_pairs(net, mints));
    ix.accounts.extend(net.trader_index.remaining_metas());
    ix
}

/// `repay(amount, source)`; from the wallet, `owner_usdc` is the source.
pub fn repay(
    net: &Network,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    amount: u64,
    source: vigil::RepaySource,
) -> Instruction {
    let ix = instruction(
        owner_cash(net, owner, owner_usdc),
        vigil::instruction::Repay { amount, source },
    );
    match source {
        vigil::RepaySource::Wallet => ix,
        vigil::RepaySource::TradeAccount => {
            let mut ix = ix;
            ix.accounts.extend(net.trader_index.remaining_metas());
            ix
        }
    }
}

/// `withdraw_from_trade(amount)` into `owner_usdc`.
pub fn withdraw_from_trade(
    net: &Network,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    mints: &[Pubkey],
    amount: u64,
) -> Instruction {
    let mut ix = instruction(
        owner_cash(net, owner, owner_usdc),
        vigil::instruction::WithdrawFromTrade { amount },
    );
    ix.accounts.extend(position_pairs(net, mints));
    ix.accounts.extend(net.trader_index.remaining_metas());
    ix
}

/// `view_health` of `owner`'s margin account, every account read-only.
pub fn view_health(
    net: &Network,
    owner: &Pubkey,
    mints: &[Pubkey],
    session_override: Option<u8>,
) -> Instruction {
    let pool = pool_of(net);
    let mut ix = instruction(
        vigil::accounts::ViewHealth {
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            phoenix: phoenix_read(net),
            health: health_accounts(net, owner),
        },
        vigil::instruction::ViewHealth { session_override },
    );
    ix.accounts.extend(position_pairs(net, mints));
    ix.accounts.extend(index_readonly(&net.trader_index));
    ix
}

/// `rebalance_hedge` of `owner`'s position of `mint` with the perp link
/// given, sent by `caller` (fee to `caller_usdc`); `held` are the margin
/// account's non-empty positions in slot order.
pub fn rebalance_hedge_with(
    net: &Network,
    caller: &Pubkey,
    caller_usdc: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    perp: &vigil::state::PerpLink,
    held: &[Pubkey],
) -> Instruction {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    let asset = asset_address(&pool.pool, mint);
    let mut ix = instruction(
        vigil::accounts::RebalanceHedge {
            caller: *caller,
            pool: pool.pool,
            margin_account: keys.margin_account,
            asset,
            mint: *mint,
            hedge_authority: keys.hedge_authority,
            hedge_trader: keys.hedge_trader,
            hedge_phusd: hedge_phusd_address(&keys.margin_account),
            orderbook: perp.orderbook,
            spline_collection: perp.spline_collection,
            caller_usdc: *caller_usdc,
            cash: cash_path(net, owner),
            calendar: calendar_address(&pool.pool),
            hawkeye_program: HAWKEYE_PROGRAM_ID,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::RebalanceHedge {},
    );
    for meta in position_pairs(net, held) {
        ix.accounts.push(meta);
    }
    ix.accounts.extend(net.trader_index.remaining_metas());
    ix
}

/// `set_hedge_floor(floor_bps)` on `owner`'s position of `mint`.
pub fn set_hedge_floor(
    net: &Network,
    owner: &Pubkey,
    mint: &Pubkey,
    floor_bps: u16,
) -> Instruction {
    let pool = pool_of(net);
    instruction(
        vigil::accounts::SetHedgeFloor {
            owner: *owner,
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            asset: asset_address(&pool, mint),
            mint: *mint,
            calendar: calendar_address(&pool),
            perp_asset_map: net.perp_asset_map,
        },
        vigil::instruction::SetHedgeFloor { floor_bps },
    )
}

/// `sweep(market)` of `owner`'s margin account, sent by `caller`; `held`
/// are the margin account's non-empty positions in slot order. With
/// `market`, the perp asset map entry index and its orderbook and spline
/// collection (step B); without, Anchor's placeholder (the program id) for
/// both optional accounts.
pub fn sweep(
    net: &Network,
    caller: &Pubkey,
    owner: &Pubkey,
    held: &[Pubkey],
    market: Option<(u32, MarketKeys)>,
) -> Instruction {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    let mut ix = instruction(
        vigil::accounts::Sweep {
            caller: *caller,
            pool: pool.pool,
            margin_account: keys.margin_account,
            trade_authority: keys.trade_authority,
            cash: cash_path(net, owner),
            health: health_accounts(net, owner),
            orderbook: market.map(|(_, m)| m.orderbook),
            spline_collection: market.map(|(_, m)| m.spline_collection),
        },
        vigil::instruction::Sweep {
            market: market.map(|(i, _)| i),
        },
    );
    ix.accounts.extend(position_pairs(net, held));
    ix.accounts.extend(net.trader_index.remaining_metas());
    ix
}

/// `restore_delegate`, signed by `owner` (the `OwnerCash` accounts;
/// `owner_usdc` unused).
pub fn restore_delegate(net: &Network, owner: &Pubkey, held: &[Pubkey]) -> Instruction {
    let mut ix = instruction(
        owner_cash(net, owner, owner),
        vigil::instruction::RestoreDelegate {},
    );
    ix.accounts.extend(position_pairs(net, held));
    ix.accounts.extend(index_readonly(&net.trader_index));
    ix
}

/// `liquidate(repay_amount)` of `owner`'s position of `mint` (token program
/// `token_program`), by `liquidator` paying from `liquidator_usdc` and
/// receiving into `liquidator_collateral`; `held` as [`sweep`].
#[allow(clippy::too_many_arguments)]
pub fn liquidate(
    net: &Network,
    liquidator: &Pubkey,
    liquidator_usdc: &Pubkey,
    liquidator_collateral: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    held: &[Pubkey],
    repay_amount: u64,
) -> Instruction {
    let pool = PoolKeys::derive(&net.usdc_mint);
    let keys = MarginKeys::derive(&pool.pool, owner);
    let mut ix = instruction(
        vigil::accounts::Liquidate {
            liquidator: *liquidator,
            pool: pool.pool,
            margin_account: keys.margin_account,
            asset: asset_address(&pool.pool, mint),
            mint: *mint,
            escrow: escrow_address(&keys.margin_account, mint),
            collateral_token_program: *token_program,
            liquidator_collateral: *liquidator_collateral,
            liquidator_usdc: *liquidator_usdc,
            usdc_mint: net.usdc_mint,
            usdc_vault: pool.usdc_vault,
            token_program: SPL_TOKEN_PROGRAM_ID,
            phoenix: phoenix_read(net),
            health: health_accounts(net, owner),
        },
        vigil::instruction::Liquidate { repay_amount },
    );
    ix.accounts.extend(position_pairs(net, held));
    ix.accounts.extend(index_readonly(&net.trader_index));
    ix
}

// ---------------------------------------------------------------------------
// Collateral side.
// ---------------------------------------------------------------------------

pub fn set_pool_switches(
    net: &Network,
    admin: &Pubkey,
    guarded: bool,
    deposits_paused: bool,
    borrowing_paused: bool,
) -> Instruction {
    instruction(
        vigil::accounts::SetPoolSwitches {
            admin: *admin,
            pool: pool_of(net),
        },
        vigil::instruction::SetPoolSwitches {
            guarded,
            deposits_paused,
            borrowing_paused,
        },
    )
}

pub fn allow_owner(net: &Network, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = pool_of(net);
    instruction(
        vigil::accounts::AllowOwner {
            admin: *admin,
            pool,
            allowed: allowed_address(&pool, owner),
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::AllowOwner { owner: *owner },
    )
}

pub fn revoke_owner(net: &Network, admin: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = pool_of(net);
    instruction(
        vigil::accounts::RevokeOwner {
            admin: *admin,
            pool,
            allowed: allowed_address(&pool, owner),
        },
        vigil::instruction::RevokeOwner {},
    )
}

pub fn list_asset(
    net: &Network,
    admin: &Pubkey,
    mint: &Pubkey,
    params: vigil::ListAssetParams,
) -> Instruction {
    let pool = pool_of(net);
    instruction(
        vigil::accounts::ListAsset {
            admin: *admin,
            pool,
            mint: *mint,
            asset: asset_address(&pool, mint),
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::ListAsset { params },
    )
}

fn admin_asset(net: &Network, admin: &Pubkey, mint: &Pubkey) -> vigil::accounts::AdminAsset {
    let pool = pool_of(net);
    vigil::accounts::AdminAsset {
        admin: *admin,
        pool,
        asset: asset_address(&pool, mint),
    }
}

pub fn set_asset_config(
    net: &Network,
    admin: &Pubkey,
    mint: &Pubkey,
    status: vigil::AssetStatus,
    cap_raw: u64,
) -> Instruction {
    instruction(
        admin_asset(net, admin, mint),
        vigil::instruction::SetAssetConfig { status, cap_raw },
    )
}

pub fn set_weight_table(
    net: &Network,
    admin: &Pubkey,
    mint: &Pubkey,
    table: vigil::WeightTable,
    risk_params_version: u32,
    risk_params_hash: [u8; 32],
    hedge: vigil::HedgeParams,
) -> Instruction {
    instruction(
        admin_asset(net, admin, mint),
        vigil::instruction::SetWeightTable {
            table,
            risk_params_version,
            risk_params_hash,
            hedge,
        },
    )
}

pub fn set_event_windows(
    net: &Network,
    admin: &Pubkey,
    mint: &Pubkey,
    windows: Vec<vigil::TimeWindow>,
) -> Instruction {
    instruction(
        admin_asset(net, admin, mint),
        vigil::instruction::SetEventWindows { windows },
    )
}

pub fn set_corporate_action_window(
    net: &Network,
    admin: &Pubkey,
    mint: &Pubkey,
    window: vigil::TimeWindow,
) -> Instruction {
    instruction(
        admin_asset(net, admin, mint),
        vigil::instruction::SetCorporateActionWindow { window },
    )
}

pub fn prune_event_windows(net: &Network, mint: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::PruneEventWindows {
            asset: asset_address(&pool_of(net), mint),
        },
        vigil::instruction::PruneEventWindows {},
    )
}

pub fn init_calendar(
    net: &Network,
    admin: &Pubkey,
    first_day: u32,
    last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Instruction {
    let pool = pool_of(net);
    instruction(
        vigil::accounts::InitCalendar {
            admin: *admin,
            pool,
            calendar: calendar_address(&pool),
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::InitCalendar {
            first_day,
            last_day,
            closures,
            early_closes,
        },
    )
}

fn update_calendar(net: &Network, admin: &Pubkey) -> vigil::accounts::UpdateCalendar {
    let pool = pool_of(net);
    vigil::accounts::UpdateCalendar {
        admin: *admin,
        pool,
        calendar: calendar_address(&pool),
    }
}

pub fn replace_calendar(
    net: &Network,
    admin: &Pubkey,
    first_day: u32,
    last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Instruction {
    instruction(
        update_calendar(net, admin),
        vigil::instruction::ReplaceCalendar {
            first_day,
            last_day,
            closures,
            early_closes,
        },
    )
}

pub fn append_calendar(
    net: &Network,
    admin: &Pubkey,
    new_last_day: u32,
    closures: Vec<u32>,
    early_closes: Vec<u32>,
) -> Instruction {
    instruction(
        update_calendar(net, admin),
        vigil::instruction::AppendCalendar {
            new_last_day,
            closures,
            early_closes,
        },
    )
}

pub fn deposit_collateral(
    net: &Network,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    source: &Pubkey,
    amount: u64,
) -> Instruction {
    let pool = pool_of(net);
    let keys = MarginKeys::derive(&pool, owner);
    instruction(
        vigil::accounts::DepositCollateral {
            owner: *owner,
            pool,
            margin_account: keys.margin_account,
            allowed: allowed_address(&pool, owner),
            asset: asset_address(&pool, mint),
            mint: *mint,
            source: *source,
            escrow: escrow_address(&keys.margin_account, mint),
            token_program: *token_program,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::DepositCollateral { amount },
    )
}

/// `withdraw_collateral` with no remaining accounts: enough while the
/// margin account owes nothing (the health accounts are not read then).
pub fn withdraw_collateral(
    net: &Network,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    destination: &Pubkey,
    amount: u64,
) -> Instruction {
    let pool = pool_of(net);
    let keys = MarginKeys::derive(&pool, owner);
    instruction(
        vigil::accounts::WithdrawCollateral {
            owner: *owner,
            pool,
            margin_account: keys.margin_account,
            asset: asset_address(&pool, mint),
            mint: *mint,
            destination: *destination,
            escrow: escrow_address(&keys.margin_account, mint),
            token_program: *token_program,
            phoenix: phoenix_read(net),
            health: health_accounts(net, owner),
        },
        vigil::instruction::WithdrawCollateral { amount },
    )
}

/// `withdraw_collateral` with debt: `after` are the non-empty positions
/// after the withdrawal, in slot order; the GTI and ATB lists follow.
#[allow(clippy::too_many_arguments)]
pub fn withdraw_collateral_with_health(
    net: &Network,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    destination: &Pubkey,
    amount: u64,
    after: &[Pubkey],
) -> Instruction {
    let mut ix = withdraw_collateral(net, owner, mint, token_program, destination, amount);
    ix.accounts.extend(position_pairs(net, after));
    ix.accounts.extend(index_readonly(&net.trader_index));
    ix
}

// ---------------------------------------------------------------------------
// Atomic unwind: sell escrowed shares and repay in one transaction.
// ---------------------------------------------------------------------------

/// The instructions sysvar: remaining account 0 of `begin_unwind`.
pub use vigil::constants::INSTRUCTIONS_SYSVAR_ID;

/// `begin_unwind(amount)`: `amount` raw units of `mint` from the escrow to
/// `destination` (the owner's token account of `mint` under
/// `token_program`), health deferred to a later `end_unwind`. The accounts
/// of `withdraw_collateral`, then the instructions sysvar, read-only.
pub fn begin_unwind(
    net: &Network,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
    destination: &Pubkey,
    amount: u64,
) -> Instruction {
    let mut ix = withdraw_collateral(net, owner, mint, token_program, destination, amount);
    ix.data = anchor_lang::InstructionData::data(&vigil::instruction::BeginUnwind { amount });
    ix.accounts
        .push(AccountMeta::new_readonly(INSTRUCTIONS_SYSVAR_ID, false));
    ix
}

/// `end_unwind()` for `owner`'s margin account, no signer, every account
/// read-only: `held_after` are the margin account's non-empty positions at
/// that point of the transaction, in slot order; the GTI and ATB lists
/// follow their pairs.
pub fn end_unwind(net: &Network, owner: &Pubkey, held_after: &[Pubkey]) -> Instruction {
    let pool = pool_of(net);
    let mut ix = instruction(
        vigil::accounts::ViewHealth {
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            phoenix: phoenix_read(net),
            health: health_accounts(net, owner),
        },
        vigil::instruction::EndUnwind {},
    );
    ix.accounts.extend(position_pairs(net, held_after));
    ix.accounts.extend(index_readonly(&net.trader_index));
    ix
}

/// What one unwind transaction does, for [`unwind`].
#[derive(Clone, Debug)]
pub struct UnwindPlan<'a> {
    pub owner: Pubkey,
    /// The collateral mint sold, its token program, and the owner's token
    /// account of it (where `begin_unwind` sends the shares, and where the
    /// swap takes them from).
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub destination: Pubkey,
    /// Raw units `begin_unwind` takes out of the escrow.
    pub amount: u64,
    /// The owner's USDC account (the swap's output, the repayment's source).
    pub owner_usdc: Pubkey,
    /// USDC atoms repaid from the wallet (`repay` caps it at the debt; 0:
    /// no repayment instruction).
    pub repay: u64,
    /// The margin account's non-empty positions at the end of the
    /// transaction, in slot order (for `end_unwind`; empty after a full exit).
    pub held_after: &'a [Pubkey],
    /// `SetComputeUnitLimit` placed first; `None` when the caller (or the
    /// swap route) sets the budget itself.
    pub compute_unit_limit: Option<u32>,
}

/// One unwind transaction's instructions, in order: the compute budget (if
/// asked), `begin_unwind`, the caller's `swap` instructions as given,
/// `repay(repay, Wallet)`, then `end_unwind`. If `end_unwind` fails, the
/// whole transaction fails. The swap must not contain a top-level `sweep` of
/// this program (`begin_unwind` refuses the transaction).
pub fn unwind(net: &Network, plan: &UnwindPlan, swap: Vec<Instruction>) -> Vec<Instruction> {
    let mut ixs = Vec::with_capacity(swap.len() + 5);
    if let Some(units) = plan.compute_unit_limit {
        ixs.push(compute_unit_limit(units));
    }
    ixs.push(begin_unwind(
        net,
        &plan.owner,
        &plan.mint,
        &plan.token_program,
        &plan.destination,
        plan.amount,
    ));
    ixs.extend(swap);
    if plan.repay > 0 {
        ixs.push(repay(
            net,
            &plan.owner,
            &plan.owner_usdc,
            plan.repay,
            vigil::RepaySource::Wallet,
        ));
    }
    ixs.push(end_unwind(net, &plan.owner, plan.held_after));
    ixs
}

/// `withdraw_from_hedge()`: `rebalance_hedge`'s accounts with the owner as
/// `caller` and `owner_usdc` as `caller_usdc`; `mint` and `perp` are any
/// listed asset of the pool and its perp link (not read). Remaining
/// accounts: the GTI and ATB lists only, writable.
pub fn withdraw_from_hedge(
    net: &Network,
    owner: &Pubkey,
    owner_usdc: &Pubkey,
    mint: &Pubkey,
    perp: &vigil::state::PerpLink,
) -> Instruction {
    let mut ix = rebalance_hedge_with(net, owner, owner_usdc, owner, mint, perp, &[]);
    ix.data = anchor_lang::InstructionData::data(&vigil::instruction::WithdrawFromHedge {});
    ix
}

pub fn migrate_margin_account(net: &Network, payer: &Pubkey, owner: &Pubkey) -> Instruction {
    let pool = pool_of(net);
    instruction(
        vigil::accounts::MigrateMarginAccount {
            payer: *payer,
            pool,
            owner: *owner,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            system_program: SYSTEM_PROGRAM_ID,
        },
        vigil::instruction::MigrateMarginAccount {},
    )
}

// ---------------------------------------------------------------------------
// Valuation.
// ---------------------------------------------------------------------------

pub fn set_valuation_guards(
    net: &Network,
    admin: &Pubkey,
    mint: &Pubkey,
    deviation_limit_bps: u16,
    band_margin_bps: u16,
    corporate_action_threshold_bps: u16,
) -> Instruction {
    instruction(
        admin_asset(net, admin, mint),
        vigil::instruction::SetValuationGuards {
            deviation_limit_bps,
            band_margin_bps,
            corporate_action_threshold_bps,
        },
    )
}

/// `refresh_asset` for the asset of `mint` (the mint account is `mint` itself).
pub fn refresh_asset(net: &Network, mint: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::RefreshAsset {
            asset: asset_address(&pool_of(net), mint),
            mint: *mint,
        },
        vigil::instruction::RefreshAsset {},
    )
}

/// `view_collateral` for `owner`'s margin account, with one `(asset, mint)`
/// pair per mint in `mints` (the margin account's non-empty positions, in
/// slot order) as remaining accounts, all read-only.
pub fn view_collateral(net: &Network, owner: &Pubkey, mints: &[Pubkey]) -> Instruction {
    let pool = pool_of(net);
    let mut ix = instruction(
        vigil::accounts::ViewCollateral {
            pool,
            margin_account: MarginKeys::derive(&pool, owner).margin_account,
            calendar: calendar_address(&pool),
            perp_asset_map: net.perp_asset_map,
        },
        vigil::instruction::ViewCollateral {},
    );
    for mint in mints {
        ix.accounts
            .push(AccountMeta::new_readonly(asset_address(&pool, mint), false));
        ix.accounts.push(AccountMeta::new_readonly(*mint, false));
    }
    ix
}

// ---------------------------------------------------------------------------
// Lender pool.
// ---------------------------------------------------------------------------

fn lender_flow(
    net: &Network,
    lender: &Pubkey,
    lender_usdc: &Pubkey,
) -> vigil::accounts::LenderFlow {
    let pool = PoolKeys::derive(&net.usdc_mint);
    vigil::accounts::LenderFlow {
        lender: *lender,
        pool: pool.pool,
        lender_position: lender_position_address(&pool.pool, lender),
        allowed: allowed_address(&pool.pool, lender),
        usdc_mint: net.usdc_mint,
        usdc_vault: pool.usdc_vault,
        lender_usdc: *lender_usdc,
        token_program: SPL_TOKEN_PROGRAM_ID,
        system_program: SYSTEM_PROGRAM_ID,
    }
}

/// `lend(amount)` from `lender_usdc`, a USDC token account the lender owns.
pub fn lend(net: &Network, lender: &Pubkey, lender_usdc: &Pubkey, amount: u64) -> Instruction {
    instruction(
        lender_flow(net, lender, lender_usdc),
        vigil::instruction::Lend { amount },
    )
}

/// `redeem(shares)` into `lender_usdc`.
pub fn redeem(net: &Network, lender: &Pubkey, lender_usdc: &Pubkey, shares: u128) -> Instruction {
    instruction(
        lender_flow(net, lender, lender_usdc),
        vigil::instruction::Redeem { shares },
    )
}

pub fn accrue(net: &Network, caller: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::PoolCaller {
            caller: *caller,
            pool: pool_of(net),
        },
        vigil::instruction::Accrue {},
    )
}

pub fn accept_admin(net: &Network, caller: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::PoolCaller {
            caller: *caller,
            pool: pool_of(net),
        },
        vigil::instruction::AcceptAdmin {},
    )
}

pub fn propose_admin(net: &Network, admin: &Pubkey, new_admin: &Pubkey) -> Instruction {
    instruction(
        vigil::accounts::SetPoolSwitches {
            admin: *admin,
            pool: pool_of(net),
        },
        vigil::instruction::ProposeAdmin {
            new_admin: *new_admin,
        },
    )
}

pub fn set_lending_params(
    net: &Network,
    admin: &Pubkey,
    params: vigil::LendingParams,
) -> Instruction {
    instruction(
        vigil::accounts::SetPoolSwitches {
            admin: *admin,
            pool: pool_of(net),
        },
        vigil::instruction::SetLendingParams { params },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_lists_follow_the_header_counts() {
        let keys = TraderIndexKeys::with_arenas(1, 1);
        assert_eq!(keys, TraderIndexKeys::headers_only());
        let keys = TraderIndexKeys::with_arenas(3, 2);
        assert_eq!(keys.global_trader_index.len(), 3);
        assert_eq!(keys.active_trader_buffer.len(), 2);
        assert_eq!(keys.global_trader_index[2], global_trader_index_arena(2));
        assert_eq!(keys.active_trader_buffer[1], active_trader_buffer_arena(1));
        // A header reading 0 (corrupt) still yields the header itself.
        assert_eq!(
            TraderIndexKeys::with_arenas(0, 0),
            TraderIndexKeys::headers_only()
        );
    }

    #[test]
    fn header_num_arenas_reads_bytes_52_and_53() {
        let mut data = vec![0u8; 60];
        data[52] = 2;
        assert_eq!(header_num_arenas(&data), Some(2));
        assert_eq!(header_num_arenas(&data[..53]), None);
    }

    #[test]
    fn the_unwind_is_composed_in_order_around_the_swap() {
        let net = Network::mainnet();
        let owner = Pubkey::new_from_array([1; 32]);
        let mint = Pubkey::new_from_array([2; 32]);
        let marker = Instruction {
            program_id: Pubkey::new_from_array([7; 32]),
            accounts: Vec::new(),
            data: vec![42],
        };
        let held = [mint];
        let mut plan = UnwindPlan {
            owner,
            mint,
            token_program: TOKEN_2022_PROGRAM_ID,
            destination: owner,
            amount: 5,
            owner_usdc: owner,
            repay: 9,
            held_after: &held,
            compute_unit_limit: Some(600_000),
        };
        let ixs = unwind(&net, &plan, vec![marker.clone(), marker.clone()]);
        assert_eq!(ixs.len(), 6);
        assert_eq!(ixs[0].program_id, COMPUTE_BUDGET_PROGRAM_ID);
        assert_eq!(
            ixs[1],
            begin_unwind(&net, &owner, &mint, &TOKEN_2022_PROGRAM_ID, &owner, 5)
        );
        assert_eq!(
            (ixs[2].clone(), ixs[3].clone()),
            (marker.clone(), marker.clone())
        );
        assert_eq!(
            ixs[4],
            repay(&net, &owner, &owner, 9, vigil::RepaySource::Wallet)
        );
        assert_eq!(ixs[5], end_unwind(&net, &owner, &held));
        // begin_unwind: withdraw_collateral's 14 accounts then the sysvar.
        let begin = &ixs[1];
        assert_eq!(begin.accounts.len(), 15);
        assert_eq!(
            begin.accounts[14],
            AccountMeta::new_readonly(INSTRUCTIONS_SYSVAR_ID, false)
        );
        // end_unwind: account 1 is the margin account (what begin_unwind
        // looks for), no signer, nothing writable.
        let end = &ixs[5];
        let margin = MarginKeys::derive(&pool_of(&net), &owner).margin_account;
        assert_eq!(end.accounts[1].pubkey, margin);
        assert!(end.accounts.iter().all(|a| !a.is_signer && !a.is_writable));
        assert_eq!(end.accounts.len(), 8 + 2 + 2);

        // No budget, no repayment: begin, swap, end.
        plan.repay = 0;
        plan.compute_unit_limit = None;
        plan.held_after = &[];
        let ixs = unwind(&net, &plan, vec![marker.clone()]);
        assert_eq!(ixs.len(), 3);
        assert_eq!(ixs[1], marker);
        assert_eq!(ixs[2], end_unwind(&net, &owner, &[]));
    }

    #[test]
    fn mainnet_network_is_the_documented_addresses() {
        let net = Network::mainnet();
        assert_eq!(
            net.usdc_mint.to_string(),
            "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
        );
        assert_eq!(
            net.perp_asset_map.to_string(),
            "2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC"
        );
        assert_eq!(
            phoenix_cpi::find_global_vault(&net.phusd_mint).0,
            net.phusd_global_vault
        );
    }
}
