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
    // Added with the collateral side (registry, calendar, escrow, allowlist), 2026-12-02. Append only.
    #[msg("No asset account is listed for this mint in this pool")]
    AssetNotListed,
    #[msg("Deposits of this asset are paused")]
    AssetDepositsPaused,
    #[msg("This asset is delisted: withdrawals only")]
    AssetDelisted,
    #[msg("Collateral deposits are paused for the pool")]
    PoolDepositsPaused,
    #[msg("The owner is not on the pool's allowlist")]
    NotAllowlisted,
    #[msg("Mint account is not owned by the asset's token program")]
    MintNotOwnedByTokenProgram,
    #[msg("Token program is not the asset's token program")]
    TokenProgramMismatch,
    #[msg("Mint account data is not an initialized SPL Token or Token-2022 mint")]
    MintDataInvalid,
    #[msg("The mint has a transfer-hook program set")]
    TransferHookSet,
    #[msg("The mint is paused")]
    MintPaused,
    #[msg("The escrow token account is frozen")]
    EscrowFrozen,
    #[msg("The escrow token account is not the margin account's account for this mint")]
    EscrowInvalid,
    #[msg("Deposit would exceed the asset's cap")]
    CapExceeded,
    #[msg("The margin account already holds the maximum number of collateral mints")]
    TooManyCollateralPositions,
    #[msg("Withdrawal exceeds the collateral recorded for this mint")]
    InsufficientCollateral,
    #[msg("USDC advanced to Phoenix has not all come back: withdrawal blocked")]
    FundingOutstanding,
    #[msg("Token account is not the owner's account for this mint")]
    TokenAccountMismatch,
    #[msg("Margin account has the old layout: call migrate_margin_account first")]
    MarginLayoutOutdated,
    #[msg("Margin account already has the current layout")]
    MarginAlreadyMigrated,
    #[msg("Account is not a version 1 margin account of this pool and owner")]
    MarginAccountInvalid,
    #[msg("Size thresholds must be above zero and strictly increasing")]
    InvalidSizeThresholds,
    #[msg("A weight is above 10,000 bps")]
    WeightAboveOne,
    #[msg("An initial weight is above its maintenance weight")]
    InitialAboveMaintenance,
    #[msg("A weight increases with the size tier")]
    WeightIncreasesWithSize,
    #[msg("A hedged weight is below the unhedged weight of its row")]
    HedgedBelowUnhedged,
    #[msg("Risk parameters version is older than the pool's")]
    RiskParamsVersionRegressed,
    #[msg("Same risk parameters version with a different hash")]
    RiskParamsHashMismatch,
    #[msg("A time window must start before it ends")]
    InvalidTimeWindow,
    #[msg("Event windows must be sorted by start, starts unique")]
    EventWindowsNotSorted,
    #[msg("More event windows than an asset can hold")]
    TooManyEventWindows,
    #[msg("Calendar coverage must start on or before its end and may only grow")]
    InvalidCalendarCoverage,
    #[msg("Calendar dates must be sorted and unique")]
    CalendarDatesNotSorted,
    #[msg("A calendar date falls on a Saturday or Sunday")]
    CalendarWeekendDate,
    #[msg("A calendar date is outside the coverage it is written with")]
    CalendarDateOutsideCoverage,
    #[msg("A date is both a full closure and an early close")]
    CalendarDateInBothLists,
    #[msg("More calendar dates than the account can hold")]
    CalendarCapacityExceeded,
    #[msg("Valuation kind not supported yet")]
    ValuationNotSupported,
    #[msg("The calendar does not cover this time: no session, borrowing frozen")]
    CalendarNotCovered,
    #[msg("The mint's ScaledUiAmount multiplier is not a positive finite number")]
    InvalidMultiplier,
    // Added with valuation (PerpAssetMap read, guards, view), 2026-12-02. Append only.
    #[msg("Account is not Phoenix's perp asset map recorded in the pool")]
    PerpAssetMapInvalid,
    #[msg("The asset's perp entry is out of range, tombstoned or not a perp")]
    PerpEntryInvalid,
    #[msg("The perp entry's index or orderbook does not match the asset's perp link")]
    PerpLinkMismatch,
    #[msg("Remaining accounts are not one (asset, mint) pair per collateral position, in order")]
    ValuationAccountsMismatch,
    #[msg("A valuation guard is above 10,000 bps")]
    InvalidValuationGuard,
    // Added with the lender pool (P01), 2026-12-02. Append only.
    #[msg("Rate curve: kink must be 1 to 9,999 bps and the rate at full utilisation at most 10,000 bps")]
    InvalidRateCurve,
    #[msg("Reserve factor is above 10,000 bps")]
    ReserveFactorAboveOne,
    #[msg("A cap is above the program's limit of 10,000,000 USDC")]
    CapAboveLimit,
    #[msg("Lending is paused for the pool")]
    LendingPaused,
    #[msg("Lending would take the lenders' assets above the pool's maximum total lent")]
    LendCapExceeded,
    #[msg("Amount too small: no share would be minted or no USDC paid out")]
    ZeroShares,
    #[msg("Redemption exceeds the shares held")]
    InsufficientShares,
    #[msg("Not enough USDC in the pool account; the amount available is in the logs")]
    InsufficientPoolCash,
    #[msg("Account is not this owner's lender position in this pool")]
    LenderPositionInvalid,
    #[msg("Borrowing is paused for the pool")]
    BorrowingPaused,
    #[msg("New debt would exceed the margin account's debt cap")]
    AccountDebtCapExceeded,
    #[msg("New debt would exceed the pool's total debt cap")]
    TotalDebtCapExceeded,
    #[msg("Signer is not the proposed pool admin")]
    NotPendingAdmin,
    // Added with the health engine and borrowing (P07, P08), 2026-12-02. Append only.
    #[msg("Borrowing ceiling is above 10,000 bps")]
    UtilisationCeilingAboveOne,
    #[msg("Borrowing would take the pool's utilisation above its ceiling")]
    UtilisationCeilingExceeded,
    #[msg("Initial health violated: C_init + E would be below D after this action")]
    InitialHealthViolated,
    #[msg("Hawkeye returned no usable margin view of the hedge account")]
    HedgeEquityUnavailable,
    #[msg(
        "A corporate-action window blocks collateral withdrawal of this asset while debt is owed"
    )]
    CorporateActionWithdrawalBlocked,
    #[msg("Session override must be 0 to 4 (OPEN, EXTENDED, NIGHT, WEEKEND, EVENT)")]
    InvalidSessionOverride,
    #[msg("The margin account owes nothing")]
    NoDebt,
    // Added with the hedging slice (P10, P12), 2026-12-02. Append only.
    #[msg("Hedge parameters out of bounds")]
    InvalidHedgeParams,
    #[msg("The asset has no hedge margin configured")]
    HedgeNotConfigured,
    #[msg("Nothing to rebalance: hedge at target and margin within tolerance")]
    NothingToRebalance,
    #[msg("No new hedge while the price is stale or the band is saturated")]
    HedgePriceUnreliable,
    #[msg("The hedge order filled nothing")]
    HedgeNotFilled,
    #[msg("An earlier collateral position holds the hedge of this perp")]
    HedgePerpShared,
    #[msg("Shrinking the hedge now would leave the account below its initial level")]
    HedgeShrinkUnsafe,
    #[msg("Hedge floor must be at most 10,000 bps, on a position the account holds")]
    InvalidHedgeFloor,
    // Added with the recovery slice (P09, P11), 2026-12-02. Append only.
    #[msg("Sweep slippage cap above its maximum")]
    InvalidSweepSlippage,
    #[msg("Sweep refused: healthy at maintenance if fully hedged")]
    SweepNotAllowed,
    #[msg("Refused while a sweep is open or done")]
    AccountInRecovery,
    #[msg("No position or order on this market")]
    NothingToSweepOnMarket,
    #[msg("Trading account not flat: sweep its markets first")]
    TradeAccountNotFlat,
    #[msg("Market accounts do not match the map entry")]
    SweepMarketMismatch,
    #[msg("No fresh price to limit the closing order")]
    SweepPriceUnavailable,
    #[msg("Swept: nothing left to do")]
    NothingToSweep,
    #[msg("Write-off refused: value can still come back")]
    WriteOffNotAllowed,
    #[msg("No sweep to restore from")]
    RestoreNotAllowed,
    #[msg("Liquidation only in OPEN, external pricing")]
    LiquidationOutsideOpen,
    #[msg("Liquidation refused: stale or deviating price")]
    LiquidationPriceUnreliable,
    #[msg("Liquidation refused: corporate action")]
    LiquidationCorporateAction,
    #[msg("Liquidation refused: account healthy")]
    LiquidationAccountHealthy,
    /// No longer raised (decision of 2 Dec: `liquidate` needs no sweep);
    /// the code stays reserved.
    #[msg("Liquidation refused: not swept")]
    LiquidationNotSwept,
    #[msg("Repay above the liquidation cap (in the logs)")]
    LiquidationAboveCap,
    #[msg("Liquidation would lower health")]
    LiquidationLowersHealth,
    // Added with the atomic unwind (P15), 2026-12-03. Append only.
    #[msg("begin_unwind must be a top-level instruction")]
    UnwindNotTopLevel,
    #[msg("begin_unwind needs the instructions sysvar and a later end_unwind for this account")]
    UnwindEndMissing,
    #[msg("begin_unwind refuses a transaction that carries a sweep")]
    UnwindWithSweep,
    #[msg("The write-off must be a top-level instruction")]
    WriteOffNotTopLevel,
    #[msg("Hedge account holds a position or an order")]
    HedgeAccountNotFlat,
    #[msg("Signer is not the margin account's owner")]
    NotMarginOwner,
}

impl From<crate::sessions::SessionError> for VigilError {
    fn from(_: crate::sessions::SessionError) -> Self {
        // Both causes (a weekday outside the coverage, a timestamp outside
        // 1970 to 9999) mean the same thing to a caller: no session.
        VigilError::CalendarNotCovered
    }
}
