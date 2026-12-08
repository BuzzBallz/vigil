//! `migrate_margin_account`: bring a version 1 `MarginAccount` (the first
//! layout, `docs/g0-local.md`, `MARGIN_ACCOUNT_V1_LEN` bytes), a version 2 one (collateral
//! side, `MARGIN_ACCOUNT_V2_LEN` bytes), a version 3 one (lender pool,
//! `MARGIN_ACCOUNT_V3_LEN` bytes) or a version 4 one (hedging slice,
//! `MARGIN_ACCOUNT_V4_LEN` bytes) to the current layout (version 5, recovery
//! slice: `recovery` appended, `Active`).
//!
//! Older accounts cannot be loaded by any instruction that takes an
//! `Account<MarginAccount>` (the newer fields would read past the end), so
//! this one takes the account unchecked, verifies it by hand, reallocates it,
//! keeps every byte it had, zeroes what was added (empty positions for a
//! version 1 account, no debt for versions 1 and 2, no carry floor for
//! versions 1 to 3, recovery state `Active` for all)
//! and writes `layout_version`. Anyone
//! may pay for it: the result depends only on the account itself.

use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, Transfer};
use anchor_lang::Discriminator;

use crate::constants::{
    MARGIN_ACCOUNT_V1_LEN, MARGIN_ACCOUNT_V2_LEN, MARGIN_ACCOUNT_V3_LEN, MARGIN_ACCOUNT_V4_LEN,
    MARGIN_LAYOUT_VERSION, MARGIN_SEED, POOL_SEED,
};
use crate::error::VigilError;
use crate::events::MarginAccountMigrated;
use crate::state::{MarginAccount, Pool};

#[derive(Accounts)]
pub struct MigrateMarginAccount<'info> {
    /// Pays the rent of the added bytes.
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(seeds = [POOL_SEED, pool.usdc_mint.as_ref()], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,

    /// CHECK: any wallet; only its key is used, in the margin account's seeds.
    pub owner: UncheckedAccount<'info>,

    /// CHECK: checked by the handler (program owner, discriminator, length,
    /// pool and owner fields), and by its seeds here.
    #[account(
        mut,
        seeds = [MARGIN_SEED, pool.key().as_ref(), owner.key().as_ref()],
        bump,
    )]
    pub margin_account: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

/// Length of a current `MarginAccount`, discriminator included.
pub const MARGIN_ACCOUNT_LEN: usize = 8 + MarginAccount::INIT_SPACE;

/// Check that `data` is a version 1, 2, 3 or 4 margin account of `pool` and
/// `owner`, and return its length. A version 2, 3 or 4 account is recognised
/// by its length and its `layout_version` byte (2, 3 or 4).
pub fn check_old_margin_account(
    data: &[u8],
    pool: &Pubkey,
    owner: &Pubkey,
) -> core::result::Result<usize, VigilError> {
    if data.len() == MARGIN_ACCOUNT_LEN && data.get(..8) == Some(MarginAccount::DISCRIMINATOR) {
        return Err(VigilError::MarginAlreadyMigrated);
    }
    let known_layout = data.len() == MARGIN_ACCOUNT_V1_LEN
        || (data.len() == MARGIN_ACCOUNT_V2_LEN && data.get(MARGIN_ACCOUNT_V1_LEN) == Some(&2))
        || (data.len() == MARGIN_ACCOUNT_V3_LEN && data.get(MARGIN_ACCOUNT_V1_LEN) == Some(&3))
        || (data.len() == MARGIN_ACCOUNT_V4_LEN && data.get(MARGIN_ACCOUNT_V1_LEN) == Some(&4));
    if !known_layout
        || data.get(..8) != Some(MarginAccount::DISCRIMINATOR)
        || data.get(8..40) != Some(pool.as_ref())
        || data.get(40..72) != Some(owner.as_ref())
    {
        return Err(VigilError::MarginAccountInvalid);
    }
    Ok(data.len())
}

pub fn handle_migrate_margin_account(ctx: Context<MigrateMarginAccount>) -> Result<()> {
    let margin = ctx.accounts.margin_account.to_account_info();
    require_keys_eq!(*margin.owner, crate::ID, VigilError::MarginAccountInvalid);
    let old_len = {
        let data = margin.try_borrow_data()?;
        check_old_margin_account(&data, &ctx.accounts.pool.key(), ctx.accounts.owner.key)
            .map_err(|code| error!(code))?
    };

    let rent = Rent::get()?.minimum_balance(MARGIN_ACCOUNT_LEN);
    let shortfall = rent.saturating_sub(margin.lamports());
    if shortfall > 0 {
        system_program::transfer(
            CpiContext::new(
                system_program::ID,
                Transfer {
                    from: ctx.accounts.payer.to_account_info(),
                    to: margin.clone(),
                },
            ),
            shortfall,
        )?;
    }
    // `resize` zero-fills the added bytes: empty positions, no debt, no
    // floor. They are zeroed again here so the result never depends on that.
    margin.resize(MARGIN_ACCOUNT_LEN)?;
    {
        let mut data = margin.try_borrow_mut_data()?;
        data.get_mut(old_len..)
            .ok_or(VigilError::MarginAccountInvalid)?
            .fill(0);
        let version = data
            .get_mut(MARGIN_ACCOUNT_V1_LEN)
            .ok_or(VigilError::MarginAccountInvalid)?;
        *version = MARGIN_LAYOUT_VERSION;
    }

    emit!(MarginAccountMigrated {
        margin_account: margin.key(),
        layout_version: MARGIN_LAYOUT_VERSION,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_v1_length_is_the_g0_layout_and_v1_v2_are_recognised() {
        // The fields up to `trade_phusd_bump`, as the first program wrote them.
        #[derive(AnchorSerialize)]
        struct V1 {
            pool: Pubkey,
            owner: Pubkey,
            trade_phusd: Pubkey,
            trade_trader: Pubkey,
            hedge_trader: Pubkey,
            usdc_funded: u64,
            usdc_defunded: u64,
            linked: bool,
            bump: u8,
            trade_bump: u8,
            hedge_bump: u8,
            trade_phusd_bump: u8,
        }
        let v1 = V1 {
            pool: Pubkey::new_from_array([1; 32]),
            owner: Pubkey::new_from_array([2; 32]),
            trade_phusd: Pubkey::default(),
            trade_trader: Pubkey::default(),
            hedge_trader: Pubkey::default(),
            usdc_funded: 0,
            usdc_defunded: 0,
            linked: false,
            bump: 0,
            trade_bump: 0,
            hedge_bump: 0,
            trade_phusd_bump: 0,
        };
        let mut bytes = MarginAccount::DISCRIMINATOR.to_vec();
        v1.serialize(&mut bytes).unwrap();
        assert_eq!(bytes.len(), MARGIN_ACCOUNT_V1_LEN);
        // Version 2 = version 1 + layout byte + 8 positions; version 3 adds
        // `debt_shares: u128`; version 4 `hedge_floor_bps: [u16; 8]`;
        // version 5 `recovery` (one byte).
        assert_eq!(MARGIN_ACCOUNT_V2_LEN, MARGIN_ACCOUNT_V1_LEN + 1 + 8 * 40);
        assert_eq!(MARGIN_ACCOUNT_V3_LEN, MARGIN_ACCOUNT_V2_LEN + 16);
        assert_eq!(MARGIN_ACCOUNT_V4_LEN, MARGIN_ACCOUNT_V3_LEN + 16);
        assert_eq!(MARGIN_ACCOUNT_LEN, MARGIN_ACCOUNT_V4_LEN + 1);
        let (pool, owner) = (v1.pool, v1.owner);
        assert_eq!(
            check_old_margin_account(&bytes, &pool, &owner),
            Ok(MARGIN_ACCOUNT_V1_LEN)
        );
        assert_eq!(
            check_old_margin_account(&bytes, &owner, &pool),
            Err(VigilError::MarginAccountInvalid)
        );
        assert_eq!(
            check_old_margin_account(&bytes[..bytes.len() - 1], &pool, &owner),
            Err(VigilError::MarginAccountInvalid)
        );
        let mut other = bytes.clone();
        other[0] ^= 1;
        assert_eq!(
            check_old_margin_account(&other, &pool, &owner),
            Err(VigilError::MarginAccountInvalid)
        );
        let mut migrated = bytes.clone();
        migrated.resize(MARGIN_ACCOUNT_LEN, 0);
        assert_eq!(
            check_old_margin_account(&migrated, &pool, &owner),
            Err(VigilError::MarginAlreadyMigrated)
        );

        // Version 2: recognised by its length and its layout byte.
        let mut v2 = bytes.clone();
        v2.push(2);
        v2.resize(MARGIN_ACCOUNT_V2_LEN, 7);
        assert_eq!(
            check_old_margin_account(&v2, &pool, &owner),
            Ok(MARGIN_ACCOUNT_V2_LEN)
        );
        assert_eq!(
            check_old_margin_account(&v2, &owner, &pool),
            Err(VigilError::MarginAccountInvalid)
        );
        for version in [0u8, 1, 3, 4] {
            let mut wrong = v2.clone();
            wrong[MARGIN_ACCOUNT_V1_LEN] = version;
            assert_eq!(
                check_old_margin_account(&wrong, &pool, &owner),
                Err(VigilError::MarginAccountInvalid),
                "a {MARGIN_ACCOUNT_V2_LEN}-byte account with layout byte {version}"
            );
        }
        assert_eq!(
            check_old_margin_account(&v2[..MARGIN_ACCOUNT_V2_LEN - 1], &pool, &owner),
            Err(VigilError::MarginAccountInvalid)
        );

        // Version 3: recognised by its length and its layout byte.
        let mut v3 = v2.clone();
        v3[MARGIN_ACCOUNT_V1_LEN] = 3;
        v3.resize(MARGIN_ACCOUNT_V3_LEN, 9);
        assert_eq!(
            check_old_margin_account(&v3, &pool, &owner),
            Ok(MARGIN_ACCOUNT_V3_LEN)
        );
        assert_eq!(
            check_old_margin_account(&v3, &owner, &pool),
            Err(VigilError::MarginAccountInvalid)
        );
        for version in [0u8, 1, 2, 4] {
            let mut wrong = v3.clone();
            wrong[MARGIN_ACCOUNT_V1_LEN] = version;
            assert_eq!(
                check_old_margin_account(&wrong, &pool, &owner),
                Err(VigilError::MarginAccountInvalid),
                "a {MARGIN_ACCOUNT_V3_LEN}-byte account with layout byte {version}"
            );
        }

        // Version 4: recognised by its length and its layout byte.
        let mut v4 = v3.clone();
        v4[MARGIN_ACCOUNT_V1_LEN] = 4;
        v4.resize(MARGIN_ACCOUNT_V4_LEN, 5);
        assert_eq!(
            check_old_margin_account(&v4, &pool, &owner),
            Ok(MARGIN_ACCOUNT_V4_LEN)
        );
        assert_eq!(
            check_old_margin_account(&v4, &owner, &pool),
            Err(VigilError::MarginAccountInvalid)
        );
        for version in [0u8, 1, 2, 3, 5] {
            let mut wrong = v4.clone();
            wrong[MARGIN_ACCOUNT_V1_LEN] = version;
            assert_eq!(
                check_old_margin_account(&wrong, &pool, &owner),
                Err(VigilError::MarginAccountInvalid),
                "a {MARGIN_ACCOUNT_V4_LEN}-byte account with layout byte {version}"
            );
        }
        // A current account is never taken for an old one.
        let mut current = v4.clone();
        current.resize(MARGIN_ACCOUNT_LEN, 0);
        assert_eq!(
            check_old_margin_account(&current, &pool, &owner),
            Err(VigilError::MarginAlreadyMigrated)
        );
    }
}
