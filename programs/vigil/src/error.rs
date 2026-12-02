//! Program errors. Codes start at 6000 in declaration order; never reorder.

use anchor_lang::prelude::*;

#[error_code]
#[derive(PartialEq, Eq)]
pub enum VigilError {
    #[msg("Amount must be greater than zero")]
    ZeroAmount,
    #[msg("Arithmetic overflow")]
    MathOverflow,
    #[msg("Signer is not the pool admin")]
    NotPoolAdmin,
    #[msg("Account does not match the address recorded in the pool")]
    PoolAccountMismatch,
    #[msg("Account does not match the address recorded in the margin account")]
    MarginAccountMismatch,
    #[msg("Phoenix global vault is not the vault PDA of the collateral mint")]
    GlobalVaultMismatch,
    #[msg("Phoenix accounts are already linked to this margin account")]
    AlreadyLinked,
    #[msg("Phoenix accounts are not linked to this margin account yet")]
    NotLinked,
    #[msg("Trader account is not owned by the Phoenix program")]
    TraderNotOwnedByPhoenix,
    #[msg("Trader account is not the Phoenix PDA of the expected authority")]
    TraderAddressMismatch,
    #[msg("Trader account data is not a Phoenix trader header")]
    TraderDataInvalid,
    #[msg("Trader account authority is not the expected program-derived authority")]
    TraderAuthorityMismatch,
    #[msg("Trader account key field does not match its address")]
    TraderKeyMismatch,
    #[msg("Trader account is not the cross account (pda_index 0, subaccount_index 0)")]
    TraderNotCrossAccount,
    #[msg("Trader account lacks the market, risk-increase, deposit or withdraw capability")]
    TraderCapabilitiesInactive,
    #[msg("Trader account max_positions is outside the accepted range")]
    TraderMaxPositionsOutOfRange,
    #[msg("Trader account allows swaps signed by its position authority")]
    PositionAuthoritySwapEnabled,
    #[msg("Hedge account has a position authority other than its own authority")]
    HedgeAccountDelegated,
    #[msg("Trading account is already delegated to someone other than the owner")]
    TradeAccountDelegatedToStranger,
    #[msg("Phoenix did not apply the expected position authority")]
    DelegationNotApplied,
    #[msg("Ember did not convert at one to one")]
    UnexpectedEmberAmount,
    #[msg("Phoenix paid out nothing for this withdrawal")]
    NothingWithdrawn,
    #[msg("A transit token account did not return to its starting balance")]
    TransitBalanceNotRestored,
    #[msg("Order needs base lots, a limit price, and a minimum fill no larger than its size")]
    InvalidOrder,
    // Added after gate G0 local (2026-12-02). Append only.
    #[msg("Signer is not the upgrade authority of the Vigil program")]
    NotUpgradeAuthority,
    #[msg("Account is not the ProgramData account of the Vigil program")]
    ProgramDataMismatch,
    #[msg("First remaining account is not Phoenix's global trader index header")]
    GlobalTraderIndexMissing,
    #[msg("Phoenix's active trader buffer header does not follow the global trader index list")]
    ActiveTraderBufferMissing,
    #[msg("A global trader index or active trader buffer account is not owned by Phoenix")]
    TraderIndexNotOwnedByPhoenix,
    #[msg("A global trader index or active trader buffer account is not writable")]
    TraderIndexNotWritable,
}
