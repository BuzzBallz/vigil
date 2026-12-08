//! `plan <scenario>`: the ordered commands of a scenario, each with its
//! expected effect and cost, so a runbook can be followed line by line.
//! Offline: the costs are rent (by the account sizes of the interface
//! document) at a rate per byte, the base fee of one signature per
//! transaction, and the compute-unit limit each transaction sets.

use serde_json::{json, Value};

use crate::cu::{self, Kind};
use crate::error::{CliError, CliResult};
use crate::units::{rent_exempt_lamports_at, sol};

/// Base fee of one signature, lamports.
pub const SIGNATURE_FEE: u64 = 5_000;

/// Account sizes, bytes with discriminator (interface document).
pub mod size {
    pub const POOL: u64 = 472;
    pub const TOKEN_ACCOUNT: u64 = 165;
    /// A Token-2022 escrow of an xStocks mint (required extensions included).
    pub const TOKEN_2022_ESCROW: u64 = 175;
    pub const CALENDAR: u64 = 311;
    pub const ASSET: u64 = 534;
    pub const ALLOWED: u64 = 73;
    pub const LENDER: u64 = 89;
    pub const MARGIN: u64 = 543;
    /// A Phoenix trader account (`scripts/g0-mainnet/RUNBOOK.md`).
    pub const TRADER: u64 = 5_360;
    /// Vigil's address lookup table for one owner and one position: 56
    /// bytes of header and 37 addresses (`scripts/g0-mainnet`, `lut`).
    pub const LOOKUP_TABLE: u64 = 56 + 32 * 37;
}

pub const SCENARIOS: [&str; 4] = ["bootstrap", "onboard", "hedge", "wind-down"];

/// The guarded launch's amounts (scripts/mainnet/GUARDED-LAUNCH.md, sized
/// 2026-12-03 to the smallest that exercises every step; proven on LiteSVM
/// by `tests/minimal_launch.rs`). USDC in whole units.
pub const LAUNCH_LEND_USDC: u64 = 25;
/// Both debt caps: the 10 USDC borrow, the hedge margin (about 0.62 USDC at
/// a 25% floor on TSLAx) and room for a top-up.
pub const LAUNCH_DEBT_CAP_USDC: u64 = 11;
pub const LAUNCH_BORROW_USDC: u64 = 10;
pub const LAUNCH_FLOOR_BPS: u16 = 2_500;
pub const LAUNCH_REPAY_FROM_TRADE_USDC: u64 = 9;

// 25 USDC lent, at most 11 owed: utilisation 44% at the caps, under the 50%
// ceiling, so the caps bind before the ceiling; the borrow fits the caps and
// the repayment from the trading account fits the borrow.
const _: () = assert!(LAUNCH_DEBT_CAP_USDC * 2 < LAUNCH_LEND_USDC);
const _: () = assert!(LAUNCH_BORROW_USDC < LAUNCH_DEBT_CAP_USDC);
const _: () = assert!(LAUNCH_REPAY_FROM_TRADE_USDC < LAUNCH_BORROW_USDC);

struct Step {
    command: String,
    effect: &'static str,
    kinds: Vec<Kind>,
    /// Accounts created (bytes each) whose rent the signer pays.
    creates: Vec<u64>,
    /// Accounts closed whose rent comes back.
    closes: Vec<u64>,
    /// Transactions (0 for a read or an external step).
    transactions: u64,
    note: &'static str,
}

fn step(command: &str, effect: &'static str, kinds: &[Kind], creates: &[u64]) -> Step {
    Step {
        command: command.to_string(),
        effect,
        kinds: kinds.to_vec(),
        creates: creates.to_vec(),
        closes: Vec::new(),
        transactions: u64::from(!kinds.is_empty()),
        note: "",
    }
}

fn read(command: &str, effect: &'static str) -> Step {
    Step {
        command: command.to_string(),
        effect,
        kinds: Vec::new(),
        creates: Vec::new(),
        closes: Vec::new(),
        transactions: 0,
        note: "read only",
    }
}

fn steps(scenario: &str, owner: &str, token: &str) -> CliResult<Vec<Step>> {
    use size::*;
    Ok(match scenario {
        "bootstrap" => vec![
            read("vigil program-check", "the deployed binary is the one built (hash), the upgrade authority is the wallet"),
            read("vigil markets", "the token's perp is found in Phoenix's map, fresh, external outside weekends"),
            step("vigil init-pool --send", "pool, USDC vault, PhUSD transit; guarded; 200 USDC lending cap; no borrowing (debt caps 0)", &[Kind::InitPool], &[POOL, TOKEN_ACCOUNT, TOKEN_ACCOUNT]),
            step(&format!("vigil set-lending --max-total-lent {LAUNCH_LEND_USDC} --max-total-debt {LAUNCH_DEBT_CAP_USDC} --max-debt-per-account {LAUNCH_DEBT_CAP_USDC} --send"), "lending capped at 25 USDC; debt caps 11 USDC for the pool and per account (the 10 USDC borrow, the hedge margin and a top-up); borrowing ceiling 50% unchanged", &[Kind::SetLendingParams], &[]),
            step("vigil init-calendar --send", "NYSE closures and early closes 2026-12-01 to 2027-12-31", &[Kind::InitCalendar], &[CALENDAR]),
            step(&format!("vigil list-asset {token} --cap <the deposit rounded up to 0.001 {token}> --send"), "the token listed on its perp, deposit cap just above the deposit, weights zero", &[Kind::ListAsset], &[ASSET]),
            step(&format!("vigil set-weights {token} --send"), "the calibration's table and hedge margins; the pool's risk-params hash = the file's", &[Kind::SetWeightTable], &[]),
            step(&format!("vigil allow {owner} --send"), "the one owner allowlisted (lend, open, deposit, borrow)", &[Kind::AllowOwner], &[ALLOWED]),
            step(&format!("vigil lend {LAUNCH_LEND_USDC} --send"), "25 USDC lent (the cap: one atom more is refused, 6078); lender position created", &[Kind::Lend], &[LENDER]),
            read("vigil status", "pool cash 25 USDC, 25,000,000,000 shares"),
        ],
        "onboard" => vec![
            Step {
                command: "pnpm --filter @vigil/g0-mainnet run register --send (scripts/g0-mainnet/RUNBOOK.md)".into(),
                effect: "the two Phoenix trader accounts registered and activated by Phoenix's onboarding API",
                kinds: Vec::new(),
                creates: vec![TRADER, TRADER],
                closes: Vec::new(),
                transactions: 2,
                note: "outside this tool; rent not recoverable today",
            },
            step("vigil open-account --send", "margin account and trade PhUSD account", &[Kind::OpenMarginAccount], &[MARGIN, TOKEN_ACCOUNT]),
            step("vigil link-phoenix --send", "both accounts verified; the wallet becomes position authority of the trading account", &[Kind::LinkPhoenix], &[]),
            step(&format!("vigil deposit {token} <about 25 USD: ceil(25 x 10^decimals / mark) raw units, written in {token}> --send"), "about 25 USD of the token in the escrow (created on the first deposit)", &[Kind::DepositFirst], &[TOKEN_2022_ESCROW]),
            Step {
                command: "pnpm --filter @vigil/g0-mainnet run lut --send --keypair <path> (scripts/g0-mainnet/RUNBOOK-UNWIND.md section 3); then VIGIL_LOOKUP_TABLE=<its address> in tools/vigil-cli/.env".into(),
                effect: "Vigil's address lookup table for this owner and the token (37 addresses): rebalance-hedge is 1,243 bytes as a legacy transaction, over Solana's 1,232; through the table it is about 318",
                kinds: Vec::new(),
                creates: vec![LOOKUP_TABLE],
                closes: Vec::new(),
                transactions: 2,
                note: "outside this tool; rent back after deactivate and close (wind-down)",
            },
            read("vigil check-config", "lookup table: active, 37 addresses, authority the wallet"),
            read("vigil clock", "buying power now and in each session"),
            step(&format!("vigil borrow {LAUNCH_BORROW_USDC} --send"), "10 USDC from the pool into the trading account (utilisation 40%, under the 50% ceiling), health-checked", &[Kind::Borrow], &[]),
            step(&format!("vigil trade {} --side buy --lots 2 --limit-usd <ask + 1%> --send", "<PERP>"), "the wallet buys natively on Phoenix (Vigil not in the path)", &[Kind::PhoenixMarketOrder], &[]),
            read("vigil status", "debt 10 USDC, the trading account holds the position"),
        ],
        "hedge" => vec![
            step(&format!("vigil set-hedge-floor {token} {LAUNCH_FLOOR_BPS} --send"), "carry floor 25% of the position's value: about 6.35 USD, 15 TSLA lots, margin about 0.62 USDC (raising needs the pool able to lend the margin now)", &[Kind::SetHedgeFloor], &[]),
            step(&format!("vigil rebalance-hedge --owner {owner} {token} --send"), "short to the floor on the perp; margin lent by the pool into the hedge account, booked as debt; IOC sell within the slippage cap", &[Kind::RebalanceHedge], &[TOKEN_ACCOUNT]),
            read("vigil status", "hedged notional in the health view; a second rebalance is refused NothingToRebalance (6096)"),
            step(&format!("vigil set-hedge-floor {token} 0 --send"), "floor lowered (always allowed)", &[Kind::SetHedgeFloor], &[]),
            step(&format!("vigil rebalance-hedge --owner {owner} {token} --send"), "release: buy reduce-only to 0, all the margin Phoenix lets go back to the pool (no minimum), debt down by what arrived (Phoenix's withdrawal fee may apply)", &[Kind::RebalanceHedge], &[]),
        ],
        "wind-down" => vec![
            step("vigil trade <PERP> --side sell --lots 2 --limit-usd <bid - 1%> --reduce-only --send", "the wallet's own position closed", &[Kind::PhoenixMarketOrder], &[]),
            step(&format!("vigil repay {LAUNCH_REPAY_FROM_TRADE_USDC} --from trade --send"), "9 USDC of the debt repaid from the trading account's cash (Phoenix withdraw, Ember, the pool)", &[Kind::RepayTrade], &[]),
            step("vigil repay all --send", "the rest of the debt (interest, the hedge margin not returned) repaid from the wallet, capped at the debt", &[Kind::RepayWallet], &[]),
            step("vigil withdraw-cash all --send", "trading-account cash back to the wallet through the pool", &[Kind::WithdrawFromTrade], &[]),
            step(&format!("vigil withdraw {token} all --send"), "collateral back to the wallet (no debt: no health read)", &[Kind::WithdrawNoDebt], &[]),
            step("vigil redeem all --send", "the lender's shares redeemed; the insurance reserve and rounding dust stay in the vault", &[Kind::Redeem], &[]),
            Step {
                command: format!("vigil revoke {owner} --send"),
                effect: "allowlist entry closed: its rent comes back to the admin",
                kinds: vec![Kind::RevokeOwner],
                creates: Vec::new(),
                closes: vec![ALLOWED],
                transactions: 1,
                note: "",
            },
            read("vigil status", "debt 0, positions empty, vault = reserve + dust"),
            Step {
                command: "pnpm --filter @vigil/g0-mainnet run lut --deactivate --lut <table> --send --keypair <path>".into(),
                effect: "the lookup table deactivated: no command uses it after the hedge's release",
                kinds: Vec::new(),
                creates: Vec::new(),
                closes: Vec::new(),
                transactions: 1,
                note: "outside this tool",
            },
            Step {
                command: "pnpm --filter @vigil/g0-mainnet run lut --close --lut <table> --send --keypair <path> (at least 513 slots later)".into(),
                effect: "the lookup table closed: its rent back to the wallet",
                kinds: Vec::new(),
                creates: Vec::new(),
                closes: vec![LOOKUP_TABLE],
                transactions: 1,
                note: "outside this tool; refused by the program until the deactivation slot has left the slot hashes",
            },
            Step {
                command: "solana program close <PROGRAM_ID> --bypass-warning (scripts/mainnet/DEPLOY.md)".into(),
                effect: "ProgramData closed: its rent back; the program id can never be used again",
                kinds: Vec::new(),
                creates: Vec::new(),
                closes: Vec::new(),
                transactions: 1,
                note: "irreversible; Vigil's own accounts (pool, vault, transit, calendar, asset, margin, PhUSD accounts, escrow, lender position) have no close instruction: their rent stays locked",
            },
        ],
        other => {
            return Err(CliError::Refused(format!(
                "unknown scenario {other:?}: one of {}",
                SCENARIOS.join(", ")
            )))
        }
    })
}

/// Print the plan of `scenario`; rent at `rent_per_byte` lamports per byte.
pub fn plan(
    out: &mut dyn std::io::Write,
    scenario: &str,
    owner: &str,
    token: &str,
    rent_per_byte: u64,
) -> CliResult<Value> {
    let steps = steps(scenario, owner, token)?;
    let mut rows = Vec::new();
    let (mut total_rent, mut total_back, mut total_fees) = (0u64, 0u64, 0u64);
    let mut lines = vec![format!(
        "=== plan: {scenario} (rent at {rent_per_byte} lamports per byte, {SIGNATURE_FEE} lamports per signature) ==="
    )];
    for (i, s) in steps.iter().enumerate() {
        let rent: u64 = s
            .creates
            .iter()
            .map(|b| rent_exempt_lamports_at(*b, rent_per_byte))
            .sum();
        let back: u64 = s
            .closes
            .iter()
            .map(|b| rent_exempt_lamports_at(*b, rent_per_byte))
            .sum();
        let fees = s.transactions * SIGNATURE_FEE;
        let limit = if s.kinds.is_empty() {
            0
        } else {
            cu::transaction_limit(&s.kinds, 1)
        };
        total_rent += rent;
        total_back += back;
        total_fees += fees;
        lines.push(format!("{:>2}. {}", i + 1, s.command));
        lines.push(format!("    effect : {}", s.effect));
        let mut cost = format!("rent {} SOL, fees {} SOL", sol(rent), sol(fees));
        if back > 0 {
            cost.push_str(&format!(", rent back {} SOL", sol(back)));
        }
        if limit > 0 {
            cost.push_str(&format!(", compute-unit limit {limit}"));
        }
        lines.push(format!("    cost   : {cost}"));
        if !s.note.is_empty() {
            lines.push(format!("    note   : {}", s.note));
        }
        rows.push(json!({"step": i + 1, "command": s.command, "effect": s.effect, "rentLamports": rent, "rentBackLamports": back, "feeLamports": fees, "computeUnitLimit": limit, "note": s.note}));
    }
    lines.push(format!(
        "total  : rent locked {} SOL, rent back {} SOL, fees {} SOL",
        sol(total_rent),
        sol(total_back),
        sol(total_fees)
    ));
    for line in lines {
        // Plan output that cannot be written is not a refusal.
        let _ = writeln!(out, "{line}");
    }
    Ok(
        json!({"scenario": scenario, "steps": rows, "rentLamports": total_rent, "rentBackLamports": total_back, "feeLamports": total_fees}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scenario_prints_and_an_unknown_one_is_refused() {
        for s in SCENARIOS {
            let mut out = Vec::new();
            let v = plan(&mut out, s, "<WALLET>", "TSLAx", 5_080).expect("plan");
            assert!(!v["steps"].as_array().expect("steps").is_empty());
            assert!(String::from_utf8_lossy(&out).contains("effect"));
        }
        let mut out = Vec::new();
        assert!(plan(&mut out, "nope", "", "", 5_080).is_err());
    }

    #[test]
    fn bootstrap_rent_is_the_sum_of_the_accounts_it_creates() {
        let mut out = Vec::new();
        let v = plan(&mut out, "bootstrap", "W", "TSLAx", 6_960).expect("plan");
        let bytes = [472u64, 165, 165, 311, 534, 73, 89];
        let expected: u64 = bytes.iter().map(|b| (b + 128) * 6_960).sum();
        assert_eq!(v["rentLamports"], expected);
    }

    #[test]
    fn the_lookup_table_is_rent_that_comes_back() {
        let at = |s: &str| {
            let mut out = Vec::new();
            plan(&mut out, s, "W", "TSLAx", 5_080).expect("plan")
        };
        // 1,240 bytes: 0.00694944 SOL at 5,080 lamports a byte (RUNBOOK-UNWIND.md).
        let table = rent_exempt_lamports_at(size::LOOKUP_TABLE, 5_080);
        assert_eq!(table, 6_949_440);
        let onboard = at("onboard");
        let wind_down = at("wind-down");
        assert_eq!(
            wind_down["rentBackLamports"],
            json!(table + rent_exempt_lamports_at(size::ALLOWED, 5_080))
        );
        let created: u64 = [
            size::TRADER,
            size::TRADER,
            size::MARGIN,
            size::TOKEN_ACCOUNT,
            size::LOOKUP_TABLE,
            size::TOKEN_2022_ESCROW,
        ]
        .iter()
        .map(|b| rent_exempt_lamports_at(*b, 5_080))
        .sum();
        assert_eq!(onboard["rentLamports"], json!(created));
    }

    #[test]
    fn the_plan_carries_the_launch_amounts() {
        let text = |s: &str| {
            let mut out = Vec::new();
            plan(&mut out, s, "W", "TSLAx", 5_080).expect("plan");
            String::from_utf8_lossy(&out).into_owned()
        };
        let bootstrap = text("bootstrap");
        assert!(bootstrap.contains(
            "set-lending --max-total-lent 25 --max-total-debt 11 --max-debt-per-account 11 --send"
        ));
        assert!(bootstrap.contains("vigil lend 25 --send"));
        assert!(text("onboard").contains("vigil borrow 10 --send"));
        assert!(text("onboard").contains("run lut --send"));
        assert!(text("wind-down").contains("run lut --close"));
        assert!(text("hedge").contains("vigil set-hedge-floor TSLAx 2500 --send"));
        assert!(text("wind-down").contains("vigil repay 9 --from trade --send"));
    }
}
