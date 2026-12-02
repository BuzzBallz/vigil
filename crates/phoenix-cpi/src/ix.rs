//! Instruction data encoders and `AccountMeta` builders.
//!
//! Each `encode_*` function returns the exact instruction data; each
//! `*_metas` function returns the exact account list; each builder of the same
//! name without suffix returns the full [`Instruction`]. The account order is
//! also the order in which a caller must pass `AccountInfo`s to
//! `invoke_signed` (any order works for the runtime, but keeping one order
//! makes review mechanical).
//!
//! Discriminators are `sha256("global:<snake_case_name>")[..8]`. Integers are
//! little-endian.

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use crate::ids::{
    EMBER_PROGRAM_ID, EMBER_STATE, EMBER_VAULT, PHOENIX_GLOBAL_CONFIG, PHOENIX_LOG_AUTHORITY,
    PHOENIX_PROGRAM_ID, SPL_TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID,
};

/// `global:register_trader`
pub const DISC_REGISTER_TRADER: [u8; 8] = [0x4b, 0xf3, 0xe0, 0xa7, 0x01, 0x05, 0x33, 0x20];
/// `global:delegate_trader`
pub const DISC_DELEGATE_TRADER: [u8; 8] = [0x03, 0xa4, 0xc0, 0x6a, 0x77, 0x5b, 0x7a, 0xe0];
/// `global:deposit_funds`
pub const DISC_DEPOSIT_FUNDS: [u8; 8] = [0xca, 0x27, 0x34, 0xd3, 0x35, 0x14, 0xfa, 0x58];
/// `global:withdraw_funds`
pub const DISC_WITHDRAW_FUNDS: [u8; 8] = [0xf1, 0x24, 0x1d, 0x6f, 0xd0, 0x1f, 0x68, 0xd9];
/// `global:place_market_order`
pub const DISC_PLACE_MARKET_ORDER: [u8; 8] = [0x5a, 0x76, 0xc0, 0xfc, 0xc0, 0x63, 0x27, 0x91];
/// `global:cancel_all`
pub const DISC_CANCEL_ALL: [u8; 8] = [0x62, 0xbf, 0x4b, 0xdc, 0x73, 0x28, 0x47, 0xed];
/// `global:transfer_collateral`
pub const DISC_TRANSFER_COLLATERAL: [u8; 8] = [0x9d, 0xa3, 0x3f, 0x1b, 0xf2, 0x48, 0xfb, 0x61];
/// Ember `global:deposit`
pub const DISC_EMBER_DEPOSIT: [u8; 8] = [0xf2, 0x23, 0xc6, 0x89, 0x52, 0xe1, 0xf2, 0xb6];
/// Ember `global:withdraw`
pub const DISC_EMBER_WITHDRAW: [u8; 8] = [0xb7, 0x12, 0x46, 0x9c, 0x94, 0x6d, 0xa1, 0x22];

/// `OrderPacket` variant tag of an immediate-or-cancel order.
pub const ORDER_PACKET_KIND_IOC: u8 = 2;
/// `OrderFlags::ReduceOnly`.
pub const ORDER_FLAG_REDUCE_ONLY: u8 = 0x80;
/// Length of [`encode_place_market_order`]'s output when every `Option` is `None`.
pub const MARKET_ORDER_MIN_DATA_LEN: usize = 57;

/// The global trader index and active trader buffer accounts, header first.
///
/// Mainnet and the fixture exchange both have exactly one account of each
/// today ([`crate::GLOBAL_TRADER_INDEX_HEADER`],
/// [`crate::ACTIVE_TRADER_BUFFER_HEADER`]). Phoenix can add overflow arenas;
/// they would follow the header in each slice.
#[derive(Clone, Copy, Debug)]
pub struct TraderIndex<'a> {
    pub global_trader_index: &'a [Pubkey],
    pub active_trader_buffer: &'a [Pubkey],
}

impl TraderIndex<'static> {
    /// The single-header layout in force on mainnet on 2026-12-01.
    pub const HEADERS_ONLY: Self = Self {
        global_trader_index: &[crate::ids::GLOBAL_TRADER_INDEX_HEADER],
        active_trader_buffer: &[crate::ids::ACTIVE_TRADER_BUFFER_HEADER],
    };
}

impl TraderIndex<'_> {
    fn push_writable(&self, metas: &mut Vec<AccountMeta>) {
        for key in self
            .global_trader_index
            .iter()
            .chain(self.active_trader_buffer)
        {
            metas.push(AccountMeta::new(*key, false));
        }
    }

    /// The same lists read-only, for Hawkeye's views.
    pub(crate) fn push_readonly(&self, metas: &mut Vec<AccountMeta>) {
        for key in self
            .global_trader_index
            .iter()
            .chain(self.active_trader_buffer)
        {
            metas.push(AccountMeta::new_readonly(*key, false));
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.global_trader_index.len() + self.active_trader_buffer.len()
    }
}

/// Order side. The discriminants are the wire values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Side {
    Bid = 0,
    Ask = 1,
}

/// What Phoenix does when an order would match the trader's own resting order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SelfTradeBehavior {
    Abort = 0,
    CancelProvide = 1,
    DecrementTake = 2,
}

/// An immediate-or-cancel order packet, the payload of `PlaceMarketOrder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IocOrder {
    pub side: Side,
    /// Worst acceptable price in ticks: a ceiling for a bid, a floor for an
    /// ask. `None` sweeps the book without a limit.
    pub price_in_ticks: Option<u64>,
    pub num_base_lots: u64,
    pub num_quote_lots: Option<u64>,
    pub min_base_lots_to_fill: u64,
    pub min_quote_lots_to_fill: u64,
    pub self_trade_behavior: SelfTradeBehavior,
    pub match_limit: Option<u64>,
    pub client_order_id: u128,
    pub last_valid_slot: Option<u64>,
    /// Sets `OrderFlags::ReduceOnly` (0x80).
    pub reduce_only: bool,
    pub cancel_existing: bool,
}

impl IocOrder {
    /// A plain market order: no minimum fill, no match limit, no expiry.
    pub const fn market(side: Side, num_base_lots: u64, price_in_ticks: Option<u64>) -> Self {
        Self {
            side,
            price_in_ticks,
            num_base_lots,
            num_quote_lots: None,
            min_base_lots_to_fill: 0,
            min_quote_lots_to_fill: 0,
            self_trade_behavior: SelfTradeBehavior::Abort,
            match_limit: None,
            client_order_id: 0,
            last_valid_slot: None,
            reduce_only: false,
            cancel_existing: false,
        }
    }
}

fn push_option_u64(data: &mut Vec<u8>, value: Option<u64>) {
    match value {
        Some(v) => {
            data.push(1);
            data.extend_from_slice(&v.to_le_bytes());
        }
        None => data.push(0),
    }
}

fn disc_and_u64(disc: [u8; 8], value: u64) -> [u8; 16] {
    let mut data = [0u8; 16];
    data[..8].copy_from_slice(&disc);
    data[8..].copy_from_slice(&value.to_le_bytes());
    data
}

// ---------------------------------------------------------------------------
// RegisterTrader
// ---------------------------------------------------------------------------

/// Data: disc, u32 max_positions, u32 preference_bits, u8 pda_index, u8 subaccount_index (18 B).
pub fn encode_register_trader(
    max_positions: u32,
    preference_bits: u32,
    pda_index: u8,
    subaccount_index: u8,
) -> [u8; 18] {
    let mut data = [0u8; 18];
    data[..8].copy_from_slice(&DISC_REGISTER_TRADER);
    data[8..12].copy_from_slice(&max_positions.to_le_bytes());
    data[12..16].copy_from_slice(&preference_bits.to_le_bytes());
    data[16] = pda_index;
    data[17] = subaccount_index;
    data
}

/// 0 Phoenix, 1 log, 2 GC, 3 payer (w,s), 4 authority (**not** a signer),
/// 5 trader account (w), 6 system program.
pub fn register_trader_metas(
    payer: &Pubkey,
    authority: &Pubkey,
    trader_account: &Pubkey,
) -> [AccountMeta; 7] {
    [
        AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false),
        AccountMeta::new_readonly(PHOENIX_LOG_AUTHORITY, false),
        AccountMeta::new_readonly(PHOENIX_GLOBAL_CONFIG, false),
        AccountMeta::new(*payer, true),
        AccountMeta::new_readonly(*authority, false),
        AccountMeta::new(*trader_account, false),
        AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
    ]
}

/// Permissionless: anyone can pay to create the trader account of any authority.
pub fn register_trader(
    payer: &Pubkey,
    authority: &Pubkey,
    trader_account: &Pubkey,
    max_positions: u32,
    preference_bits: u32,
    pda_index: u8,
    subaccount_index: u8,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: register_trader_metas(payer, authority, trader_account).to_vec(),
        data: encode_register_trader(max_positions, preference_bits, pda_index, subaccount_index)
            .to_vec(),
    }
}

// ---------------------------------------------------------------------------
// DelegateTrader
// ---------------------------------------------------------------------------

/// Data: the discriminator only.
pub const fn encode_delegate_trader() -> [u8; 8] {
    DISC_DELEGATE_TRADER
}

/// 0 Phoenix, 1 log, 2 GC, 3 authority (s), 4 trader account (w),
/// 5 new position authority.
pub fn delegate_trader_metas(
    authority: &Pubkey,
    trader_account: &Pubkey,
    new_position_authority: &Pubkey,
) -> [AccountMeta; 6] {
    [
        AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false),
        AccountMeta::new_readonly(PHOENIX_LOG_AUTHORITY, false),
        AccountMeta::new_readonly(PHOENIX_GLOBAL_CONFIG, false),
        AccountMeta::new_readonly(*authority, true),
        AccountMeta::new(*trader_account, false),
        AccountMeta::new_readonly(*new_position_authority, false),
    ]
}

/// Sets the position authority. Passing the authority itself revokes the delegate.
pub fn delegate_trader(
    authority: &Pubkey,
    trader_account: &Pubkey,
    new_position_authority: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: delegate_trader_metas(authority, trader_account, new_position_authority).to_vec(),
        data: encode_delegate_trader().to_vec(),
    }
}

// ---------------------------------------------------------------------------
// DepositFunds / WithdrawFunds
// ---------------------------------------------------------------------------

/// Data: disc, u64 amount (PhUSD atoms).
pub fn encode_deposit_funds(amount: u64) -> [u8; 16] {
    disc_and_u64(DISC_DEPOSIT_FUNDS, amount)
}

/// 0 Phoenix, 1 log, 2 GC (w), 3 authority (s), 4 authority's PhUSD token
/// account (w), 5 trader account (w), 6 PhUSD global vault (w), 7 SPL Token,
/// then GTI (w) and ATB (w), then the optional permission account (w).
pub fn deposit_funds_metas(
    authority: &Pubkey,
    authority_phusd_account: &Pubkey,
    trader_account: &Pubkey,
    phusd_global_vault: &Pubkey,
    index: TraderIndex<'_>,
    permission_account: Option<&Pubkey>,
) -> Vec<AccountMeta> {
    let mut metas = Vec::with_capacity(8 + index.len() + 1);
    metas.push(AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false));
    metas.push(AccountMeta::new_readonly(PHOENIX_LOG_AUTHORITY, false));
    metas.push(AccountMeta::new(PHOENIX_GLOBAL_CONFIG, false));
    metas.push(AccountMeta::new_readonly(*authority, true));
    metas.push(AccountMeta::new(*authority_phusd_account, false));
    metas.push(AccountMeta::new(*trader_account, false));
    metas.push(AccountMeta::new(*phusd_global_vault, false));
    metas.push(AccountMeta::new_readonly(SPL_TOKEN_PROGRAM_ID, false));
    index.push_writable(&mut metas);
    if let Some(permission) = permission_account {
        metas.push(AccountMeta::new(*permission, false));
    }
    metas
}

/// Deposits PhUSD from the authority's token account into its trader account.
pub fn deposit_funds(
    authority: &Pubkey,
    authority_phusd_account: &Pubkey,
    trader_account: &Pubkey,
    phusd_global_vault: &Pubkey,
    index: TraderIndex<'_>,
    permission_account: Option<&Pubkey>,
    amount: u64,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: deposit_funds_metas(
            authority,
            authority_phusd_account,
            trader_account,
            phusd_global_vault,
            index,
            permission_account,
        ),
        data: encode_deposit_funds(amount).to_vec(),
    }
}

/// Data: disc, u64 amount (PhUSD atoms).
pub fn encode_withdraw_funds(amount: u64) -> [u8; 16] {
    disc_and_u64(DISC_WITHDRAW_FUNDS, amount)
}

/// 0 Phoenix, 1 log, 2 GC (w), 3 authority (s), 4 trader account (w),
/// 5 perp asset map (w), 6 PhUSD global vault (w), 7 authority's PhUSD token
/// account (w), 8 SPL Token, then GTI (w) and ATB (w), then the withdraw queue (w).
pub fn withdraw_funds_metas(
    authority: &Pubkey,
    trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    phusd_global_vault: &Pubkey,
    authority_phusd_account: &Pubkey,
    index: TraderIndex<'_>,
    withdraw_queue: &Pubkey,
) -> Vec<AccountMeta> {
    let mut metas = Vec::with_capacity(9 + index.len() + 1);
    metas.push(AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false));
    metas.push(AccountMeta::new_readonly(PHOENIX_LOG_AUTHORITY, false));
    metas.push(AccountMeta::new(PHOENIX_GLOBAL_CONFIG, false));
    metas.push(AccountMeta::new_readonly(*authority, true));
    metas.push(AccountMeta::new(*trader_account, false));
    metas.push(AccountMeta::new(*perp_asset_map, false));
    metas.push(AccountMeta::new(*phusd_global_vault, false));
    metas.push(AccountMeta::new(*authority_phusd_account, false));
    metas.push(AccountMeta::new_readonly(SPL_TOKEN_PROGRAM_ID, false));
    index.push_writable(&mut metas);
    metas.push(AccountMeta::new(*withdraw_queue, false));
    metas
}

/// Withdraws PhUSD from the trader account to the authority's token account.
/// Only the authority can sign; a position authority gets `IncorrectAuthority`.
#[allow(clippy::too_many_arguments)]
pub fn withdraw_funds(
    authority: &Pubkey,
    trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    phusd_global_vault: &Pubkey,
    authority_phusd_account: &Pubkey,
    index: TraderIndex<'_>,
    withdraw_queue: &Pubkey,
    amount: u64,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: withdraw_funds_metas(
            authority,
            trader_account,
            perp_asset_map,
            phusd_global_vault,
            authority_phusd_account,
            index,
            withdraw_queue,
        ),
        data: encode_withdraw_funds(amount).to_vec(),
    }
}

// ---------------------------------------------------------------------------
// Ember
// ---------------------------------------------------------------------------

/// Data: disc, u64 amount (USDC atoms in, PhUSD atoms out, 1:1).
pub fn encode_ember_deposit(amount: u64) -> [u8; 16] {
    disc_and_u64(DISC_EMBER_DEPOSIT, amount)
}

/// Data: disc, `Option<u64>` amount (`01` + u64, or `00` for the whole balance).
pub fn encode_ember_withdraw(amount: Option<u64>) -> Vec<u8> {
    let mut data = Vec::with_capacity(17);
    data.extend_from_slice(&DISC_EMBER_WITHDRAW);
    push_option_u64(&mut data, amount);
    data
}

/// 0 owner (s), 1 ember state, 2 USDC mint, 3 PhUSD mint (w), 4 USDC token
/// account (w), 5 PhUSD token account (w), 6 ember vault (w), 7 SPL Token.
/// The same list serves deposit and withdraw.
pub fn ember_metas(
    owner: &Pubkey,
    usdc_mint: &Pubkey,
    phusd_mint: &Pubkey,
    usdc_account: &Pubkey,
    phusd_account: &Pubkey,
) -> [AccountMeta; 8] {
    [
        AccountMeta::new_readonly(*owner, true),
        AccountMeta::new_readonly(EMBER_STATE, false),
        AccountMeta::new_readonly(*usdc_mint, false),
        AccountMeta::new(*phusd_mint, false),
        AccountMeta::new(*usdc_account, false),
        AccountMeta::new(*phusd_account, false),
        AccountMeta::new(EMBER_VAULT, false),
        AccountMeta::new_readonly(SPL_TOKEN_PROGRAM_ID, false),
    ]
}

/// Wraps USDC into PhUSD.
pub fn ember_deposit(
    owner: &Pubkey,
    usdc_mint: &Pubkey,
    phusd_mint: &Pubkey,
    usdc_account: &Pubkey,
    phusd_account: &Pubkey,
    amount: u64,
) -> Instruction {
    Instruction {
        program_id: EMBER_PROGRAM_ID,
        accounts: ember_metas(owner, usdc_mint, phusd_mint, usdc_account, phusd_account).to_vec(),
        data: encode_ember_deposit(amount).to_vec(),
    }
}

/// Unwraps PhUSD into USDC.
pub fn ember_withdraw(
    owner: &Pubkey,
    usdc_mint: &Pubkey,
    phusd_mint: &Pubkey,
    usdc_account: &Pubkey,
    phusd_account: &Pubkey,
    amount: Option<u64>,
) -> Instruction {
    Instruction {
        program_id: EMBER_PROGRAM_ID,
        accounts: ember_metas(owner, usdc_mint, phusd_mint, usdc_account, phusd_account).to_vec(),
        data: encode_ember_withdraw(amount),
    }
}

// ---------------------------------------------------------------------------
// PlaceMarketOrder / CancelAll
// ---------------------------------------------------------------------------

/// Data: disc, then the borsh `OrderPacket::ImmediateOrCancel`:
/// u8 kind = 2, u8 side, `Option<u64>` price_in_ticks, u64 num_base_lots,
/// `Option<u64>` num_quote_lots, u64 min_base_lots_to_fill,
/// u64 min_quote_lots_to_fill, u8 self_trade_behavior, `Option<u64>`
/// match_limit, [u8; 16] client_order_id, `Option<u64>` last_valid_slot,
/// u8 order_flags, u8 cancel_existing.
pub fn encode_place_market_order(order: &IocOrder) -> Vec<u8> {
    let mut data = Vec::with_capacity(MARKET_ORDER_MIN_DATA_LEN + 4 * 8);
    data.extend_from_slice(&DISC_PLACE_MARKET_ORDER);
    data.push(ORDER_PACKET_KIND_IOC);
    data.push(order.side as u8);
    push_option_u64(&mut data, order.price_in_ticks);
    data.extend_from_slice(&order.num_base_lots.to_le_bytes());
    push_option_u64(&mut data, order.num_quote_lots);
    data.extend_from_slice(&order.min_base_lots_to_fill.to_le_bytes());
    data.extend_from_slice(&order.min_quote_lots_to_fill.to_le_bytes());
    data.push(order.self_trade_behavior as u8);
    push_option_u64(&mut data, order.match_limit);
    data.extend_from_slice(&order.client_order_id.to_le_bytes());
    push_option_u64(&mut data, order.last_valid_slot);
    data.push(if order.reduce_only {
        ORDER_FLAG_REDUCE_ONLY
    } else {
        0
    });
    data.push(u8::from(order.cancel_existing));
    data
}

/// 0 Phoenix, 1 log, 2 GC (w), 3 signer: authority **or** position authority
/// (s), 4 trader account (w), 5 perp asset map (w), then GTI (w) and ATB (w),
/// then the orderbook (w) and the spline collection (w). `PlaceMarketOrder`
/// and `CancelAll` share this list.
pub fn market_action_metas(
    signer: &Pubkey,
    trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    index: TraderIndex<'_>,
    orderbook: &Pubkey,
    spline_collection: &Pubkey,
) -> Vec<AccountMeta> {
    let mut metas = Vec::with_capacity(6 + index.len() + 2);
    metas.push(AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false));
    metas.push(AccountMeta::new_readonly(PHOENIX_LOG_AUTHORITY, false));
    metas.push(AccountMeta::new(PHOENIX_GLOBAL_CONFIG, false));
    metas.push(AccountMeta::new_readonly(*signer, true));
    metas.push(AccountMeta::new(*trader_account, false));
    metas.push(AccountMeta::new(*perp_asset_map, false));
    index.push_writable(&mut metas);
    metas.push(AccountMeta::new(*orderbook, false));
    metas.push(AccountMeta::new(*spline_collection, false));
    metas
}

/// An IOC order on one market, signed by the authority or its delegate.
pub fn place_market_order(
    signer: &Pubkey,
    trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    index: TraderIndex<'_>,
    orderbook: &Pubkey,
    spline_collection: &Pubkey,
    order: &IocOrder,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: market_action_metas(
            signer,
            trader_account,
            perp_asset_map,
            index,
            orderbook,
            spline_collection,
        ),
        data: encode_place_market_order(order),
    }
}

/// Data: the discriminator only.
pub const fn encode_cancel_all() -> [u8; 8] {
    DISC_CANCEL_ALL
}

/// Cancels every resting order of the trader on one market.
pub fn cancel_all(
    signer: &Pubkey,
    trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    index: TraderIndex<'_>,
    orderbook: &Pubkey,
    spline_collection: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: market_action_metas(
            signer,
            trader_account,
            perp_asset_map,
            index,
            orderbook,
            spline_collection,
        ),
        data: encode_cancel_all().to_vec(),
    }
}

// ---------------------------------------------------------------------------
// TransferCollateral
// ---------------------------------------------------------------------------

/// Data: disc, u64 amount (quote lots = PhUSD atoms).
pub fn encode_transfer_collateral(amount: u64) -> [u8; 16] {
    disc_and_u64(DISC_TRANSFER_COLLATERAL, amount)
}

/// 0 Phoenix, 1 log, 2 GC (read-only here, unlike deposit), 3 signer (s),
/// 4 source trader (w), 5 destination trader (w), 6 perp asset map
/// (read-only), then GTI (w) and ATB (w), then the optional permission
/// account (w).
pub fn transfer_collateral_metas(
    signer: &Pubkey,
    source_trader_account: &Pubkey,
    destination_trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    index: TraderIndex<'_>,
    permission_account: Option<&Pubkey>,
) -> Vec<AccountMeta> {
    let mut metas = Vec::with_capacity(7 + index.len() + 1);
    metas.push(AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false));
    metas.push(AccountMeta::new_readonly(PHOENIX_LOG_AUTHORITY, false));
    metas.push(AccountMeta::new_readonly(PHOENIX_GLOBAL_CONFIG, false));
    metas.push(AccountMeta::new_readonly(*signer, true));
    metas.push(AccountMeta::new(*source_trader_account, false));
    metas.push(AccountMeta::new(*destination_trader_account, false));
    metas.push(AccountMeta::new_readonly(*perp_asset_map, false));
    index.push_writable(&mut metas);
    if let Some(permission) = permission_account {
        metas.push(AccountMeta::new(*permission, false));
    }
    metas
}

/// Moves cash collateral between two trader accounts. The source's authority
/// can send to any account (subject to the deposit cooldown); a position
/// authority only to accounts of the same authority.
pub fn transfer_collateral(
    signer: &Pubkey,
    source_trader_account: &Pubkey,
    destination_trader_account: &Pubkey,
    perp_asset_map: &Pubkey,
    index: TraderIndex<'_>,
    permission_account: Option<&Pubkey>,
    amount: u64,
) -> Instruction {
    Instruction {
        program_id: PHOENIX_PROGRAM_ID,
        accounts: transfer_collateral_metas(
            signer,
            source_trader_account,
            destination_trader_account,
            perp_asset_map,
            index,
            permission_account,
        ),
        data: encode_transfer_collateral(amount).to_vec(),
    }
}
