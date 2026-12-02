//! Compute-unit limits, from the "Recommended limit" columns of
//! `docs/contracts/program-interface.md` (state of 2026-12-02). Where the
//! interface gives one limit per position count (1 / 4 / 8), the column for
//! the smallest count at least the margin account's is taken. Every
//! transaction the tool builds carries `SetComputeUnitLimit` with this value.

/// The 1.4M-unit transaction maximum.
pub const MAX_TRANSACTION_UNITS: u32 = 1_400_000;

/// A Vigil (or Phoenix) instruction the tool sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    InitPool,
    OpenMarginAccount,
    LinkPhoenix,
    SetPoolSwitches,
    AllowOwner,
    RevokeOwner,
    ListAsset,
    SetAssetConfig,
    SetWeightTable,
    InitCalendar,
    DepositFirst,
    Deposit,
    WithdrawNoDebt,
    WithdrawWithDebt,
    RefreshAsset,
    SetValuationGuards,
    Lend,
    Redeem,
    Accrue,
    SetLendingParams,
    ProposeAdmin,
    AcceptAdmin,
    ViewHealth,
    Borrow,
    WithdrawFromTrade,
    RepayWallet,
    RepayTrade,
    /// `rebalance_hedge`: the largest of grow, top-up and shrink (shrink).
    RebalanceHedge,
    SetHedgeFloor,
    SweepA,
    SweepB,
    SweepC,
    Liquidate,
    RestoreDelegate,
    /// A market order sent straight to Phoenix by the wallet: not in the
    /// interface document; Phoenix's market order measured 159k to 164k CU
    /// on mainnet (`docs/g0-local.md`), so twice that.
    PhoenixMarketOrder,
    /// The Associated Token Account program's `CreateIdempotent` (a
    /// destination that does not exist yet): not in the interface document;
    /// a Token-2022 account with extensions costs more than a legacy one.
    CreateTokenAccount,
}

fn by_positions(positions: usize, limits: [u32; 3]) -> u32 {
    match positions {
        0 | 1 => limits[0],
        2..=4 => limits[1],
        _ => limits[2],
    }
}

/// The recommended limit of one instruction for a margin account holding
/// `positions` collateral positions.
pub fn recommended(kind: Kind, positions: usize) -> u32 {
    use Kind::*;
    match kind {
        InitPool => 80_000,
        OpenMarginAccount => 70_000,
        LinkPhoenix => 60_000,
        SetPoolSwitches => 20_000,
        AllowOwner => 30_000,
        RevokeOwner => 20_000,
        ListAsset => 60_000,
        SetAssetConfig => 40_000,
        SetWeightTable => 50_000,
        InitCalendar => 60_000,
        DepositFirst => 100_000,
        Deposit => 80_000,
        WithdrawNoDebt => 80_000,
        WithdrawWithDebt => by_positions(positions, [250_000, 350_000, 500_000]),
        RefreshAsset => 40_000,
        SetValuationGuards => 40_000,
        Lend | Redeem => 80_000,
        Accrue => 40_000,
        SetLendingParams => 40_000,
        ProposeAdmin | AcceptAdmin => 20_000,
        ViewHealth => by_positions(positions, [200_000, 300_000, 450_000]),
        Borrow | WithdrawFromTrade => by_positions(positions, [300_000, 400_000, 550_000]),
        RepayWallet => 80_000,
        RepayTrade => 200_000,
        RebalanceHedge => by_positions(positions, [750_000, 950_000, 1_150_000]),
        // Raising (values the one position); lowering needs 50,000.
        SetHedgeFloor => 100_000,
        SweepA => by_positions(positions, [300_000, 400_000, 550_000]),
        SweepB => 400_000,
        SweepC => 300_000,
        Liquidate => by_positions(positions, [700_000, 800_000, 950_000]),
        RestoreDelegate => by_positions(positions, [300_000, 400_000, 550_000]),
        PhoenixMarketOrder => 330_000,
        CreateTokenAccount => 40_000,
    }
}

/// The limit of a transaction carrying `kinds`: their sum, at most 1.4M.
pub fn transaction_limit(kinds: &[Kind], positions: usize) -> u32 {
    kinds
        .iter()
        .map(|k| recommended(*k, positions))
        .fold(0u32, u32::saturating_add)
        .min(MAX_TRANSACTION_UNITS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_follow_the_position_count() {
        assert_eq!(recommended(Kind::Borrow, 1), 300_000);
        assert_eq!(recommended(Kind::Borrow, 3), 400_000);
        assert_eq!(recommended(Kind::Borrow, 8), 550_000);
        assert_eq!(recommended(Kind::RebalanceHedge, 1), 750_000);
        // Liquidation and its trim in one transaction, capped at 1.4M.
        assert_eq!(
            transaction_limit(&[Kind::Liquidate, Kind::RebalanceHedge], 1),
            1_400_000
        );
        assert_eq!(transaction_limit(&[Kind::InitPool], 0), 80_000);
    }
}
