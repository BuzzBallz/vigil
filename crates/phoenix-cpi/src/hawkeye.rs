//! Hawkeye `ViewMargin`: the instruction and its 112-byte return data.
//!
//! Hawkeye is Phoenix's read-only view program. `ViewMargin` computes
//! Phoenix's own margin state of one trader account and returns it with
//! `set_return_data`; Vigil reads the hedge account's equity from it
//! (the health condition: `E` is never recomputed by Vigil). Layout pinned against the
//! SDK's `ViewMarginReturn` (`#[repr(C)]`, rise-public 930d600,
//! `rust/ix/src/hawkeye.rs`) in `tests/pin_against_sdk.rs`.
//!
//! ```text
//!   0..8    magic                         first 8 bytes of sha256("return:phoenix_hawkeye_margin")
//!   8..10   version                       u16 (1)
//!  10..12   position_count                u16
//!  12       risk_state                    u8
//!  13       risk_tier                     u8
//!  14       is_liquidatable               u8
//!  15       padding
//!  16..24   collateral_quote_lots         i64  cash collateral
//!  24..32   effective_collateral          i64  collateral + discounted uPnL + funding
//!  32..40   free_collateral               i64
//!  40..48   withdrawable_collateral       u64
//!  48..56   initial_margin                u64
//!  56..64   maintenance_margin            u64
//!  64..88   cancel, backstop, high-risk margins (u64 each; not read)
//!  88..96   unrealized_pnl                i64
//!  96..104  discounted_unrealized_pnl     i64
//! 104..112  unsettled_funding             i64
//! ```
//!
//! Quote lots are PhUSD atoms, i.e. micro-USD.

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use crate::ids::{HAWKEYE_PROGRAM_ID, PHOENIX_GLOBAL_CONFIG, PHOENIX_PROGRAM_ID};
use crate::ix::TraderIndex;

/// Hawkeye `global:view_margin`.
pub const DISC_VIEW_MARGIN: [u8; 8] = [0xb2, 0x0a, 0x7c, 0xad, 0xec, 0xd2, 0x75, 0x06];
/// Length of `ViewMarginReturn`.
pub const VIEW_MARGIN_RETURN_LEN: usize = 112;
/// First eight bytes of a `ViewMargin` answer.
pub const VIEW_MARGIN_RETURN_MAGIC: [u8; 8] = [0x3f, 0x25, 0xff, 0x3d, 0x9d, 0x5b, 0x5f, 0x95];
/// The only return-data version this decoder accepts.
pub const HAWKEYE_RETURN_VERSION: u16 = 1;

/// 0 Phoenix, 1 global config, then the GTI list and the ATB list, then the
/// perp asset map, then the trader account. All read-only, no signer.
pub fn view_margin_metas(
    perp_asset_map: &Pubkey,
    trader_account: &Pubkey,
    index: TraderIndex<'_>,
) -> Vec<AccountMeta> {
    let mut metas = Vec::with_capacity(4 + index.len());
    metas.push(AccountMeta::new_readonly(PHOENIX_PROGRAM_ID, false));
    metas.push(AccountMeta::new_readonly(PHOENIX_GLOBAL_CONFIG, false));
    index.push_readonly(&mut metas);
    metas.push(AccountMeta::new_readonly(*perp_asset_map, false));
    metas.push(AccountMeta::new_readonly(*trader_account, false));
    metas
}

/// Phoenix's margin view of one trader account. Data: the discriminator only.
pub fn view_margin(
    perp_asset_map: &Pubkey,
    trader_account: &Pubkey,
    index: TraderIndex<'_>,
) -> Instruction {
    Instruction {
        program_id: HAWKEYE_PROGRAM_ID,
        accounts: view_margin_metas(perp_asset_map, trader_account, index),
        data: DISC_VIEW_MARGIN.to_vec(),
    }
}

/// Why bytes are not a `ViewMargin` answer this decoder understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HawkeyeReturnError {
    /// Not exactly [`VIEW_MARGIN_RETURN_LEN`] bytes.
    WrongLength,
    /// The first eight bytes are not [`VIEW_MARGIN_RETURN_MAGIC`].
    WrongMagic,
    /// A version other than [`HAWKEYE_RETURN_VERSION`].
    UnsupportedVersion,
}

/// The fields of a `ViewMargin` answer, in quote lots (micro-USD).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewMargin {
    pub position_count: u16,
    pub risk_state: u8,
    pub risk_tier: u8,
    pub is_liquidatable: bool,
    /// Cash collateral.
    pub collateral: i64,
    /// Collateral plus discounted unrealized PnL plus unsettled funding:
    /// Phoenix's equity of the account. Negative when the account is underwater.
    pub effective_collateral: i64,
    pub free_collateral: i64,
    pub withdrawable_collateral: u64,
    pub initial_margin: u64,
    pub maintenance_margin: u64,
    pub unrealized_pnl: i64,
    pub discounted_unrealized_pnl: i64,
    pub unsettled_funding: i64,
}

fn word(data: &[u8], offset: usize) -> [u8; 8] {
    let mut out = [0u8; 8];
    out.copy_from_slice(&data[offset..offset + 8]);
    out
}

/// Decode a `ViewMargin` answer. The caller checks that the return data
/// came from [`HAWKEYE_PROGRAM_ID`]: bytes alone prove nothing.
pub fn decode_view_margin(data: &[u8]) -> Result<ViewMargin, HawkeyeReturnError> {
    if data.len() != VIEW_MARGIN_RETURN_LEN {
        return Err(HawkeyeReturnError::WrongLength);
    }
    if data[..8] != VIEW_MARGIN_RETURN_MAGIC {
        return Err(HawkeyeReturnError::WrongMagic);
    }
    if u16::from_le_bytes([data[8], data[9]]) != HAWKEYE_RETURN_VERSION {
        return Err(HawkeyeReturnError::UnsupportedVersion);
    }
    let i = |offset: usize| i64::from_le_bytes(word(data, offset));
    let u = |offset: usize| u64::from_le_bytes(word(data, offset));
    Ok(ViewMargin {
        position_count: u16::from_le_bytes([data[10], data[11]]),
        risk_state: data[12],
        risk_tier: data[13],
        is_liquidatable: data[14] != 0,
        collateral: i(16),
        effective_collateral: i(24),
        free_collateral: i(32),
        withdrawable_collateral: u(40),
        initial_margin: u(48),
        maintenance_margin: u(56),
        unrealized_pnl: i(88),
        discounted_unrealized_pnl: i(96),
        unsettled_funding: i(104),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(effective: i64) -> Vec<u8> {
        let mut data = vec![0u8; VIEW_MARGIN_RETURN_LEN];
        data[..8].copy_from_slice(&VIEW_MARGIN_RETURN_MAGIC);
        data[8..10].copy_from_slice(&1u16.to_le_bytes());
        data[24..32].copy_from_slice(&effective.to_le_bytes());
        data
    }

    #[test]
    fn every_malformed_answer_is_an_error_never_a_panic() {
        assert_eq!(
            decode_view_margin(&answer(-7)).map(|v| v.effective_collateral),
            Ok(-7),
            "positive control"
        );
        for len in [0usize, 8, 111, 113] {
            let mut data = answer(1);
            data.resize(len, 0);
            assert_eq!(
                decode_view_margin(&data),
                Err(HawkeyeReturnError::WrongLength)
            );
        }
        let mut wrong = answer(1);
        wrong[0] ^= 1;
        assert_eq!(
            decode_view_margin(&wrong),
            Err(HawkeyeReturnError::WrongMagic)
        );
        let mut version = answer(1);
        version[8] = 2;
        assert_eq!(
            decode_view_margin(&version),
            Err(HawkeyeReturnError::UnsupportedVersion)
        );
    }
}
