//! `init_pool`: the pool state and its two token accounts.
//!
//! Only the upgrade authority of the Vigil program may create a pool. Without
//! that rule the pool of a USDC mint would belong to whoever calls first after
//! the deploy, since its address depends on the mint alone.
//!
//! The check is Anchor's `Program<Vigil>` + `Account<ProgramData>` pattern
//! done by hand on the loader's bytes ([`check_upgrade_authority`]): the same
//! rules, without the bincode deserializer that pattern links into the
//! binary (53,824 bytes at opt-level 3, so 0.37 SOL of deploy rent, measured
//! 2026-12-02).

use anchor_lang::prelude::*;
use anchor_lang::solana_program::bpf_loader_upgradeable;
use anchor_spl::token::{Mint, Token, TokenAccount};
use phoenix_cpi::{find_global_vault, PHOENIX_PROGRAM_ID};

use crate::constants::{POOL_PHUSD_SEED, POOL_SEED, POOL_USDC_SEED};
use crate::error::VigilError;
use crate::events::PoolInitialized;
use crate::state::{Ledger, LendingParams, Pool};

/// `UpgradeableLoaderState::Program` tag (bincode, u32 LE).
const LOADER_STATE_PROGRAM: u32 = 2;
/// `UpgradeableLoaderState::ProgramData` tag (bincode, u32 LE).
const LOADER_STATE_PROGRAM_DATA: u32 = 3;
/// Program account: tag (4) + programdata address (32).
const PROGRAM_ACCOUNT_LEN: usize = 36;
/// ProgramData metadata: tag (4) + slot (8) + `Option<Pubkey>` (1 + 32).
const PROGRAM_DATA_METADATA_LEN: usize = 45;

fn loader_tag(data: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = data.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// Prove that `signer` is the upgrade authority of the program whose program
/// account holds `program_bytes`.
///
/// - The program account must belong to the upgradeable loader and name
///   `program_data_key` as its ProgramData; otherwise `ProgramDataMismatch`.
/// - The ProgramData account must belong to the loader and be in the
///   `ProgramData` state; otherwise `ProgramDataMismatch`.
/// - Its upgrade authority must be `Some(signer)`; a program made immutable
///   (`None`) or another authority gives `NotUpgradeAuthority`.
///
/// The caller binds the program account to `crate::ID` by address.
pub fn check_upgrade_authority(
    program_owner: &Pubkey,
    program_bytes: &[u8],
    program_data_key: &Pubkey,
    program_data_owner: &Pubkey,
    program_data_bytes: &[u8],
    signer: &Pubkey,
) -> core::result::Result<(), VigilError> {
    if *program_owner != bpf_loader_upgradeable::ID
        || program_bytes.len() < PROGRAM_ACCOUNT_LEN
        || loader_tag(program_bytes) != Some(LOADER_STATE_PROGRAM)
        || program_bytes.get(4..PROGRAM_ACCOUNT_LEN) != Some(program_data_key.as_ref())
    {
        return Err(VigilError::ProgramDataMismatch);
    }
    if *program_data_owner != bpf_loader_upgradeable::ID
        || program_data_bytes.len() < PROGRAM_DATA_METADATA_LEN
        || loader_tag(program_data_bytes) != Some(LOADER_STATE_PROGRAM_DATA)
    {
        return Err(VigilError::ProgramDataMismatch);
    }
    // Bytes 4..12 are the deploy slot; 12 is the Option tag; 13..45 the key.
    if program_data_bytes.get(12) != Some(&1)
        || program_data_bytes.get(13..PROGRAM_DATA_METADATA_LEN) != Some(signer.as_ref())
    {
        return Err(VigilError::NotUpgradeAuthority);
    }
    Ok(())
}

#[derive(Accounts)]
pub struct InitPool<'info> {
    /// Pays the rent and becomes the pool admin. Must be the program's upgrade authority.
    #[account(mut)]
    pub admin: Signer<'info>,

    /// CHECK: the Vigil program account itself. Its address is fixed here;
    /// the handler reads which ProgramData account it names.
    #[account(address = crate::ID @ VigilError::ProgramDataMismatch)]
    pub program: UncheckedAccount<'info>,

    /// CHECK: the program's ProgramData, PDA `[vigil::ID]` under the
    /// upgradeable loader. The handler checks that the program account names
    /// it, that the loader owns it, and that its upgrade authority is `admin`.
    /// A program made immutable (no upgrade authority) can never create a pool.
    pub program_data: UncheckedAccount<'info>,

    pub usdc_mint: Box<Account<'info, Mint>>,

    /// Phoenix's collateral mint. Bound to Phoenix by `phoenix_global_vault` below.
    pub phusd_mint: Box<Account<'info, Mint>>,

    #[account(
        init,
        payer = admin,
        space = 8 + Pool::INIT_SPACE,
        seeds = [POOL_SEED, usdc_mint.key().as_ref()],
        bump,
    )]
    pub pool: Box<Account<'info, Pool>>,

    /// The lenders' USDC. Owned by the pool PDA.
    #[account(
        init,
        payer = admin,
        seeds = [POOL_USDC_SEED, pool.key().as_ref()],
        bump,
        token::mint = usdc_mint,
        token::authority = pool,
        token::token_program = token_program,
    )]
    pub usdc_vault: Box<Account<'info, TokenAccount>>,

    /// PhUSD passes through here between Ember and a trade authority. Ember
    /// requires both of its token accounts to be owned by its signer, and the
    /// pool PDA is that signer.
    #[account(
        init,
        payer = admin,
        seeds = [POOL_PHUSD_SEED, pool.key().as_ref()],
        bump,
        token::mint = phusd_mint,
        token::authority = pool,
        token::token_program = token_program,
    )]
    pub phusd_transit: Box<Account<'info, TokenAccount>>,

    /// Phoenix's vault for `phusd_mint`. The handler checks that it is the
    /// PDA `["vault", phusd_mint]` under Phoenix, which is what makes
    /// `phusd_mint` a Phoenix collateral mint rather than an arbitrary one.
    #[account(token::mint = phusd_mint)]
    pub phoenix_global_vault: Box<Account<'info, TokenAccount>>,

    /// CHECK: a Phoenix-owned account created from a keypair, so its address
    /// cannot be derived. It is recorded here and every later instruction
    /// requires this exact address; Phoenix validates its contents.
    #[account(owner = PHOENIX_PROGRAM_ID @ VigilError::PoolAccountMismatch)]
    pub perp_asset_map: UncheckedAccount<'info>,

    /// CHECK: same as `perp_asset_map`.
    #[account(owner = PHOENIX_PROGRAM_ID @ VigilError::PoolAccountMismatch)]
    pub withdraw_queue: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

pub fn handle_init_pool(ctx: Context<InitPool>) -> Result<()> {
    {
        let program = &ctx.accounts.program;
        let program_data = &ctx.accounts.program_data;
        let program_bytes = program.try_borrow_data()?;
        let program_data_bytes = program_data.try_borrow_data()?;
        check_upgrade_authority(
            program.owner,
            &program_bytes,
            program_data.key,
            program_data.owner,
            &program_data_bytes,
            ctx.accounts.admin.key,
        )
        .map_err(|code| error!(code))?;
    }

    let (expected_vault, _) = find_global_vault(&ctx.accounts.phusd_mint.key());
    require_keys_eq!(
        ctx.accounts.phoenix_global_vault.key(),
        expected_vault,
        VigilError::GlobalVaultMismatch
    );

    let pool_key = ctx.accounts.pool.key();
    let pool = &mut ctx.accounts.pool;
    pool.admin = ctx.accounts.admin.key();
    pool.usdc_mint = ctx.accounts.usdc_mint.key();
    pool.phusd_mint = ctx.accounts.phusd_mint.key();
    pool.usdc_vault = ctx.accounts.usdc_vault.key();
    pool.phusd_transit = ctx.accounts.phusd_transit.key();
    pool.phoenix_global_vault = expected_vault;
    pool.perp_asset_map = ctx.accounts.perp_asset_map.key();
    pool.withdraw_queue = ctx.accounts.withdraw_queue.key();
    pool.usdc_funded = 0;
    pool.usdc_defunded = 0;
    pool.bump = ctx.bumps.pool;
    pool.usdc_vault_bump = ctx.bumps.usdc_vault;
    pool.phusd_transit_bump = ctx.bumps.phusd_transit;
    // Guarded launch (P14): allowlist on, nothing paused, no risk parameters yet.
    pool.guarded = true;
    pool.deposits_paused = false;
    pool.borrowing_paused = false;
    pool.risk_params_version = 0;
    pool.risk_params_hash = [0; 32];
    // Lender pool (P01): launch parameters (lending capped at 200 USDC, no
    // borrowing until the debt caps are set), empty books from now.
    pool.pending_admin = Pubkey::default();
    pool.lending = LendingParams::launch();
    pool.ledger = Ledger::new(Clock::get()?.unix_timestamp);

    emit!(PoolInitialized {
        pool: pool_key,
        admin: pool.admin,
        usdc_mint: pool.usdc_mint,
        phusd_mint: pool.phusd_mint,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOADER: Pubkey = bpf_loader_upgradeable::ID;

    fn key(seed: u8) -> Pubkey {
        Pubkey::new_from_array([seed; 32])
    }

    fn program_account(program_data: &Pubkey) -> Vec<u8> {
        let mut data = LOADER_STATE_PROGRAM.to_le_bytes().to_vec();
        data.extend_from_slice(program_data.as_ref());
        data
    }

    /// Metadata as the loader writes it, followed by some program bytes.
    fn program_data_account(authority: Option<&Pubkey>) -> Vec<u8> {
        let mut data = LOADER_STATE_PROGRAM_DATA.to_le_bytes().to_vec();
        data.extend_from_slice(&123u64.to_le_bytes());
        match authority {
            Some(authority) => {
                data.push(1);
                data.extend_from_slice(authority.as_ref());
            }
            None => {
                data.push(0);
                data.extend_from_slice(&[0; 32]);
            }
        }
        data.extend_from_slice(b"\x7fELF program bytes");
        data
    }

    fn check(
        program_owner: &Pubkey,
        program: &[u8],
        program_data_key: &Pubkey,
        program_data_owner: &Pubkey,
        program_data: &[u8],
        signer: &Pubkey,
    ) -> core::result::Result<(), VigilError> {
        check_upgrade_authority(
            program_owner,
            program,
            program_data_key,
            program_data_owner,
            program_data,
            signer,
        )
    }

    #[test]
    fn the_upgrade_authority_is_accepted() {
        // Positive control for every rejection below.
        let (pd, admin) = (key(1), key(2));
        let program = program_account(&pd);
        let data = program_data_account(Some(&admin));
        assert_eq!(
            check(&LOADER, &program, &pd, &LOADER, &data, &admin),
            Ok(())
        );
        // The metadata alone is enough: the check does not read the ELF.
        assert_eq!(
            check(&LOADER, &program, &pd, &LOADER, &data[..45], &admin),
            Ok(())
        );
    }

    #[test]
    fn anyone_else_or_an_immutable_program_is_refused() {
        let (pd, admin) = (key(1), key(2));
        let program = program_account(&pd);
        let data = program_data_account(Some(&admin));
        assert_eq!(
            check(&LOADER, &program, &pd, &LOADER, &data, &key(3)),
            Err(VigilError::NotUpgradeAuthority)
        );
        let immutable = program_data_account(None);
        assert_eq!(
            check(&LOADER, &program, &pd, &LOADER, &immutable, &admin),
            Err(VigilError::NotUpgradeAuthority)
        );
        // `None` with the admin's bytes left in the key field is still `None`.
        let mut none_with_stale_key = program_data_account(Some(&admin));
        none_with_stale_key[12] = 0;
        assert_eq!(
            check(
                &LOADER,
                &program,
                &pd,
                &LOADER,
                &none_with_stale_key,
                &admin
            ),
            Err(VigilError::NotUpgradeAuthority)
        );
    }

    #[test]
    fn a_wrong_or_forged_program_data_account_is_refused() {
        let (pd, admin) = (key(1), key(2));
        let program = program_account(&pd);
        let data = program_data_account(Some(&admin));
        // Another ProgramData than the one the program names, even a genuine one.
        assert_eq!(
            check(&LOADER, &program, &key(9), &LOADER, &data, &admin),
            Err(VigilError::ProgramDataMismatch)
        );
        // The right address, bytes owned by another program.
        assert_eq!(
            check(&LOADER, &program, &pd, &key(7), &data, &admin),
            Err(VigilError::ProgramDataMismatch)
        );
        // Loader-owned but not in the ProgramData state (e.g. a buffer, tag 1).
        let mut buffer = data.clone();
        buffer[..4].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            check(&LOADER, &program, &pd, &LOADER, &buffer, &admin),
            Err(VigilError::ProgramDataMismatch)
        );
        // Too short to hold the metadata.
        assert_eq!(
            check(&LOADER, &program, &pd, &LOADER, &data[..44], &admin),
            Err(VigilError::ProgramDataMismatch)
        );
    }

    #[test]
    fn a_program_account_that_is_not_an_upgradeable_program_is_refused() {
        let (pd, admin) = (key(1), key(2));
        let program = program_account(&pd);
        let data = program_data_account(Some(&admin));
        // Owned by another loader (a non-upgradeable deploy has no ProgramData).
        assert_eq!(
            check(&key(5), &program, &pd, &LOADER, &data, &admin),
            Err(VigilError::ProgramDataMismatch)
        );
        // Not in the Program state.
        let mut not_program = program.clone();
        not_program[..4].copy_from_slice(&LOADER_STATE_PROGRAM_DATA.to_le_bytes());
        assert_eq!(
            check(&LOADER, &not_program, &pd, &LOADER, &data, &admin),
            Err(VigilError::ProgramDataMismatch)
        );
        assert_eq!(
            check(&LOADER, &program[..35], &pd, &LOADER, &data, &admin),
            Err(VigilError::ProgramDataMismatch)
        );
    }
}
