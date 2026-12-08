# Recovery: `sweep`, `restore_delegate`, `liquidate`

**Addendum, 2026-12-03 (afternoon): sizes against the 1,232-byte packet limit** [E, LiteSVM,
`tools/vigil-cli/tests/recovery.rs`, one position]. `liquidate` with the hedge trim in the same
transaction (and the liquidator's collateral account created in it) is **1,422 bytes as legacy**
(38 accounts): an endpoint refuses it. Through Vigil's lookup table for the owner and the asset it
is a v0 transaction of **466 bytes**: 6 accounts static (the liquidator, its USDC and collateral
accounts, Vigil, the Associated Token program, the compute budget), 32 through the table; the state
after it is unchanged to the atom. `sweep` A 1,079, B 1,147, C 1,079 and `restore_delegate` 1,110
bytes fit as legacy with one position; each further position adds 66 bytes, so with three
positions `sweep` B (1,279) and `restore_delegate` (1,242) need the table too [I].

**Addendum, 2026-12-03 (atomic unwind, `docs/unwind.md`): a keeper must call the write-off at the
top level of its transaction**; reached by CPI it is refused with 6122 `WriteOffNotTopLevel`
[E, `tests/unwind.rs::a_write_off_runs_only_at_the_top_level`]. Steps A, B and C are unchanged.

## Addendum, 2026-12-02 about 15:40 Paris: `liquidate` no longer needs a sweep

- **Defect.** As first built, `liquidate` required a swept or never-linked account, and `sweep`
  opens only when a full hedge would not restore maintenance. So an account that a full hedge would
  cure on paper, but whose hedge cannot be placed, could be neither swept nor liquidated while the
  price kept falling. The hedge fails when Phoenix refuses the order (open-interest cap, no depth
  inside the slippage cap) or when the pool cannot fund the margin.
- **Decision [D, 2 Dec].** In `OPEN`, `liquidate` is available on any account unhealthy at
  maintenance, in any recovery state, linked or not. The precondition and its error path are
  removed; 6116 `LiquidationNotSwept` is no longer raised and its code stays reserved.
  - Everything else in `liquidate` is unchanged.
  - `sweep` keeps its strict condition, and the write-off still requires a swept account.
  - Hedging first inside `OPEN` is now keeper policy, not an on-chain guarantee.
- **Binary**: 695,416 B (−272 B).
- **Tests added**, both in `tests/recovery.rs`:
  - `an_unswept_delegated_account_is_liquidated_its_hedge_trimmed_its_owner_and_cash_untouched`. A
    full hedge would suffice on paper (margin +18.19 USDC) and `sweep` is refused. The cap is
    8,108.181513 USDC, matching the written-out computation, and cap + 1 is refused. 82.29804235
    TSLAx are seized, and a `rebalance_hedge` in the same transaction trims the short from 2,500 to
    1,770 lots and returns 1,092.98 USDC of margin. The owner keeps the delegation, and the trading
    account's 2,000 USDC is untouched.
  - `the_deadlock_a_hedge_that_cannot_be_funded_is_resolved_by_liquidation_in_open`. The account's
    debt cap is reached, so `rebalance_hedge` is refused (6081) and `sweep` is refused (6103).
    `liquidate` is accepted up to the cap (cap + 1 refused), and the delegation and trading cash are
    untouched.
- **Tests changed**:
  - The scenario's refusal "liquidate while sweeping" (6116) is removed.
  - `liquidation_needs_open_a_fresh_price_no_corporate_action_and_a_swept_account` is renamed
    `liquidation_needs_open_a_fresh_price_and_no_corporate_action` and loses its unswept refusal.
    Every other refusal is kept.
- **Mutation checks**: 3 run, 3 caught.
  - N1, `liquidate` accepting a healthy account: caught by the scenario.
  - N2 and N3, the swept-or-unlinked precondition put back: caught by each new test.
- **Full check, re-run after this change** [E], all exit 0:
  - `cargo fmt --all -- --check`;
  - `cargo build-sbf`;
  - `cargo test --workspace`: 248 passed, 0 failed (`tests/recovery.rs`: 13);
  - `cargo clippy --workspace --all-targets`: 0 warnings;
  - `pnpm run test`: 14 files, 457 tests passed.

The body below is the receipt of the slice as first built. Where it says `liquidate` needs a swept
account, the addendum supersedes it.

Receipt of 2026-12-02, about 15:30 Paris. Everything here ran on the host, on LiteSVM 0.16 against
the mainnet Phoenix binaries and the SDK's fixture exchange. Nothing was deployed, signed or sent to
a cluster. Labels: [E] executed here, [D] decision, [I] inferred.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`). On
7 Dec one `liquidate` ran there, sent by the liquidator bot (`liquidate-bot-2FxFC69R…`): the
program capped it (cap 1.243284 USDC), took a repayment of 1.2 and paid a 1.64% bonus in seized
TSLAx, 288,477 compute units, with no trim in the transaction. It was staged: the account was
healthy at the market's price, and the admin lowered the collateral's weights for four and a half
minutes so that the program would allow one liquidation; one wallet was the owner, the admin and
the liquidator. `sweep`, `restore_delegate` and the write-off have not run on mainnet. Source:
`docs/launch-facts.md`, sections 3, 4 and 6.

The interface (accounts, steps, refusals, events, compute units) is in
`docs/contracts/program-interface.md`, section "Recovery". The pure rules are in
`programs/vigil/src/recovery.rs` (unit and property tests in `recovery/tests.rs`). The instructions
are in `programs/vigil/src/instructions/recovery.rs`, and the LiteSVM tests in `tests/recovery.rs`.

## What was built

- **`sweep(market: Option<u32>)`**, permissionless, called until it is done. Each call picks its
  step from `MarginAccount.recovery`, a new byte (layout version 5) holding `Active`, `Sweeping` or
  `Swept`.
  - **A.** Allowed only when the account would be unhealthy at maintenance even with every
    position fully hedged, `Σ floor(V · w_hedged,maint) + E < D`. Phoenix `DelegateTrader` is
    called with the trade authority itself, and the result is read back.
  - **B.** Runs per market. The orderbook passed must be the market account of the perp asset map
    entry `market`. It calls `CancelAll`, then sends a reduce-only IOC whose limit is the entry's
    price moved by `pool.lending.sweep_slippage_bps` (a new parameter, set through
    `set_lending_params`).
  - **C.** Runs once the trading account is flat: no perp entry and the HOT bit clear. Phoenix's
    withdrawable amount, at most the debt, goes through Ember into the pool, and the debt falls by
    what arrived.
  - **Write-off**, folded into `sweep`.
- **`restore_delegate`**, signed by the owner. It reuses `borrow`'s account struct.
- **`liquidate(repay_amount)`**, permissionless. Its cap is a pure function. A maintenance-health
  safety check runs after the transfers. It never trades on Phoenix.
- **`revoke_delegate` is removed.** `borrow`, `withdraw_from_trade` and `withdraw_collateral` (with
  debt) now refuse while a sweep is open or done.
- **`phoenix-cpi`** gains `trader_perp_entry` and `trader_perp_activity`, pinned against the SDK's
  decoder.

## Commands and their summary lines [E]

Run from the repository root with the Solana toolchain's `cargo build-sbf` on `PATH`:

```
cargo fmt --all -- --check                                  exit 0 (no output)
cargo build-sbf --manifest-path programs/vigil/Cargo.toml   exit 0, "Finished `release` profile [optimized]"
cargo test --workspace                                      exit 0, 246 passed, 0 failed (25 result lines)
cargo clippy --workspace --all-targets                      exit 0, 0 warnings, "Finished `dev` profile"
pnpm run test                                               exit 0, "Test Files 14 passed (14)", "Tests 457 passed (457)"
VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl     exit 0, IDL regenerated
```

| Suite | Passed | Failed |
|---|---|---|
| program unit tests (`cargo test -p vigil --lib`; 9 in `recovery`) | 104 | 0 |
| `phoenix-cpi` unit + `pin_against_sdk` (one new pin) | 4 + 18 | 0 |
| `tests/recovery.rs` (new) | 11 | 0 |
| every other LiteSVM and host suite (migrated ones included) | 109 | 0 |

## Size and rent [E]

| Item | Value |
|---|---|
| Binary before the slice | 639,688 B |
| Binary after the slice | **695,688 B** (under the 700,000 B target; ceiling not used) |
| ProgramData rent, `(695,688 + 45 + 128) × 6,960` lamports | **4.843 SOL** (4.453 before) |
| `MarginAccount` | 543 B (+1), rent 0.00467 SOL |
| `Pool` | 472 B (+2), rent 0.00418 SOL |

Before the last two cuts the binary was 696,968 B. The cuts: the cap's refusal log no longer uses
`Debug` formatting (−696 B), and the new error messages were shortened (−520 B).

## Compute units [E, fixture]

The test is `tests/recovery.rs::compute_units_for_one_four_and_eight_positions`, on the 695,688 B
binary.

| Step | 1 position | 4 positions | 8 positions | Recommended limit (1 / 4 / 8) |
|---|---|---|---|---|
| `sweep` A | 98,739 | 152,723 | 223,143 | 300k / 400k / 550k |
| `sweep` B | 140,239 | 142,150 | 144,698 | 400k |
| `sweep` C | 110,858 | 112,769 | 115,317 | 300k |
| `sweep` write-off (0 positions) | 69,477 | | | 300k |
| `liquidate` | 352,851 | 406,449 | 471,099 | 700k / 800k / 950k |
| `restore_delegate` | 98,533 | 152,514 | 222,930 | 300k / 400k / 550k |

`rebalance_hedge` in the scenario's liquidation transaction (trim and margin return) used 323,472
CU. On the fixture, `liquidate` plus that rebalance is about 680k for one position and about 1.0M
for eight. The limits leave room for mainnet's dearer Phoenix order and withdraw, but Hawkeye's
`ViewMargin` on mainnet is still unmeasured (see "Hedging" in the interface).

## The scenario's numbers [E]

The test is `scenario_sweep_then_liquidate_and_trim_then_restore_reconcile_to_the_atom`. Every
step is asserted, and balances reconcile to the atom.

| Step | Figures |
|---|---|
| Account at $150 (`OPEN`) | 100 TSLAx ($15,000). 11,500 USDC borrowed, of which 10,775.70 went to the owner's wallet. 25% carry floor: 2,500 lots short, margin 562.50. D = 12,062.50. The owner is long 500 lots of SOL and rests a 10-lot bid at $90 (map entry and HOT bit set). |
| $150, healthy | `sweep` is refused (6103). |
| $115, unhealthy | A full hedge would restore maintenance, so `sweep` is refused (6103). |
| Gap to $100 | Full-hedge margin −463.81 USDC. A third party sends step A. The owner's next order is refused (`IncorrectAuthority`). C too early is refused (6106), as are `borrow`/`withdraw_from_trade` (6104), `liquidate` (6116) and `restore_delegate` (6089). |
| Step B on SOL | Resting bid cancelled. 500 lots sold reduce-only, limit 99,000 ticks. Flat, HOT clear. B again is refused (6105). |
| Step C | 468.8625 USDC came back (withdrawable < debt). D = 11,593.6375. Still unhealthy. |
| Cap | **8,645.646941 USDC**, matching an independent written-out computation with the trim. `f(cap) ≥ 0`, `f(cap − 1) < 0`. `cap + 1` is refused (6117). |
| `liquidate` + `rebalance_hedge`, one transaction | Seized 87.75331645 TSLAx (cap × 1.015 at $100). 12.24668355 TSLAx left. Short 2,500 → 1,224 lots. 1,306.547042 USDC of margin returned. Maintenance health not lower. |
| After | Initial condition met (excess 7.207167 USDC). `liquidate` again is refused (6115). `restore_delegate` succeeds, the owner borrows 1 USDC and trades 1 lot. |

Other measured figures:
- **Write-off** (`a_position_too_small_...`): debt 6,576.057722 USDC written off. The reserve
  absorbed 0.216609 (two days of interest) and the lenders bore 6,575.841113. The lender's share
  value went from 100,001.949486 to 93,426.108375 USDC.
- **Step C with cash above the debt** (`step_c_takes_only_the_debt_...`): the excess stays in the
  trading account and the owner withdraws it after `restore_delegate`.

## Mutation checks [E]

Each mutant was applied, the program rebuilt where needed and the named tests run, then the code
was restored and rebuilt. 14 mutants were run and 14 were caught. M13 survived its first run; that
led to the new test `step_c_takes_only_the_debt_and_the_excess_stays_for_the_owner`, which catches
it.

| Mutant | Caught by |
|---|---|
| M1 sweep condition `<` → `<=` | `the_sweep_condition_at_its_edge` |
| M2 full-hedge credit at the initial level | `the_sweep_condition_at_its_edge`, `..._strictly_harder` |
| M3 burned shares rounded up | `debt_after_repay_is_what_the_pool_books` |
| M4 seizure rounded up | `seizure_rounds_down_and_the_position_limit_is_tight` |
| M5 position limit rounded down | same |
| M6 trim cost dropped from the cap | `the_trim_is_part_of_the_initial_condition` |
| M7 cap check `>` → `>=` | `the_cap_restores_the_initial_condition_...` |
| M8 `OPEN` check removed | `liquidation_needs_open_...` |
| M9 safety check removed | `a_bonus_above_the_haircut_is_refused_...` |
| M10 debt reduced by half the repayment | scenario |
| M11 swept-or-unlinked check loosened to "not Active" | scenario |
| M12 step A does not revoke | scenario |
| M13 step C takes cash beyond the debt | `step_c_takes_only_the_debt_...` |
| M14 `borrow` allowed while swept | `a_swept_account_refuses_cash_and_control_...` |

## Tests migrated from `revoke_delegate`

- `g0_local.rs::g0_scenario`, step f. The admin's revoke is replaced by an outsider's `sweep`, step
  A, taken after a forged gap of SOL to $30 and then restored. The receipt row is now "sweep (step
  A, revokes)". The account stays `Sweeping`, and steps g (release, both repayments, reconciliation)
  pass unchanged.
- `g0_local.rs::only_the_owner_borrows_...`.
  - The "owner signing the admin's instruction" check becomes three checks: a sweep of a healthy
    account is refused (6103), `restore_delegate` with no sweep is refused (6111), and a
    `restore_delegate` signed by an outsider is refused (Anchor 2006).
  - The positive revoke becomes an outsider's sweep after a gap.
- `health.rs::repayment_is_never_blocked`. The revoke becomes a sweep opened after a gap to $40, so
  repayments are now proven in the `Sweeping` state.
- `idl.rs`. `revoke_delegate` and `DelegateRevoked` are out; the three instructions and four
  events are in; the last error is now 6118.

Pinned layouts updated:
- `hedge.rs` migration test: v3 → v5, 543 B.
- `pool.rs` sizes and migration: version 5, recovery `Active`.
- `collateral.rs` sizes: Pool 472, MarginAccount 543.
- `harness_guard.rs`: `recovery/tests.rs` added to the out-of-line test modules.

## Decisions where the design was silent [D]

1. **The `PRE` window at the close.** The last 15 minutes of `OPEN` (the clock's `PRE` overlay)
   count as `OPEN` for `liquidate`. The overlay only lowers weights, the exit clock still says
   `OPEN`, and the token can still be sold. Tested at 15:50 ET (allowed) and 16:00 ET (refused).
2. **`restore_delegate` from `Sweeping`** is allowed under the same initial condition. Once
   `C_init + E ≥ D`, nothing justifies keeping the owner locked out mid-sweep.
3. **Two measures of the initial condition.** `restore_delegate` uses the borrowing measure
   (frozen collateral counts as zero). The cap uses the hedge's measure (frozen counted), because it
   measures risk to remove, not credit to grant.
4. **The cap includes the trim.** It counts the cut of a short larger than the position left, at
   the asset's worst trade cost, because `rebalance_hedge` performs that cut. Without it, a
   liquidation followed by the trim could leave the account just below the initial level.
5. **The position limit buys the whole position**, at `ceil(q·C/A)`. No dust is left to block the
   write-off. At that limit the liquidator pays at least the position's worth with the bonus, so
   the rounding favours the borrower.
6. **The write-off is folded into `sweep`.**
   - "Nothing can come back" from the hedge account means no open perp position and less than 1
     USDC withdrawable (`MIN_MARGIN_RETURN`, the same floor `rebalance_hedge` uses).
   - On a swept account, step C repeats while at least 1 USDC is withdrawable and debt is owed.
7. **Step C takes at most the debt.** The excess stays in the trading account and goes back to the
   owner with `restore_delegate`.
8. **`withdraw_collateral` during recovery** is refused only while debt is owed. Without debt the
   collateral is no longer the pool's (the existing rule "with no debt it always succeeds").
9. **Step B and the HOT bit.** Step B is accepted on any market while the trading account is HOT,
   even without a map entry for that market. That way a resting order the map does not show can
   never leave the sweep stuck.
10. **Step B's limit** is the entry's own price (index, or `min(mark, last index)` when internal)
    moved by the pool's cap. B refuses (6108) when that price is stale. The parameter is pool-level,
    defaults to 100 bps and is capped at 2,000.
11. **One step per call.** Step A does not run B. `SweepProgress` carries the margins only on step
    A.
12. **Price refusals.** `liquidate` refuses on `STALE` or `DEVIATION`. A two-clock disagreement or
    the internal regime refuses as "outside `OPEN`" (6112).
13. **The liquidator's USDC** goes through the legacy SPL Token program (`Program<Token>`), which has
    no transfer fee, so the repayment is booked without measuring the vault.

## Decisions that changed during the build, and observations

1. **The design's liquidation rule: liquidation rarely restores the initial condition.**
   - Under the sweep condition (98% hedged maintenance weight) and the cap rule (restore the
     initial condition, 95% hedged initial weight, 1.5% bonus), a fully hedged account that is
     unhealthy can never be restored: each dollar repaid gains about 2.5 cents against a 3% gap.
   - With the desk's table, a liquidation restores the initial condition only when more than about
     18% of the value is unhedged, and only within a band of `(0.165·u − 0.03)·V` of debt (`u` the
     unhedged share).
   - Elsewhere the cap is the whole position and the write-off follows. The scenario's withdrawal
     amount had to be tuned to land in the band [E].
   - The backtest's convention B did not have this coupling.
2. **Two rules disagreed on the hedge.** The design's supporting instructions say the matching hedge
   is reduced in the same step; the later rules for this slice say `liquidate` does not trade. The
   later rules were followed.
3. **Two rules disagreed on fees.** The design's revenue includes a fee on `liquidate`; the later
   rules for this slice say no caller fee. None was built.
4. **The design's accounts and its liquidation point** give `MarginAccount` no recovery state, and point 6 does not say where
   cash above the debt goes. Both are decided above.
5. **The health condition and the sweep condition.** A hypothetical full hedge would draw margin (`E` and `D` rise
   together). The condition ignores that, which is neutral before trade costs.
6. **Phoenix facts [E] relevant to rules B and C.**
   - A resting order creates a position-map entry at zero base lots and sets the trader's HOT
     capability (GTI/ATB membership).
   - `CancelAll` clears both, and a close removes the entry.
   - Phoenix recomputes the mark inside every trade (a component lags the book), so a forged price
     is rewritten by the next trade.
7. **Test method.** The fixture's book is maker levels at fixed prices, and its spline holds no
   liquidity. `Desk::move_price` therefore moves Phoenix's oracle through the fixture oracle,
   forges the five writes and re-places the maker levels. Without it, no hedge could be opened or
   trimmed near a forged price (Phoenix's margin check fails).
8. `docs/hedge.md`, `docs/g0-local.md` and `docs/g0-predeploy.md` are dated receipts that still
   name the removed `revoke_delegate`.

## Not proven

As written on 2 Dec. Since then one staged `liquidate` has run on mainnet (above); nothing else in
this list has.

- Nothing on mainnet:
  - Hawkeye `ViewMargin` and Phoenix order and withdraw costs there.
  - The $0.50 withdrawal fee in step C. The fixture charges none; with a fee, `received <
    requested` and the debt falls by what arrived, but a tiny withdrawal may fail with
    `NothingWithdrawn`.
- Paths not exercised:
  - a partial fill in step B;
  - step B on a HOT account with no entry for that market;
  - `SweepPriceUnavailable` (6108);
  - step C repeated on a swept account (≥ 1 USDC left with debt);
  - a write-off with hedge dust below 1 USDC;
  - `liquidate` on a never-linked account;
  - `liquidate` with a withheld (saturated-band) hedge, which cannot happen in `OPEN`.
- A liquidation followed by a trim, in one transaction, with eight positions (sum about 1.0M CU on
  the fixture).
- Migration v4 → v5 of an account written by the previous binary (tested on a truncated current
  account).
- The pause of a real xStocks mint. The pausable extension's byte is forged; the program's
  `MintPaused` refusal comes before the transfer.
