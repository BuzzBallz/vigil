# Automatic hedge and carry floor: receipt, 2026-12-02

> **Addendum, 2026-12-03 (afternoon): `rebalance_hedge` needs an address lookup table** [E,
> LiteSVM]. With one position it locks 34 accounts and is **1,243 bytes as a legacy transaction**,
> 11 above Solana's 1,232-byte packet limit: an endpoint refuses it. LiteSVM does not check the
> limit, which is why the measurements above passed. Through Vigil's table for the owner and the
> asset (`scripts/g0-mainnet`, `lut`, 37 addresses) it is a v0 transaction of **318 bytes**: 3
> accounts static when the owner calls (the caller, Vigil, the compute budget), 4 when a keeper
> calls (its USDC account too), the rest through the table. Each further position adds 66 bytes as
> legacy and one per account through a table that holds it. The operator tool switches to v0 only
> above the limit (`docs/operator.md`, addendum of the same day); nothing in the program changed.

> **Addendum, 2026-12-03: a hedge the program placed gives no borrowing power** [D 3 Dec, E].
> Hedge relief beyond the owner's floor no longer counts in the borrowing measure (`C_init`):
> per position the hedged notional earning the hedged weight is capped at
> `floor(V_init · hedge_floor_bps / 10,000)` (`health::floor_cap`). `rebalance_hedge` keeps its
> measures (trigger on maintenance, target and shrink on the restoring measure, full relief); its
> event's `credit_init_before/after` follow `view_health` and are now the borrowing measure.
> Verified on LiteSVM (`tests/borrowing_measure.rs`, EVENT row 40% / 45%):
> - At the weekday limit (12,000 USDC on $15,000), an earnings window opens, a keeper hedges
>   7,422 lots (margin 3,339.90; restoring excess +65.05): `borrow`, `withdraw_from_trade` and
>   `withdraw_collateral` of one atom are refused (6089), `repay` works; `C_init` = 6,000, status
>   bit 3 set. After the window, one atom beyond the unhedged headroom is refused; the release goes
>   to 0 lots (3,223.67 returned, hedge cash 0) and the owner borrows back to exactly 12,000.000000.
> - **Not automatic at the exact limit**: the hedge's round trip costs (58.10 USDC here) are the
>   owner's, so after the window the restoring measure still needs part of the hedge (1,255 of
>   7,422 lots kept, the shrink's buffer `f(L) ≥ cost(L0)`). The owner cannot add risk until he
>   repays; a repayment of the shortfall plus `2·cost` releases it whole. The release to zero in
>   the first test needed a repayment of 304.02 USDC made during the window.
> - A 50% floor: borrowing up to its relief (13,125 credit) is accepted, one atom more refused;
>   lowering the floor to 0 with that debt is accepted, then risk is refused, a keeper's call gets
>   6096 (the restoring measure needs all 5,000 lots), and after a repayment the hedge is released.
> - `view_health` under no override and the five overrides: `C_init` = the capped credit, flag set
>   exactly when capped, `hedged_init` uncapped, maintenance unchanged by the floor.
>
> Figures changed by decision: `scenario_weekend_hedge_…` step 3, `C_init` 11,603,325,000 →
> 7,500,000,000 and initial excess +56,747,956 → −4,046,577,044 (the restoring excess, written out
> in the test, still ≥ 0). Mutations: each risk-adding instruction switched back to the restoring
> measure is caught (`docs/health.md` addendum). Binary 699,008 B (+1,416).

> **Addendum, 2026-12-02 (evening): a released hedge returns all its margin.** Defect 1 of
> `docs/operator.md`: the margin return only moved amounts of at least 1 USDC, so a small hedge
> released to zero left its dust (0.681249 USDC in the operator tool's launch) in the hedge
> account for good. Now [E]:
> - When the hedge ends at zero (target 0, no short left on its perp) and the hedge account holds
>   no position on another perp, `rebalance_hedge` returns everything Phoenix will release
>   (`hedge::release_all`: `min(E, withdrawable)`), **no minimum**, at most the debt. What exceeds
>   the debt stays in the hedge account as before (decision 5: it is the owner's money).
> - Otherwise the band and its 1 USDC minimum stay (partial shrinks, top-ups), computed on the
>   position's own equity: `E` less the initial margin of the other positions' shorts
>   (`Focus::other_margin`, captured by `health::evaluate`). Before, a release with another hedge
>   open returned up to Phoenix's withdrawable, taking margin the other short needed, and a grow
>   counted the other's margin as its own; both now reserve it.
> - `sweep`'s write-off condition (less than 1 USDC withdrawable in the hedge account) is
>   unchanged: `MIN_MARGIN_RETURN` keeps its value.
>
> Proof: `tests/hedge.rs::a_small_hedge_fully_released_leaves_nothing_in_the_hedge_account_and_the_debt_takes_it_all`
> (4 lots, margin 900,000; returned 855,800; hedge cash 0; debt 5,900,000 → 5,044,200, burned
> shares to the atom), `releasing_one_of_two_hedges_keeps_the_margin_the_other_needs` (SOL
> released: equity left exactly ETH's 210,000,000 initial margin), `a_partial_shrink_keeps_the_one_usdc_minimum`,
> unit test `a_release_to_zero_returns_everything_phoenix_lets_go_with_no_minimum`. Mutation:
> restoring the 1 USDC minimum in `release_all` fails the first test, the unit test and the tool's
> launch (681,249 left); dropping the reservation fails the two-hedge test. The tool's launch now
> ends with hedge cash 0, wallet USDC 119,933,660 (was 119,252,405), vault 38 atoms (reserve 36;
> was 44 and 42). `cargo test --workspace` 292 passed; `vigil.so` 697,592 B (was 695,416).

What was built: `rebalance_hedge`, permissionless, which brings one position's short on its linked
perp to a target computed by the health engine (or the owner's floor) and the hedge account's
margin to what that short needs, with the margin lent by the pool and deposited straight into the
hedge account; `set_hedge_floor`, the owner's carry floor per position; the hedge parameters of an
asset, written with its weight table; the removal of the admin scaffolding `move_to_hedge`,
`move_from_hedge` and `hedge_order` (`revoke_delegate` stays until `sweep`); a fix of the LiteSVM
harness's stale-artifact guard. Labels: **[E]** executed here, **[I]** inferred, **[D]** decision,
**[A]** assumption. Nothing was deployed, signed or sent to a cluster: everything below ran on the
host and on LiteSVM 0.16 against the five pinned mainnet Phoenix binaries, on the SDK's fixture
exchange.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`).
`rebalance_hedge` has run twice on mainnet, on one position of 0.02619886 TSLAx against the TSLA
perp: on Fri 4 Dec it opened the short for the 50% floor the owner had set
(`rebalance-hedge-nrLqsmF5…`, 0.565799 USDC of pool money as margin), and on Mon 7 Dec, with the
floor back at zero, it closed it and returned 1.279487 USDC to the pool (`rebalance-hedge-3BsRvoXL…`).
A person sent both transactions by hand; the keeper has never sent one. The hedge the program sizes
by itself as a close approaches, and its release at the next open, have not run on mainnet; they
are the LiteSVM tests below. Source: `docs/launch-facts.md`, sections 3, 4 and 6.

Interface: `docs/contracts/program-interface.md` ("Hedging": accounts, steps, event, flags, errors
6094 to 6101, compute units; "Scaffolding status" for what replaced what). IDL:
`docs/contracts/vigil.idl.json` (34 instructions, 102 errors, 31 events). Rules:
`programs/vigil/src/hedge.rs`; instruction: `programs/vigil/src/instructions/rebalance_hedge.rs`.

## Commands and results (repository root, 2 Dec 2026 about 13:40 UTC) [E]

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | exit 0, `target/deploy/vigil.so` 639,688 B (SHA-256 `603624888f80e723…`) |
| `cargo test --workspace` | exit 0; 225 Rust tests passed, 0 failed (below) |
| `cargo clippy --workspace --all-targets` | exit 0, no warning (`Finished dev profile`) |
| `pnpm run test` | exit 0, `Test Files 14 passed (14)`, `Tests 457 passed (457)` |
| `VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl` | IDL regenerated: 34 instructions, 102 errors, 31 events, 5 account types |

`cargo test --workspace` summary lines:

```
phoenix-cpi unit        test result: ok. 4 passed; 0 failed
pin_against_sdk         test result: ok. 17 passed; 0 failed   (virtual quote lots pinned in an existing test)
vigil unit              test result: ok. 95 passed; 0 failed   (13 new in hedge/tests.rs)
collateral              test result: ok. 19 passed; 0 failed
collateral_pda_vectors  test result: ok. 3 passed; 0 failed    (1 new: the hedge_phusd seed)
fixture_guard           test result: ok. 5 passed; 0 failed
g0_local                test result: ok. 5 passed; 0 failed
harness_guard           test result: ok. 2 passed; 0 failed    (new)
health                  test result: ok. 18 passed; 0 failed
hedge                   test result: ok. 17 passed; 0 failed   (new)
idl                     test result: ok. 1 passed; 0 failed
pda_vectors             test result: ok. 3 passed; 0 failed
perp_asset_map          test result: ok. 3 passed; 0 failed
pool                    test result: ok. 10 passed; 0 failed
predeploy               test result: ok. 6 passed; 0 failed
probes                  test result: ok. 2 passed; 0 failed
risk_params             test result: ok. 1 passed; 0 failed    (new)
scaled_ui               test result: ok. 2 passed; 0 failed
sessions_cross          test result: ok. 3 passed; 0 failed
valuation               test result: ok. 9 passed; 0 failed
```

The Python tests under `risk/` were not run (that directory was being edited in parallel).

## Size and rent [E]

| | Bytes | Deploy rent, `(bytes + 173) × 6,960` lamports |
|---|---|---|
| Health slice (before) | 609,176 | 4.24 SOL |
| This slice | **639,688** (+30,512) | **4.4534 SOL**, about $323 at $72.5 |
| Budget | 700,000 | 60,312 B left for `sweep` and `liquidate` |

The three removed instructions gave bytes back; the net is +30.5 KB against an aim of +40 KB. The
new instruction reuses the cash path's account struct (16 accounts, `trade_phusd` and
`trade_trader` checked but unused), builds the health accounts from its own fields instead of a
nested struct, and keeps the rules in plain functions; `set_hedge_floor` adds a 7-account context;
no instruction was added for the asset's layout (below).

Accounts: `Asset` 534 B for a new listing (508 before; rent 0.00461 SOL); `MarginAccount` 542 B
(version 4; 526 before; rent 0.00466 SOL); the hedge authority's PhUSD account, 165 B
(0.00204 SOL), paid once by the first caller that moves margin.

## Compute units [E on the fixture, I on mainnet]

`tests/hedge.rs::compute_units_for_one_four_and_eight_positions`: TSLAx first on SOL with a 10%
floor (1,000 lots, one book level), the other positions synthetic mints on the fixture's perps,
deposit cooldown 0 so that the shrink returns margin.

| `rebalance_hedge` | 1 position | 4 positions | 8 positions | Recommended limit |
|---|---|---|---|---|
| grow (direct deposit and sell) | 273,089 | 374,690 | 507,285 | 700k / 900k / 1.1M |
| top-up (margin only) | 207,919 | 309,613 | 442,204 | 600k / 800k / 1.0M |
| shrink (reduce-only buy and margin return) | 304,617 | 406,221 | 538,816 | 750k / 950k / 1.15M |
| `set_hedge_floor` raising / lowering | 53,271 / 28,779 | | | 100k / 50k |

The scenario's first call (it also creates `hedge_phusd`, fills over two book levels and accrues
five days of interest) took 325,804; its release 333,768. About 33k CU per extra position (two
health evaluations). The re-measured health instructions moved by 1k to 12k CU (the hedge's
additions to `health::evaluate`); the interface's table carries the new figures.

Mainnet overheads [I], from `docs/g0-local.md` and `docs/health.md`: Phoenix's market order costs
about 120k more on mainnet (164k against 41k here), a withdrawal about 18k more, the larger GTI and
ATB about 0.5k per CPI. Hawkeye's `ViewMargin` (two views per call, three on a shrink) is
**unmeasured on mainnet**; our read-only mainnet measurements of 1 to 2 Dec 2026 put `view_bbo`
at 171k to 251k there. If `ViewMargin` costs
the same, three views alone take about 750k and eight positions would not fit in 1.4M. On 2 Dec the
limits were [I] until a mainnet simulation; dropping the middle view (the margin after a shrink
could be taken from the final evaluation) is the first saving. **Measured on mainnet since [E]:**
with one position, 405,415 units to open the short (4 Dec, `rebalance-hedge-nrLqsmF5…`) and
420,202 to close it (7 Dec, `rebalance-hedge-3BsRvoXL…`), both under a limit of 750,000. Four and
eight positions have not been measured on mainnet.

The harness appends `SetComputeUnitLimit(1,400,000)` (after the other instructions, so error
indices do not move) to any transaction that carries `rebalance_hedge` and no budget instruction:
the default 200,000 is not enough, as the first run showed (Phoenix "exceeded CUs meter" inside the
order).

## The scenario (`tests/hedge.rs::scenario_weekend_hedge_top_up_and_release_reconcile_to_the_atom`) [E]

100 TSLAx ($15,000 at the SOL perp's $150), the desk's weight table (OPEN 80% / 85%, EXTENDED 70%,
WEEKEND 50% / 55%, hedged 95% / 98%), `hedge_margin` 15% / 10% on weekdays and 20% / 19% on
WEEKEND, slippage cap 1%, fee 0; the fixture's 150-slot deposit cooldown throughout.

| Step | What happened | Figures (USDC atoms, micro-USD) |
|---|---|---|
| 1 | Wednesday 10:00 ET: 11,500 borrowed of the 12,000 OPEN limit | `C_init` 12,000,000,000 |
| 2 | Friday 19:50 ET, `PRE` before the weekend: rows EXTENDED and WEEKEND; `C_maint` = 55% | `C_maint` 8,250,000,000 < `D` 11,502,609,845; a borrow is refused |
| 3 | The keeper calls `rebalance_hedge` | short **6,079 lots** (60.79 SOL), the smallest whole count with `credit(L) ≥ D + cost(L)` (written out in the test; 6,078 fails it); notional 9,118,500,000; margin 1,823,700,000 (20%, WEEKEND's, larger than EXTENDED's 15%) by direct deposit; limit 148,500 ticks; average all-in fill $149.276; `E` 1,779,732,801, `D` 13,326,309,845, `C_init` 11,603,325,000; initial excess +56,747,956; `view_health` returns the same four figures |
| 4 | A second call | refused, 6096 `NothingToRebalance` |
| 5 | SOL +1% ($151.50), still in `PRE` | margin below 19%: top-up 153,389,199 to 20%, no size change; `D` and `E` rise by it |
| 6 | Monday 10:00 ET (OPEN), 151 slots later | the short bought back reduce-only (limit 153,015 ticks), margin returned 1,889,126,248; the debt falls by exactly what arrived (within the 1-atom rounding of the debt) |
| 7 | Reconciliation | pool USDC account, `ledger.cash`, Ember's vault, `usdc_funded` / `usdc_defunded` of pool and margin account, both transit accounts: exact. Hedge account: 1,977,089,199 in − 1,889,126,248 out + 9,074,532,801 sold − 9,162,495,752 bought = **0** cash left, to the atom (no funding on the fixture). Final debt 11,594,097,740: principal 11,587,962,951 plus five days of interest |

## The edges (`tests/hedge.rs`) [E]

| Test | Shows |
|---|---|
| `a_healthy_account_with_no_floor_is_refused_and_nothing_moves` | healthy, no floor: 6096, accounts byte-identical; below initial but healthy at maintenance (SOL $149): still 6096; positive control: a floor makes the same call hedge |
| `the_carry_floor_is_set_applied_topped_up_lowered_and_released` | only the owner (another signer: refused), at most 10,000 (6101), on a held position (6101); 20% applied (2,000 lots, `FLOOR_BINDING`); then 6096; SOL +6%: a pure top-up (floor lots do not move with the price); raising refused while paused (6083), lowering accepted while paused; released after the cooldown; a withdrawn slot's floor back to 0 |
| `a_full_hedge_that_is_not_enough_hedges_fully_and_says_so` | 50 TSLAx, 5,900 owed, SOL $120: 5,000 lots (the whole position), `FULL_NOT_ENOUGH`; positive control at 5,400 owed: partial, unflagged |
| `a_pool_short_of_cash_hedges_what_the_margin_supports_and_says_so` | floor 100% set while fundable, then the lender redeems 90%: `MARGIN_LIMITED`, the size the lendable margin supports (one lot more would not fit); raising the floor then refused (6081) |
| `a_slippage_cap_too_tight_for_the_book_is_refused_and_nothing_changes` | 1 bp: 6098 `HedgeNotFilled`, the deposit reverted with it (five accounts byte-identical); positive control at 1% |
| `a_stale_price_or_a_saturated_band_opens_no_hedge_but_a_safe_shrink_goes_through` | stale: 6097; saturated band (forged internal regime): 6097; positive control; **with the short open, a stale price makes Hawkeye refuse** (0x3001 `OracleMarkPriceUnavailable`): no shrink possible then; a shrink under a saturated band goes through (reduce-only, flat account above initial) |
| `a_corporate_action_window_freezes_borrowing_but_not_the_hedge` | admin window: `C_init` 0, borrow refused, the floor's hedge opens, event flag `CORPORATE_ACTION` |
| `the_fee_is_paid_to_the_caller_and_booked_as_the_borrowers_debt` | 10 bps: $1.50 to the keeper, debt up by margin + fee; another account than the caller's: 6046; default 0: none paid |
| `two_positions_on_different_perps_are_hedged_independently` | SOL 1,000 lots and ETH 400 lots, each call touching its own perp |
| `the_deposit_cooldown_never_blocks_the_direct_deposit_and_delays_only_the_margin_return` | under the fixture's 150 slots deposit and sell in one call go through; the release 140 slots later fails with **Phoenix 37123 `WithdrawDepositCooldownActive` on the hedge account's withdrawal** and the whole call reverts (short still open); 11 slots later it goes through |
| `a_hedge_larger_than_the_book_fills_partly_and_says_so` | 100% floor, 90 SOL of bids: 9,000 of 10,000 lots, `PARTIAL_FILL`; next call with the bids taken: 6098 |
| `an_orphaned_short_is_closed_and_the_owners_margin_stays` | debt repaid, collateral withdrawn, short left: `NO_POSITION`, closed; no debt, so no margin returned (it is the owner's) |
| `hedge_parameters_are_bounded_on_write_and_an_unconfigured_asset_cannot_be_hedged` | six out-of-bounds writes refused (6094), nothing written; all-zero parameters: floor and rebalance 6095 |
| `an_asset_listed_before_the_hedging_slice_loads_and_takes_hedge_parameters` | a 508-byte asset loads (hedge zero, 6095), the setter writes the parameters into the same 508 bytes, a floor then hedges |
| `a_version_3_margin_account_is_migrated_to_version_4_with_no_floor` | v3 unreadable, migrated by anyone, bytes kept, floors 0, debt kept |
| `compute_units_for_one_four_and_eight_positions` | the table above |

Also: `health.rs::a_short_counts_once…` now asserts 6099 `HedgePerpShared` on the second position
of a shared perp; `g0_local.rs` asserts the rebalance's only signer is the caller and the owner is
not in its account list; `predeploy.rs` runs `rebalance_hedge` (grow and release) through the GTI
and ATB validation and with one and two overflow arenas.

`tests/risk_params.rs` loads `risk/out/risk-params.json` (format `vigil-risk-params/2`, version 2,
hash `9f3b8e79…`): 13 listed tokens listed and written (weight table, `hedge_margin` per row and
level, `liq_bonus_bps`), every table accepted by the program's validation, the pool's version and
hash equal to the file's, every table read back equal; NVDAon (unlisted, no table) skipped.

## Mutation checks [E]

`scratchpad/mutate.py` (outside the repository) applies each mutation, runs the named tests,
restores the file; the program ones rebuild the SBF binary first, and the clean binary was rebuilt
after.

| # | Mutation | Caught by |
|---|---|---|
| M1 | target: grow predicate `≥ 0` → `> 0` | **survived the first run** (random inputs never tie); caught after adding `an_exact_tie_satisfies_the_condition` |
| M2 | target: floor lots rounded down | `the_floor_rounds_up_and_is_capped_at_the_position` |
| M3 | permission: growth below the floor no longer allowed | `growing_needs_a_maintenance_breach_or_the_floor_and_a_reliable_price` |
| M4 | permission: an unreliable price no longer blocks growth | the same |
| M5 | margin: top-up below the initial margin instead of the maintenance one | `margin_is_topped_up_below_maintenance_and_returned_above_the_band` |
| M6 | order: a sell's limit rounded down (cap exceeded) | `the_limit_never_exceeds_the_slippage_cap` |
| M7 | target: no shrink buffer | `no_flapping_after_a_grow…`, `the_target_is_the_smallest_hedge…` |
| M8 | bookkeeping: margin booked one atom short of what left the pool (SBF) | the LiteSVM scenario (debt delta) |
| M9 | permission: the account always treated as healthy (SBF) | the LiteSVM scenario (6096 instead of a hedge) |
| M10 | bookkeeping: fee paid but not booked as debt (SBF) | `the_fee_is_paid_to_the_caller…` |

Ten mutations, ten caught, one of them only after a test was added.

## Migrated tests (scaffolding removed)

| File | Test | Now |
|---|---|---|
| `tests/health.rs` | `scenario_collateral_borrow_delegate_trade_and_hedge_move_the_four_figures` | the 10 SOL short and its margin by a 10% floor and `rebalance_hedge` (margin 225, not 1,000; same credits) |
| `tests/health.rs` | `the_borrowing_ceiling_binds_borrow_but_not_the_hedge` | the hedge beyond the ceiling is an 8% floor's margin (1,800: 68% utilisation, then 1,200 to reach 80%) |
| `tests/health.rs` | `a_long_in_the_hedge_account_gives_no_relief` | no instruction can open a long now: the long is the rebalance's short with its signs flipped by `set_account` |
| `tests/health.rs` | `a_short_counts_once_for_the_first_position_on_its_perp_and_never_for_another_perp` | short by floor; plus the 6099 refusal |
| `tests/health.rs` | `compute_units_for_one_four_and_eight_positions` | short by a 5% floor; the `move_*` rows dropped |
| `tests/g0_local.rs` | `g0_scenario` | step c: the cooldown no longer blocks the hedge's funding; step e: floor and `rebalance_hedge` by the outsider (direct deposit, short); step g: release refused within the cooldown (37123), then done, margin back to the pool; the reconciliation uses the measured margin |
| `tests/g0_local.rs` | `only_the_owner_borrows_and_only_the_pool_admin_operates_the_hedge` → `only_the_owner_borrows_and_sets_the_floor_and_anyone_rebalances` | admin check kept for `revoke_delegate`; floor by an outsider: 2006; the rebalance's only signer is the caller; `InvalidOrder` case → 6101 |
| `tests/predeploy.rs` | `move_from_hedge_returns_hedge_collateral_and_only_the_admin_can_send_it` → `hedge_margin_returns_to_the_pool_and_no_wallet_can_move_it` | margin back by `rebalance_hedge`; neither the owner (transfer) nor an outsider (withdraw) can move hedge collateral; trade account in the hedge slot: 6004 |
| `tests/predeploy.rs` | `move_from_hedge_before_the_link_is_refused` → `rebalance_hedge_before_the_link_is_refused` | 6004 |
| `tests/predeploy.rs` | the three arena tests | the instruction list is `borrow`, `rebalance_hedge`, `withdraw_from_trade`, `repay`, `rebalance_hedge (release)`; they end flat; a Hawkeye refusal counts as Phoenix-side |
| `tests/idl.rs` | `committed_idl_matches_the_program` | new instruction set, errors, events |
| `tests/collateral.rs`, `tests/pool.rs` | size pins, v2 migration | 542 / 534 bytes; the v2 migration lands on version 4 |
| `migrate_margin_account.rs` unit test | v1/v2 recognition | v3 recognised too |

## Harness fix [E]

`harness::vigil_program` ignored no file; it now skips the files compiled only under `cfg(test)`:
the module of every `#[cfg(test)]` followed by `mod NAME;`, looked up where rustc looks
(`harness::cfg_test_only_paths`). `tests/harness_guard.rs`: on a scratch crate, edited test-only
files do not trip the guard and an edited real source does, naming it; a `#[cfg(test)]` that guards
something else excludes nothing; on the repository, exactly `health/tests.rs`, `hedge/tests.rs` and
`lending/tests.rs` are excluded. Inline `#[cfg(test)] mod tests { … }` blocks still count: they are
in real source files.

## Decisions where the design is silent [D]

1. **The hedge's measure counts frozen collateral.** `C_init` in health excludes frozen positions
   (health rules of 2 Dec), so a hedge could never restore it through a stale, frozen or
   corporate-action position, and a paused pool would make every account "fully hedge". The
   target uses the initial credit of every position; the event and `view_health` still report the
   frozen `C_init`.
2. **Costs in the target.** `f(L)` subtracts the worst cost of trading to `L`: slippage cap, fee and
   a 10 bps allowance for Phoenix's taker fee. Without it the account lands just below the initial
   level (the fixture's actual cost was about 50 bps of the notional).
3. **No flapping with costs.** A shrink keeps a buffer equal to the cost of rebuilding the current
   hedge; otherwise the surplus a grow leaves (allowance minus real cost) is shrunk away by the next
   call. Property-tested (`no_flapping_after_a_grow…`).
4. **Within one lot** nothing moves, except that a target of 0 always closes.
5. **Margin levels**: `hedge_margin.initial` is the target, `.maintenance` the trigger; the band
   above the target before excess is returned is `max(initial − maintenance, 1 USDC)`; returns
   below 1 USDC are not made (two $0.50 withdrawal fees); the margin is computed at the index, over
   the largest margin of the applicable rows; it is Phoenix's effective collateral (`E`), returned
   at most up to Phoenix's withdrawable collateral and **at most the debt** (beyond it the margin is
   the owner's money and stays).
6. **The order's reference price** is the index (`P_maint`); a sell's limit rounds up, a buy's down;
   self-trade aborts; no minimum fill.
7. **Growth on an unreliable price is an error** (6097), not a silent no-op, so a keeper sees why.
8. **A corporate action does not block the hedge** (it is de-risking; the value already uses the
   lower multiplier). Whether Phoenix adjusts perp positions on a split is unknown [A].
9. **Two positions on one perp**: the short belongs to the first (as health); rebalancing the second
   is refused (6099).
10. **An orphaned short** (no position of the asset) can be closed (target 0, `NO_POSITION`).
11. **The fee** is computed on the filled lots at the index, rounded up, paid only when something
    fills, and skipped with `FEE_UNPAID` when the pool cannot lend it (the hedge goes on).
12. **Raising a floor** needs the pool to be able to lend, now, the whole margin of the floor's
    hedge (not the increment: the hedge account's equity is not read there).
13. **The hedge PhUSD account** is created by the first call that moves margin, paid by the caller.
14. **The asset's new fields** need no reallocation (the Borsh padding of `valuation`); the margin
    account gets version 4 and the existing migration path.
15. **Event price** is all-in (Phoenix's fee included), from the hedge account's cash and virtual
    quote lots; `trader_position` was added to `phoenix-cpi` and pinned against the SDK.

## Decisions that changed during the build

"Point N" below is a point of the design's list of how the three defences are built; rules A, B
and C are its three defences.

- **Point 1 against the health condition** (frozen collateral): "restores the initial condition" is impossible
  through a position whose initial credit is zero by the freeze rule (decision 1).
- **Point 1** ignores trading costs and so does not prevent flapping once they are counted
  (decisions 2 and 3).
- **Rule C** says the slippage cap is "checked through Hawkeye `view_order_quote`"; point 4 of
  the same section says no quote view is needed. Built per point 4.
- **Rule C and the build plan** name `top_up_hedge` as an instruction; point 2 makes it
  `rebalance_hedge` with no size change. Built per point 2; the plan's wording is stale.
- **Rule C** writes `rebalance_hedge(account)`, point 1 `rebalance_hedge(account, asset)`.
  Built per position.
- **Point 4** "the valuation price" is ambiguous: valuation has two (`min(mark, index)` and the
  index) (decision 6).
- **Point 2** binds the margin "only by the pool's cash"; a later rule binds it by the pause and
  the debt caps too (as `add_debt` decides). Built per the later rule.
- **The design's risk tables and rule C** publish `hedge_margin` per row **and level** without saying which level the program
  holds (decision 5).
- **The first decision of 2 Dec** ("none [no PhUSD account] for the hedge authority, which is funded by
  `TransferCollateral`") is superseded by point 3.
- **Points 1 and 4 against Phoenix**: "a shrink is still allowed [on a stale price]" cannot
  happen while the hedge account holds a position on that perp: Hawkeye refuses its margin view
  (0x3001), so no health evaluation of the account runs (and neither do `view_health`, `borrow` or
  a withdrawal under debt). With a stale price only the band case remains reachable.
- **risk-params v2**: ANT-BP's EVENT row has a hedged weight of 0 (both hedged and unhedged at 0):
  a hedge cannot help there; the target's "smallest hedge" is then global only under the condition
  in `hedge.rs` (hedged minus tier-0 weight at least the cost rate in every row), which 12 of the 13
  tables meet.
- **The file's shape**: the hash covers `canonical_bytes(hashed)`, a Python canonical form; the test
  takes the 32 bytes from the file and checks its hex and byte spellings agree, it does not
  recompute the hash. The slippage cap and the fee are policy, not in the file (the test stores
  100 bps and 0). Rows are labelled and read by name.

## Not proven

- Nothing ran on mainnet. Mainnet compute units, in particular Hawkeye's `ViewMargin` (two or
  three per call), are unmeasured; eight positions may not fit 1.4M (above). **Since 4 and 7 Dec:**
  one open and one release ran on mainnet with one position, sent by hand (405,415 and 420,202
  units); four and eight positions are still unmeasured there.
- The fixture has no equity perp, no real internal regime or band (forged bytes), no funding over
  time, no withdrawal fee (the mainnet binary paid in full with the fee field set, `docs/health.md`)
  and no queued withdrawal: the margin return's "what arrived" equals what was asked in every run,
  so the rule that the debt falls by what arrived is exercised only where they are equal.
- The 10 bps taker allowance is a constant [A] (fixture and mainnet equity perps: 3.5 bps); a market
  with a higher fee could leave the account a few bps below its initial level after a grow.
- `HedgeShrinkUnsafe` (6100) was never reached: under a saturated band the target already withholds
  the relief, and a stale price stops Hawkeye first. It is a guard, not an exercised path.
- `FEE_UNPAID` and a margin-limited top-up after a shrink were not exercised.
- The fill of a hedge on a book that moves between the target and the order is covered only by the
  limit and the after-state; the fixture's book is static.
- Whether Phoenix adjusts perp positions on a split (decision 8).
- The real behaviour of keepers in the 15-minute `PRE` window. (A hedge across a real Friday
  20:00 ET boundary has since run on mainnet, opened on 4 Dec 2026 and released on 7 Dec:
  `docs/launch-facts.md`. It was opened by hand in the cash session on a 50% floor, not by a keeper
  in `PRE`.)

## Files

Program: `programs/vigil/src/hedge.rs` (new), `hedge/tests.rs` (new),
`instructions/rebalance_hedge.rs` (new), `instructions/cash.rs`, `instructions/borrowing.rs`,
`instructions/collateral.rs`, `instructions/asset_admin.rs`, `instructions/open_margin_account.rs`,
`instructions/migrate_margin_account.rs`, `instructions/view_health.rs`, `instructions/mod.rs`,
`health.rs`, `health/tests.rs`, `lending.rs`, `lending/tests.rs`, `valuation.rs`, `registry.rs`,
`state.rs`, `constants.rs`, `error.rs`, `events.rs`, `lib.rs`; removed
`instructions/hedge_funding.rs`, `instructions/hedge_order.rs`. `crates/phoenix-cpi/src/trader.rs`,
`src/lib.rs`, `tests/pin_against_sdk.rs`. Tests: `tests/hedge.rs`, `tests/risk_params.rs`,
`tests/harness_guard.rs` (new), `tests/Cargo.toml`, `tests/src/harness.rs`, `tests/src/client.rs`,
`tests/src/desk.rs`, `tests/health.rs`, `tests/g0_local.rs`, `tests/predeploy.rs`, `tests/idl.rs`,
`tests/collateral.rs`, `tests/collateral_pda_vectors.rs`, `tests/pool.rs`, `tests/valuation.rs`.
Documents: `docs/contracts/program-interface.md`, `docs/contracts/vigil.idl.json`, this file.
