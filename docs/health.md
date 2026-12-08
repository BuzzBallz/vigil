# Health engine and borrowing: receipt, 2026-12-02

> **Addendum, 2026-12-03: a hedge the program placed gives no borrowing power** [D 3 Dec, E].
> The backtest found that hedge relief counted in `C_init` whoever placed the hedge: after an
> earnings night the still-hedged account showed more credit than an unhedged one, the owner
> borrowed against it, and the hedge could then never be released. Now `health.rs` keeps three
> measures: **maintenance** (unchanged, full relief), **restoring** (`credit_init_all`: initial
> weights, full relief, frozen counted; unchanged; `rebalance_hedge`'s target and shrink, the
> liquidation cap) and **borrowing** (`C_init`: frozen = 0 as before, and per position the hedged
> notional earning the hedged weight capped at `floor(V_init · hedge_floor_bps / 10,000)`, rounded
> down). `borrow`, `withdraw_from_trade`, `withdraw_collateral` with debt and `restore_delegate`
> are judged on the borrowing measure (no instruction code changed: `Health::initial_ok` now reads
> it); `rebalance_hedge`, `sweep`, `liquidate` and the write-off keep theirs. `view_health`: same
> size and offsets; `C_init`, the initial excess and status bit 0 are the borrowing measure; status
> bit 3 and each position's byte 114 bit 0 say relief was capped; `hedged_init` stays the uncapped
> short; the restoring measure is not exposed (no reserved room for a u64). Pure tests in
> `health/tests.rs` (written-out example, the four properties on 3,000 random accounts with
> positive controls); LiteSVM in `tests/borrowing_measure.rs` (keeper's hedge, exact limit, owner's
> floor, the view under every override). Binary 699,008 B (+1,416). Details: `docs/hedge.md`
> addendum of the same date and `docs/contracts/program-interface.md` ("Health").

What was built: the health engine (`C_init`, `C_maint`, `E`, `D`, the initial and maintenance
conditions of the design) as plain functions plus one on-chain assembly, and the real borrowing path
that replaces the admin scaffolding `fund_trade` / `defund`: `borrow`, `repay` (wallet or trading
account), `withdraw_from_trade`, the health check of `withdraw_collateral`, the read-only
`view_health` with a session override, and hedge margin booked as debt by `move_to_hedge` /
`move_from_hedge`. Nothing was deployed, signed or sent to a cluster. Everything below ran on the
host and on LiteSVM 0.16 against the five pinned mainnet Phoenix binaries.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`), and
the health checks ran there on one account with one position of TSLAx: a `borrow` of 4 USDC on
4 Dec (`borrow-5PnpVtnH…`, 148,924 compute units, no short open), a staged liquidation on 7 Dec on
lowered weights (`liquidate-bot-2FxFC69R…`), a `repay` from the trading account
(`repay-3GiTsh7d…`, 110,991 units) and the withdrawals of the exit (`docs/launch-facts.md`,
section 3). `move_to_hedge` and `move_from_hedge`, named above, were later replaced by
`rebalance_hedge` (`docs/hedge.md`).

Interface: `docs/contracts/program-interface.md` ("Health and borrowing", the `view_health` layout
byte by byte, errors 6087 to 6093, events, compute units). IDL: `docs/contracts/vigil.idl.json`.

## Commands and results (repository root)

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | exit 0, `target/deploy/vigil.so` 609,176 B (SHA-256 `0bec404f23c695c4…`) |
| `cargo test --workspace` | exit 0; 191 Rust tests passed, 0 failed (below) |
| `cargo clippy --workspace --all-targets` | exit 0, no warning |
| `pnpm run test` | exit 0, `Test Files 14 passed (14)`, `Tests 457 passed (457)` |
| `VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl` | IDL regenerated: 35 instructions, 94 errors, 32 events |

`cargo test --workspace` summary lines: phoenix-cpi unit 4 passed (1 new), `pin_against_sdk` 17 passed
(3 new); vigil unit 82 passed (10 new in `health/tests.rs`); `collateral` 19, `collateral_pda_vectors`
2, `fixture_guard` 5, `g0_local` 5, `health` 18 (new), `idl` 1, `pda_vectors` 3 (unchanged),
`perp_asset_map` 3, `pool` 10, `predeploy` 6, `probes` 2, `scaled_ui` 2, `sessions_cross` 3,
`valuation` 9.

## Size and rent

| | Binary | Deploy rent, (bytes + 173) × 6,960 lamports |
|---|---|---|
| Before (lender pool) | 581,664 B | 4.050 SOL |
| After | 609,176 B | 4.241 SOL (about $307 at $72.5/SOL) |
| Change | +27,512 B (budget for this slice: +45,000) | +0.191 SOL |

90,824 B remain under the 700,000 B budget. What kept it small: `fund_trade` and `defund` removed
(two account structs); one account struct (`OwnerCash`) for `borrow`, `repay` and
`withdraw_from_trade`, one (`AdminHedge`) for `move_to_hedge` and `move_from_hedge`; the cash path
(`CashPath`), the health accounts (`HealthAccounts`) and Phoenix's read-only accounts
(`PhoenixRead`) as nested Anchor structs shared by every context; all logic in plain functions
(`health::evaluate`, `cash::fund_trade_account`, `cash::pull_from_trade`); token and Phoenix
accounts as `UncheckedAccount` checked against the recorded addresses. Account sizes: `Pool` 468 →
470 B (`LendingParams.max_utilisation_bps`); others unchanged.

## Compute units (fixture exchange, opt-level "z")

`tests/health.rs::compute_units_for_one_four_and_eight_positions`, a short open in the hedge
account, the 1.6 MB fixture map. Recommended limits are in the interface document.

| Instruction | 1 position | 4 | 8 |
|---|---|---|---|
| `view_health` | 74,223 | 125,431 | 191,705 |
| `view_health` with a session override | 64,540 | 115,745 | 182,015 |
| `borrow` | 137,070 | 185,353 | 248,261 |
| `withdraw_from_trade` | 151,550 | 199,833 | 262,741 |
| `withdraw_collateral`, debt owed | 100,855 | 149,135 | 212,039 |
| `repay` from the wallet | 38,053 | 38,053 | 38,053 |
| `repay` from the trading account | 93,877 | 93,877 | 93,877 |
| `move_to_hedge` | 95,541 | 95,541 | 95,541 |
| `move_from_hedge` (repaying) | 125,972 | 125,972 | 125,972 |

About 16k to 17k CU per extra position (the valuation of each position, as in `view_collateral`).

**Hawkeye `ViewMargin`:** 4,765 CU top level on a trader with no position, 4,870 CU as a CPI inside
`borrow` on an empty hedge account, 10,224 CU top level with one short [E, fixture]. On mainnet it
is not measured: our read-only mainnet measurements of 1 to 2 Dec 2026 put Hawkeye's `view_bbo`
at 171k to 251k CU there, so the limits keep
headroom and must be revised after a mainnet simulation. **Since 4 Dec [E]:** the receipts of the
launch record what whole instructions used on mainnet with one position, Hawkeye's views included:
`borrow` 148,924 CU, `repay` from the trading account 110,991, `rebalance_hedge` 405,415 and
420,202 (`docs/launch-facts.md`, section 3).

## The scenario (`tests/health.rs`)

The real mainnet `TSLAx` mint (Token-2022, multiplier exactly 1.0 at the test instant, Wednesday
2 Dec 2026 15:00 UTC, `OPEN`) listed on the fixture's `SOL` perp ($150): 100 TSLAx = $15,000.
The fixture map's single oracle write per perp is copied into the four other slots at the current
slot after every warp (`desk::freshen_oracles`), so the price reads fresh. Figures checked against
an independent computation in the test:

| Step | `C_init` | `C_maint` | `E` | `D` |
|---|---|---|---|---|
| 100 TSLAx deposited | 12,000 | 12,750 | 0 | 0 |
| `borrow` 4,000 (to the trading account) | 12,000 | 12,750 | 0 | 4,000 |
| the owner buys 10 SOL on the trading account as delegate | 12,000 | 12,750 | 0 | 4,000 |
| `move_to_hedge` 1,000 | 12,000 | 12,750 | 1,000 | 5,000 |
| short 10 SOL in the hedge account (`H` = 1,000 lots × 150,000 ticks × 10 = $1,500) | 12,225 | 12,945 | between 990 and 1,000, equal to Hawkeye's answer top level | 5,000 |

(USDC.) The short adds `(95% − 80%) × 1,500 = 225` initial and `(98% − 85%) × 1,500 = 195`
maintenance credit; `E` is Phoenix's own figure, below 1,000 by the taker fee and the fill below
the mark.

Other tests: the borrow limit found by the pool's pure functions with the index above 1 and one
atom beyond refused; the 50% ceiling exact and one atom beyond, `move_to_hedge` past it, the
setter's bound; the allowlist; nine freeze reasons (stale, deviation, two clocks, reopen, calendar
not covering, corporate action, asset frozen, delisted, pool paused), each with `C_init` 0,
maintenance still counted, borrow / cash / collateral withdrawal refused, both repayments
accepted, then undone with a positive control; repayment from both sources partial and over the
debt; repayment never blocked (everything frozen at once); cash and collateral withdrawals at the
exact limit; the corporate-action rule with and without debt; interest on 40,000 USDC over 30
days (owed 40,230.136987, reserve 23.013698, the lender redeems 100,207.123287 of 100,000 lent,
books equal to the pure function); a long giving no relief; a short counted once for the first
position on its perp, never for another perp; an account pushed below maintenance by a forged
price drop (SOL $150 → $100), unhealthy and refused everything that adds risk, repaying from both
sources back to health; the session override and its isolation; an unlinked account; account
substitutions.

## Migrated tests (decided behaviour change: `fund_trade` / `defund` removed)

| File | Test | Now |
|---|---|---|
| `tests/g0_local.rs` | `g0_scenario` | the pool is lent (not minted into), 100 TSLAx deposited, the owner `borrow`s 5,000; `move_to_hedge` asserted refused on the fixture's cooldown (deposit and transfer in one instruction), then run on mainnet's 0-slot cooldown and booked as debt; `move_from_hedge` repays; `repay` from the trading account, residual (the trading costs) from the wallet; reconciles to the atom |
| `tests/g0_local.rs` | `only_the_pool_admin_can_operate_the_phoenix_accounts` → `only_the_owner_borrows_and_only_the_pool_admin_operates_the_hedge` | `borrow` before link refused with 6007 (was 6004 on `fund_trade`); the admin list without `fund_trade` / `defund`; an outsider cannot borrow on the owner's account; the same substitutions on `borrow` |
| `tests/g0_local.rs` | `defund_returns_exactly_what_phoenix_releases` → `repay_from_the_trading_account_applies_exactly_what_phoenix_releases` | cooldown, more than the collateral, zero, partial, rest, empty: the same cases on `repay` from the trading account |
| `tests/predeploy.rs` | `every_phoenix_instruction_validates_its_trader_index_accounts`, `overflow_arenas_are_passed_through_to_phoenix`, `two_overflow_arenas_per_list_are_passed_through_in_order` | the instruction set is `borrow`, `move_to_hedge`, `hedge_order`, `move_from_hedge`, `withdraw_from_trade`, `repay` (was `fund_trade`, …, `defund`) |
| `tests/predeploy.rs` | `move_from_hedge_returns_hedge_collateral_and_only_the_admin_can_send_it` | same refusals; the positive path now repays debt, and with no debt the cash stays in the trading account |
| `tests/pool.rs` | `redemption_is_limited_by_the_cash_while_usdc_is_on_phoenix` | `borrow` 100 (books follow: cash 50, debt shares issued), `repay` from the trading account restores redemption |
| `tests/pool.rs` | `init_pool_writes_the_launch_parameters_and_empty_books` | `Pool` 468 → 470 B; ceiling 5,000 bps by default |
| `tests/collateral.rs` | `withdrawal_requires_no_phoenix_funding_outstanding` → `withdrawal_reads_health_only_while_debt_is_owed` | the counters no longer matter; with (forged) debt the health accounts are read |
| `tests/collateral.rs` | `account_sizes_are_the_ones_the_interface_documents` | `Pool` 470 B |
| `tests/idl.rs` | `committed_idl_matches_the_program` | new instruction set, errors, events |
| `tests/valuation.rs` | `ClockInputs` built with `ClockInputs::real` (no assertion changed) |  |

## Mutation checks (script outside the repository; each mutation built to SBF and run)

| # | Mutation | Test | Result |
|---|---|---|---|
| M1 | frozen collateral counted in `C_init` | `each_freeze_reason_…` | caught |
| M2 | initial check on `C_maint` | `borrow_up_to_the_initial_limit_…` | caught |
| M3 | borrowing ceiling not enforced | `the_borrowing_ceiling_…` | caught |
| M4 | a long gives hedge relief | `a_long_in_the_hedge_account_…` | caught |
| M5 | repayment not capped at the debt | `repay_from_the_wallet_and_…` | caught |
| M6 | `withdraw_from_trade` without the initial check | `cash_leaves_the_trading_account_…` | caught |
| M7 | corporate-action rule skipped on withdrawal | `a_corporate_action_window_…` | caught |
| M8 | band withholding removed (host) | `a_saturated_band_withholds_…` | caught |
| M9 | `move_to_hedge` books no debt | `scenario_…` | caught |
| M10 | wallet repayment booked as the amount asked instead of the measured arrival | `repay_from_the_wallet_and_…` | not caught: equivalent here (the transfer always delivers the capped amount and `reduce_debt` caps what it applies) |

Nine of ten caught; the tree was rebuilt and the suite re-run green after the restore.

## Decisions where the design was silent

1. **`E` is `effective_collateral`** of `ViewMargin` (cash + *discounted* uPnL + unsettled funding),
   signed: negative equity lowers `C + E` by its size; a missing, foreign, wrong-length,
   wrong-magic or wrong-version answer fails the instruction (6090), never reads as 0. An account
   not linked has no hedge account: `E = 0`.
2. **`H`** at `P_init` for the initial credit and at `P_maint` for maintenance; only a short
   (negative base lots) of the hedge account on the perp's `asset_id`; two positions on one perp:
   the whole short to the first in slot order.
3. **"New" hedge relief under a saturated band**: Vigil records no opening time of a short, so it
   cannot separate one placed before saturation from one placed inside it. Relief is withheld from
   the initial credit of that position (`HEDGE_WITHHELD`) and kept for maintenance.
4. **Frozen collateral**: a position with `BORROWING_FROZEN`, and every position while the pool's
   `borrowing_paused` is set, counts 0 in `C_init`. Consequence: under a pause, cash and collateral
   withdrawals with debt need `E ≥ D` (or a repayment first).
5. **Repayment over the debt** is capped before anything moves: the excess stays in the wallet or in
   the trading account. Without debt, `repay` fails with 6093 rather than doing nothing.
6. **`move_to_hedge`** goes pool → trading account → `TransferCollateral` → hedge (the hedge authority
   has no PhUSD account), books the debt with `add_debt` (pause and caps apply, the ceiling does
   not), no health check. **`move_from_hedge`** repays up to the debt from what reaches the pool; the
   rest stays in the trading account.
7. **`withdraw_collateral` with no debt always succeeds** (a rule given for this slice), corporate-action window
   included; with debt the window blocks it (6091) and the initial check runs after the transfer.
8. **Session override**: codes 0 to 4 (`EVENT` = `NIGHT` plus every asset's `EVENT` row); the forced
   session has no `PRE`; the two clocks are taken to agree at the hypothetical instant (internal iff
   `WEEKEND`), since Phoenix's regime then is not observable now; everything else is read as now.
9. **`view_health` record**: per-position `credit_init` is the position's own credit (shown even when
   frozen); the header's `C_init` excludes frozen collateral. Eight positions fill the 1,024-byte
   return-data maximum exactly.
10. **Order of checks in `repay`**: accounts (cash path and lists, or the pool's USDC account) before
    the debt, so a malformed transaction fails on its accounts.
11. **`usdc_funded` / `usdc_defunded`** kept and maintained as information (sent to Phoenix, returned
    to the pool); they decide nothing.

## Decisions that changed during the build

- **The health condition's `E`**: the design wrote "collateral + PnL + funding" — Phoenix's view discounts positive uPnL
  (`effective_collateral`); the undiscounted sum would be above what Phoenix lends against.
- **The $0.50 withdrawal fee**: with the withdraw queue header's `withdrawal_fee`
  forged to 500,000 quote lots (pinned against the SDK's decoder), the mainnet binary's
  `WithdrawFunds` paid the full amount and charged nothing. Where and when Phoenix charges the fee is
  not established; the code applies what reaches the pool either way.
- **Corporate actions**: the design says a corporate action "freezes new borrowing and collateral
  withdrawal"; a later rule says a withdrawal with no debt always succeeds. Implemented the later rule.
- **Hedge margin by `TransferCollateral`**: on Phoenix's deposit cooldown any deposit
  followed by a transfer to another authority is refused; with a non-zero cooldown on mainnet,
  `move_to_hedge` (and a future `top_up_hedge` funded the same way) cannot work in one instruction.
  Mainnet's cooldown is 0 today [E, our read-only mainnet measurements of 1 to 2 Dec 2026].
- **Price rules**: "not granted to new hedges" has no definition the chain can apply (decision 3).
- **Borrowing ceiling**: the ceiling binds `borrow`; whether a pause or the debt caps bind hedge margin is unsaid
  (they do here).
- **The health condition**: the meaning of negative `E` and of two collateral positions on one perp is unsaid
  (decisions 1, 2).

## What is not proven

- Nothing ran on mainnet. Hawkeye's `ViewMargin` cost, layout and `effective_collateral` on a real
  hedge account, and every CU figure on mainnet state, are unmeasured. **Since 4 Dec:** the health
  checks ran on mainnet on one account with one position and a real hedge account, and the receipts
  give whole-instruction CU figures (above); four or eight positions are still unmeasured there.
- The withdrawal-fee path (less arriving than asked) was not exercised: the fixture charged nothing
  even with the fee forged. The code measures arrival; M10 shows the tests cannot tell the two apart.
- Negative `E` was tested on the pure function only, not produced on LiteSVM.
- The band withholding, the internal regime with a short open, and `HEDGE_WITHHELD` were tested on the
  pure function only.
- The trader position decoder is pinned against the SDK on forged bytes and read on LiteSVM accounts
  for perp ids 0 to 2; ids with high bits (mainnet GOLD `0x1_0014`) are matched on the full `asset_id`
  without a live example.
- A queued Phoenix withdrawal (6021) and an Ember conversion other than 1:1 were not exercised.
- Synthetic legacy mints stand in for positions 2 to 8 of the CU measurement.
- `docs/pool.md`, `docs/collateral-side.md` and `docs/g0-predeploy.md` (outside this slice's files)
  still mention `Pool` at 468 B and `fund_trade` / `defund` as current; the TypeScript client and
  scripts were not touched (they do not reference the removed instructions).
