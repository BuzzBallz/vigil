//! `migrate_margin_account`: bring a version 1 `MarginAccount` (the G0
//! layout, `MARGIN_ACCOUNT_V1_LEN` bytes) to the current layout.
//!
//! Version 1 accounts cannot be loaded by any instruction that takes an
//! `Account<MarginAccount>` (the collateral fields would read past the end),
//! so this one takes the account unchecked, verifies it by hand, reallocates
//! it, and writes `layout_version` with empty positions. Anyone may pay for
//! it: the result depends only on the account itself.

use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, Transfer};
use anchor_lang::Discriminator;

use crate::constants::{MARGIN_ACCOUNT_V1_LEN, MARGIN_LAYOUT_VERSION, MARGIN_SEED, POOL_SEED};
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

/// Check that `data` is a version 1 margin account of `pool` and `owner`.
pub fn check_v1_margin_account(
    data: &[u8],
    pool: &Pubkey,
    owner: &Pubkey,
) -> core::result::Result<(), VigilError> {
    if data.len() == MARGIN_ACCOUNT_LEN && data.get(..8) == Some(MarginAccount::DISCRIMINATOR) {
        return Err(VigilError::MarginAlreadyMigrated);
    }
    if data.len() != MARGIN_ACCOUNT_V1_LEN
        || data.get(..8) != Some(MarginAccount::DISCRIMINATOR)
        || data.get(8..40) != Some(pool.as_ref())
        || data.get(40..72) != Some(owner.as_ref())
    {
        return Err(VigilError::MarginAccountInvalid);
    }
    Ok(())
}

pub fn handle_migrate_margin_account(ctx: Context<MigrateMarginAccount>) -> Result<()> {
    let margin = ctx.accounts.margin_account.to_account_info();
    require_keys_eq!(*margin.owner, crate::ID, VigilError::MarginAccountInvalid);
    {
        let data = margin.try_borrow_data()?;
        check_v1_margin_account(&data, &ctx.accounts.pool.key(), ctx.accounts.owner.key)
            .map_err(|code| error!(code))?;
    }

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
    // `resize` zero-fills the added bytes: empty positions.
    margin.resize(MARGIN_ACCOUNT_LEN)?;
    {
        let mut data = margin.try_borrow_mut_data()?;
        let tail = data
            .get_mut(MARGIN_ACCOUNT_V1_LEN..)
            .ok_or(VigilError::MarginAccountInvalid)?;
        tail.fill(0);
        tail[0] = MARGIN_LAYOUT_VERSION;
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
    fn the_v1_length_is_the_g0_layout() {
        // The fields up to `trade_phusd_bump`, as the G0 program wrote them.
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
        assert_eq!(MARGIN_ACCOUNT_LEN, MARGIN_ACCOUNT_V1_LEN + 1 + 8 * 40);
        let (pool, owner) = (v1.pool, v1.owner);
        assert_eq!(check_v1_margin_account(&bytes, &pool, &owner), Ok(()));
        assert_eq!(
            check_v1_margin_account(&bytes, &owner, &pool),
            Err(VigilError::MarginAccountInvalid)
        );
        assert_eq!(
            check_v1_margin_account(&bytes[..bytes.len() - 1], &pool, &owner),
            Err(VigilError::MarginAccountInvalid)
        );
        let mut other = bytes.clone();
        other[0] ^= 1;
        assert_eq!(
            check_v1_margin_account(&other, &pool, &owner),
            Err(VigilError::MarginAccountInvalid)
        );
        let mut migrated = bytes.clone();
        migrated.resize(MARGIN_ACCOUNT_LEN, 0);
        assert_eq!(
            check_v1_margin_account(&migrated, &pool, &owner),
            Err(VigilError::MarginAlreadyMigrated)
        );
    }
}
