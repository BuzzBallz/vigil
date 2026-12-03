//! Test-only program, never deployed: it forwards its instruction to
//! another program by CPI, so that `tests/unwind.rs` can show that
//! `begin_unwind` refuses to run below the top level.
//!
//! Accounts: 0 is the target program; the others are passed to it in order,
//! with the signer and writable flags they arrived with. Data: passed
//! unchanged. Build: `cargo build-sbf --manifest-path tests/cpi-forwarder/Cargo.toml`
//! (writes `target/deploy/vigil_cpi_forwarder.so`).

use anchor_lang::solana_program::account_info::AccountInfo;
use anchor_lang::solana_program::entrypoint::ProgramResult;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke;
use anchor_lang::solana_program::program_error::ProgramError;
use anchor_lang::solana_program::pubkey::Pubkey;

#[cfg(not(feature = "no-entrypoint"))]
anchor_lang::solana_program::entrypoint!(process);

/// Invoke `accounts[0]` with `accounts[1..]` and `data`.
pub fn process(_program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    let (target, rest) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let instruction = Instruction {
        program_id: *target.key,
        accounts: rest
            .iter()
            .map(|a| AccountMeta {
                pubkey: *a.key,
                is_signer: a.is_signer,
                is_writable: a.is_writable,
            })
            .collect(),
        data: data.to_vec(),
    };
    invoke(&instruction, accounts)
}
