# Lender pool slice: receipt (2026-12-02)

The lender pool and its invariants: lenders deposit and redeem USDC against shares, interest
accrues on what borrowers owe, a reserve feeds an insurance buffer, the margin account carries debt
in shares, the admin is transferred in two steps. Run on 2026-12-02 between 10:00 and 10:30 UTC, on
macOS (Apple Silicon), `cargo build-sbf` from the Solana CLI's platform tools, LiteSVM 0.16 with the
pinned mainnet Phoenix binaries. Nothing was deployed, signed or sent to a cluster; no network call.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`), and
this pool ran there with real debt: `init-pool-2GZ5Ht31…` created it, guarded;
`set-lending-5MvQeQmd…` set the launch caps (12 USDC lent in all, 5.5 USDC of debt in all and per
account, 50% utilisation, 10% of the interest to the reserve, the rate curve of decision 7); 12 USDC
were lent on 4 Dec and redeemed on 7 Dec for 12.002261 (`lend-3uHprfXE…`, `redeem-5nHrKYVU…`), and
0.000251 of interest went to the reserve. The borrowing came from later slices (`docs/health.md`).
Source: `docs/launch-facts.md`, sections 2 to 4.

Labels: **[E]** executed here, **[I]** inferred, **[D]** decision taken in this slice where the
design was silent.

## What was built

| Item | Where | Status |
|---|---|---|
| The books (`Ledger`: cash, shares, debt shares, borrow index, reserve, last accrual) and the parameters (`LendingParams`: kinked curve, reserve factor, three caps) on `Pool`; `pending_admin` | `state.rs` (appended to `Pool`: 322 → 468 bytes) | [E] |
| Pure rules: 256-bit `mul_div`, utilisation, rate curve, `accrue`, `lend`, `redeem`, `share_value`, `add_debt`, `reduce_debt`, `write_off`, parameter bounds | `programs/vigil/src/lending.rs` | [E] 17 unit and property tests (`lending/tests.rs`) |
| `lend`, `redeem` (one account context), `accrue`, `accept_admin` (another) | `instructions/lender.rs` | [E] LiteSVM |
| `propose_admin`, `set_lending_params` (the `SetPoolSwitches` context) | `instructions/pool_admin.rs` | [E] LiteSVM |
| `LenderPosition` at `["lender", pool, owner]` (89 bytes), created by the first `lend` | `state.rs`, `instructions/lender.rs` | [E] LiteSVM; seed frozen from now on |
| `MarginAccount.debt_shares: u128`, layout version 3 (510 → 526 bytes); `migrate_margin_account` from version 1 **and** version 2 | `state.rs`, `constants.rs`, `instructions/migrate_margin_account.rs` | [E] unit + LiteSVM (v2 → v3 here; v1 → v3 by the existing `tests/collateral.rs` test) |
| `init_pool` writes the launch parameters and empty books (interface unchanged) | `instructions/init_pool.rs` | [E] LiteSVM |
| Seams for the borrowing slice: `Pool::add_debt`, `reduce_debt`, `debt_of`, `write_off_debt` | `lending.rs` | [E] unit and property tests only (no instruction issues debt in this slice) |

New errors 6074 to 6086 (appended); new events `Lent`, `Redeemed`, `PoolAccrued`, `AdminProposed`,
`AdminTransferred`, `LendingParamsSet`. No existing seed, error code or the program id changed;
`pda_vectors` and `collateral_pda_vectors` pass unchanged. `fund_trade` and `defund` are untouched:
they create and repay no debt. Interface: `docs/contracts/program-interface.md` ("Lender pool");
IDL regenerated (33 instructions, 87 errors, 31 events).

## Commands and results [E]

From the repository root, with
`PATH=$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH`,
final run 10:29:29 to 10:29:47 UTC (after the last source change; the binary is byte-identical to
the one the mutation checks were restored to):

| Command | Exit | Summary |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | no output |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | 0 | `Finished release profile [optimized]`; `target/deploy/vigil.so` 581,664 B, SHA-256 `e3f26d167bd44abb1407f9969c6be410d96aeba8a0bd929921e196d79c8763a4` |
| `cargo test --workspace` | 0 | 159 passed, 0 failed (lines below) |
| `cargo clippy --workspace --all-targets` | 0 | no warning, no error |
| `pnpm run test` | 0 | `Test Files 14 passed (14)`, `Tests 457 passed (457)` |
| `VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl` | 0 | `33 instructions, 87 errors, 31 events, 5 account types` |

The Python tests were not run (that package was being edited in parallel).

`cargo test --workspace`, one line per test binary:

```
phoenix-cpi lib             test result: ok. 3 passed; 0 failed
phoenix-cpi pin_against_sdk test result: ok. 14 passed; 0 failed
vigil lib                   test result: ok. 72 passed; 0 failed   (55 before; +17 lending)
vigil-tests lib             test result: ok. 0 passed; 0 failed
collateral                  test result: ok. 19 passed; 0 failed
collateral_pda_vectors      test result: ok. 2 passed; 0 failed
fixture_guard               test result: ok. 5 passed; 0 failed
g0_local                    test result: ok. 5 passed; 0 failed
idl                         test result: ok. 1 passed; 0 failed
pda_vectors                 test result: ok. 3 passed; 0 failed
perp_asset_map              test result: ok. 3 passed; 0 failed
pool                        test result: ok. 10 passed; 0 failed   (new)
predeploy                   test result: ok. 6 passed; 0 failed
probes                      test result: ok. 2 passed; 0 failed
scaled_ui                   test result: ok. 2 passed; 0 failed
sessions_cross              test result: ok. 3 passed; 0 failed
valuation                   test result: ok. 9 passed; 0 failed
```

## Size and rent [E]

| Binary | Bytes | Deploy rent, (bytes + 173) × 6,960 lamports |
|---|---|---|
| Before this slice | 537,808 | 3,744,347,760 lamports = 3.744 SOL |
| After | 581,664 | 4,049,585,520 lamports = 4.050 SOL |
| Difference | **+43,856** | +0.305 SOL |

Budget: under 700,000 B, 118,336 B left for three slices. Target of this slice: at most +45,000.

What kept it down, each measured with a rebuild:

| Change | Effect |
|---|---|
| Six instructions on two new account contexts: `lend` and `redeem` share `LenderFlow`; `accrue` and `accept_admin` share `PoolCaller`; `propose_admin` and `set_lending_params` reuse the existing `SetPoolSwitches` | (the `accrue` instruction alone, removed as a test, was 2,520 B) |
| Maths in plain functions over a `Copy` struct, shared by every handler; the debt seams are not referenced by any instruction, so the linker drops them until the next slice calls them [I] | |
| First complete build | 584,208 B (+46,400) |
| Mint and USDC account taken unchecked (address-bound, read by hand); `PoolAccrued` carries the `Ledger` struct instead of derived numbers | −472 B |
| One USDC transfer helper for both directions | −424 B |
| Errors returned without a source location in the new handlers (`Err(code.into())` instead of `require!`) | −1,648 B → 581,664 B |
| Rejected: Anchor's `init_if_needed` for the position (it would put `LenderPosition` in the IDL) | +5,752 B (587,416 B) |
| Kept: the handling of lamports sent in advance to the position address (anti-grief, tested) | ~1,000 B |
| Kept: the redemption log line with the available amount (the slice's instructions ask for it) | 272 B |

Rent of the new and grown accounts, (bytes + 128) × 6,960 lamports: `LenderPosition` 89 B, 0.00151
SOL (paid by the lender); `Pool` 468 B, 0.00415 SOL (0.00313 before); `MarginAccount` 526 B,
0.00455 SOL (0.00444 for version 2; the migration's payer tops up the difference).

## Compute units [E]

LiteSVM, opt-level "z", `tests/pool.rs`; Vigil's whole invocation.

| Instruction | CU |
|---|---|
| `lend`, first (creates the position), nothing to accrue | 31,707 to 34,489 |
| `lend`, position exists, nothing to accrue | 27,063 to 30,063 |
| `lend`, accruing one day | 41,025 |
| `redeem`, nothing to accrue / accruing one day | 30,061 / 41,007 |
| `accrue`, one day / same second or clock behind | 22,202 / 11,252 |
| `set_lending_params`, accruing one year / nothing to accrue | 23,549 / 12,594 |
| `propose_admin` / `accept_admin` | 11,033 / 10,987 |
| `migrate_margin_account`, version 2 to 3 | 13,363 |
| `init_pool` (now writes the parameters and reads the Clock) | 48,654 (46,487 before) |

The ~11k CU of an accrual is the 256-bit division (128-step restoring division) that any accrual of
two seconds or more needs: `index · rate · dt` exceeds 2^128. Not optimised: one exact division
keeps the closed form exact; a split into two rounded divisions would save it at the cost of a
second rounding.

## The rules (all in `lending.rs`)

```
lender assets   A = cash + total_debt_shares · index / WAD − reserve        (atoms; WAD = 10^18)
share value       = (A + 1) / (total_shares + 1000)                          (atoms per share)
utilisation     U = debt / (cash + debt)                                     (0 when empty)
rate(U)           = base + below · min(U, k)/k + above · max(U − k, 0)/(1 − k)   (bps per year)
accrual (dt s)    index += ceil(index · rate · dt / (10,000 · 31,536,000));  reserve += floor(interest · rf / 10,000)
```

**Every rounding favours the pool:** shares minted floor (priced with A rounded up); USDC paid out
floor (A rounded down); debt shares issued ceil; shares burned by a repayment floor (a payment of at
least the debt rounded up clears every share); an account's debt reported ceil; utilisation, rate
and index growth ceil; the reserve's share floor (the remainder goes to the lenders, also the pool).

**Inflation attack** [D]: virtual shares (1,000) against one virtual atom, **and** books that ignore
donations (`cash` counts only what `lend` and repayments booked). A donation cannot move the price,
and rounding can take at most one share's worth from a depositor; pushing a share's worth up through
interest costs the attacker 1,000 times what the victim can lose (unit test).

## Precision and overflow [E unit tests, the rest argued here]

**Scale.** The index, the reserve and utilisation are fixed-point at 10^18; the rate is bps × 10^18.
Each accrual is one exact 256-bit `index · rate · dt / (10,000 · 31,536,000 · 10^18)`, rounded up.

- **One slot** (the Clock moves by at most one second): 1 USDC at 5% grows the index by exactly
  `ceil(10^18 · 0.05 / 31,536,000)` = 1,585,489,600 units; the debt, exact 1,000,000.0016 atoms, is
  reported as 1,000,001 (rounded up). At the lowest non-zero rate (1 bps a year) a one-second step is
  still 3,170,979 units of the index: no accrual is lost to truncation.
- **One year**: in one step, 1 USDC at 5% owes exactly 1,050,000 atoms; accrued every hour, the
  index matches `(1 + 0.05/8,760)^8,760` within 10^-12 and the debt is that value rounded up.
- **Drift of the rounding**: at most one index unit (10^-18 relative) per accrual in the pool's
  favour: 3.2 × 10^-11 relative after a year of per-second accruals.
- `accrual_matches_the_closed_form_at_every_step`: 300 random curves × 20 random steps, each step
  equal to the closed form exactly, the debt grows by exactly `shares · Δindex`, the reserve by
  exactly the floor of its share, and A by exactly the rest; floating point agrees within 10^-12.

**Overflow bound.** Two limits are checked on write: the rate at 100% utilisation is at most
10,000 bps a year (`MAX_BORROW_RATE_BPS`) and every cap is at most 10^13 atoms (10 million USDC,
`CAP_LIMIT`). Worst case: the whole pool lent out at the maximum rate, reserve factor 100%, accrued
every second for ten years.

| Quantity (u128 unless stated) | Bound after 10 years | Room under u128::MAX = 3.4 × 10^38 |
|---|---|---|
| per-second compounding factor | `(1 + 1/31,536,000)^(10 · 31,536,000) ≤ e^10 = 22,027` | |
| `borrow_index` | ≤ 2.2 × 10^22 | 10^16 × |
| `total_debt_shares` | ≤ 10^13 + one per issuance (shares are issued only while the debt is under its cap, at index ≥ 10^18) | |
| debt, atoms × 10^18 (`shares · index`) | ≤ 2.2 × 10^35; in atoms ≤ 2.2 × 10^17, inside u64 too | 1,500 × |
| interest of one accrual (`shares · Δindex`) | ≤ the debt above | |
| `reserve_scaled` | ≤ cumulative interest ≤ 10^13 · (e^10 − 1) atoms = 2.2 × 10^17 atoms → 2.2 × 10^35 | 1,500 × |
| `cash · 10^18 + debt` (A before the reserve) | `cash` is a u64: ≤ 1.8 × 10^37 + 2.2 × 10^35 | 18 × |
| `rate · dt` (argument of the division) | ≤ 10^22 · 3.2 × 10^8 = 3.2 × 10^30 | |
| share and redemption maths | 256-bit `mul_div`: a redemption pays at most A (`floor(s(A+1)/(S+1000)) ≤ A` for s ≤ S), so it never overflows | |

`ten_years_at_the_maximum_rate_and_the_caps_do_not_overflow` runs that worst case accrued every hour
for ten years (87,600 accruals, factor 22,014): every quantity computes, under u128::MAX / 100, and
the borrower can repay it all; one ten-year step gives exactly 11 ×; one day of per-second accruals
matches the closed form within 10^-12. At these limits the first quantity to overflow is the debt
and the reserve, after about 17 years (e^T · 10^31 = 3.4 × 10^38); the index lasts 47 years. An
overflow is an error (6001), never a wrap; it would stop accruals, hence every money instruction.

## Invariants: property test on the pure model [E]

`random_sequences_keep_the_pool_invariants`: 400 seeds × 250 steps, random curve and reserve factor
per seed, four lenders, three borrowers, operations lend (sometimes 1 to 3 atoms), redeem (partial or
all), borrow, repay (sometimes more than owed), accrue (0 s, 1 s, up to an hour, up to 60 days),
realised loss after a partial recovery, donation. Counts over the run: 22,194 lends, 8,455
redemptions, 10,359 borrows, 4,041 repayments, 12,120 accruals with interest, 3,483 losses reaching
the lenders, 245 redemptions refused for lack of cash (the test fails under 100 of any kind). After
every step:

- total shares = Σ positions; total debt shares = Σ accounts;
- A ≥ 0; the holders' redeemable values sum to at most floor(A) and miss it by at most one atom per
  holder plus the virtual shares' claim;
- the share price (exact fraction, compared in 256 bits) never falls except on a step that
  socialised a loss;
- utilisation within [0, 10^18]; the token account holds at least the books' cash;
- at every deposit, the same deposit redeemed at once returns at most what went in;
- a second accrual in the same second changes nothing.

At the end, every borrower repays and every lender redeems: lenders as a whole never take out more
than they put in plus the interest credited to them (without any interest: not more than they put
in). Also `many_dust_round_trips_never_extract_value` (20,000 dust round trips next to a large lender
with interest running) and `a_first_depositor_cannot_take_from_the_next_one`.

## LiteSVM on the real program [E]

`tests/pool.rs`, 10 tests: launch parameters, sizes and the pinned `LenderPosition` discriminator;
lend and redeem (shares, balances, errors, someone else's position); a position address funded in
advance by a griefer; the lending cap (launch 200 USDC, lowered below the level, never blocking
redemption) and every bound of the setter with a positive control at the bounds; guarded launch,
revocation and both pauses (redemption never blocked); the first-depositor attack with a real 1,000
USDC token transfer into the pool's account (victim gets 100 USDC back, the attacker its atom, the
donation stays in the account); redemption limited by cash while `fund_trade` has moved 100 of 150
USDC to a real Phoenix trading account (refused with `50000000 USDC atoms available` in the logs,
partial redemption up to 50, the rest after `defund`; the test asserts that `fund_trade` created no
debt); `accrue` by anyone, equal to the pure function and to the closed form, byte-identical when
repeated in the same second or with the clock behind, the old rate charged before a parameter
change; the two-step admin transfer (replace, cancel, refusals, the old admin locked out); the
version 2 → 3 migration.

## Mutation checks [E]

Each line changed, the tests run, the file restored (`cmp` against a copy); on-chain ones rebuilt
the SBF binary each time, and the final binary hashes as above.

| # | Mutation | Caught by |
|---|---|---|
| M1 | `lend`: shares minted rounded up | `a_first_depositor_cannot_take_from_the_next_one`, `random_sequences…` |
| M2 | `share_value`: A rounded up for a redemption | `random_sequences…` |
| M3 | `add_debt`: debt shares issued rounded down | `debt_shares_round_up…`, `random_sequences…` |
| M4 | `reduce_debt`: shares burned rounded up | `debt_shares_round_up…`, `random_sequences…`, `the_account_seams…` |
| M5 | `accrue`: reserve increment dropped | `a_loss_is_absorbed…`, `accrual_matches_the_closed_form…` |
| M6 | `redeem`: cash limit ignores the token account balance | `redemption_is_limited_by_the_cash_actually_there` |
| M7 | `lend`: cap comparison inverted | 11 tests |
| M8 | `write_off`: the reserve absorbs nothing | `a_loss_is_absorbed…`, `random_sequences…` |
| M9 | `accrue`: index growth rounded down | `accrual_matches_the_closed_form…`, `one_usdc_of_debt…` |
| C1 | on chain: `lend` ignores `deposits_paused` | `guarded_launch_and_pause_switches_gate_lending_only` |
| C2 | on chain: `accept_admin` without the pending-admin check | `the_admin_is_transferred_in_two_steps` |
| C3 | on chain: M6 in the binary (the token program then fails with its own error 1) | `redemption_is_limited_by_the_cash_while_usdc_is_on_phoenix` |

Twelve mutations, twelve caught.

## Existing tests changed

- `tests/collateral.rs::account_sizes_are_the_ones_the_interface_documents`: `Pool` 322 → 468 and `MarginAccount` 510 → 526 (both
  layouts grew); nothing else in that file.
- `migrate_margin_account.rs` unit test: `check_v1_margin_account` became `check_old_margin_account`
  (it also accepts version 2 and returns the length); every earlier assertion kept, the size
  assertion now pins version 2 = version 1 + 321 and version 3 = version 2 + 16, version 2 cases
  added; test renamed `the_v1_length_is_the_g0_layout_and_v1_v2_are_recognised`.
- `tests/idl.rs`: the six instructions, the last error (`NotPendingAdmin`), the six events and two
  more error pins added; the account list is unchanged and now says why `LenderPosition` is absent.

## Decisions where the design was silent [D]

1. **Cash is booked, not read**: the share price uses the books' `cash`; a redemption is limited by
   `min(cash, balance of the pool's USDC account)`. Donations are ignored (they stay in the account;
   no instruction sweeps them yet). The admin scaffolding's flows to Phoenix lower the balance, not
   the books.
2. **First-deposit protection**: virtual shares 1,000 and virtual assets 1 atom (shares carry three
   more decimals than USDC); a deposit minting 0 shares or a redemption paying 0 is refused.
3. **Reserve**: excluded from the share price, absorbs bad debt first, **never withdrawn** in this
   slice (no instruction); lenders are senior on cash (a redemption may use cash that backs the
   reserve, which stays a claim on the debt).
4. **Utilisation** `debt / (cash + debt)`, reserve not subtracted, so it stays within [0, 1].
5. Interest compounds at each accrual; the index grows at the base rate even with no debt (no
   economic effect without debt shares).
6. **Bounds**: rate at 100% utilisation ≤ 10,000 bps a year, caps ≤ 10 million USDC, kink 1 to 9,999
   bps: the limits under which the ten-year overflow argument holds.
7. **Launch values** written by `init_pool` (its accounts and arguments unchanged): lending cap 200
   USDC (the upper value of the design's $100 to $200 launch cap, as instructed), debt caps 0 (no borrowing until set), curve 2% / +10% to
   the kink at 80% / +60% above (72% at full use), reserve factor 10%.
8. `max_total_lent` caps the lenders' **assets** (principal plus interest), not the principal.
9. `deposits_paused` blocks `lend` (as instructed) with its own error, 6077 `LendingPaused` (6033 says
   "collateral deposits").
10. Admin proposal cancelled with the default key; `accrue` needs a signer (any) because it shares
    its account list with `accept_admin`.
11. The position is created by hand in `lend` (not `init_if_needed`, +5,752 B) and stays open at 0
    shares; it is therefore absent from the IDL (layout and discriminator documented and pinned).
12. Debt seams on `Pool` take `&mut MarginAccount`; `borrowing_paused` is enforced by
    `Pool::add_debt`; the allowlist, the asset freezes (`BORROWING_FROZEN`) and the health check are
    the borrowing instruction's, since they need accounts. `add_debt` also requires the books' cash.
13. No test-only build feature: the debt functions are tested as unit and property tests on the
    host; nothing was added to the interface for them.
14. `fund_trade` / `defund` do not accrue (their behaviour is frozen); `PoolAccrued` is emitted only by
    the `accrue` instruction.

## Decisions that changed during the build

- **Reserve and revenue**: "a reserve share of interest feeds an insurance buffer that absorbs bad debt first" and
  "Revenue: the reserve share" describe the same money twice: revenue taken out cannot also absorb
  bad debt. A rule is needed (e.g. only the reserve above a floor is revenue). The design also gives no
  curve, no reserve factor, no utilisation definition and no rounding rule.
- **Launch cap**: "$100 to $200 of USDC, the cap enforced by the program" does not say what is capped
  (principal, value, or the USDC in the account). Taken: the lenders' assets.
- **The health condition's `D`**: `D = USDC advanced to the trading account + to the hedge account + interest` reads as
  counters; with debt in shares of an index, D is the shares' value, and `usdc_funded` /
  `usdc_defunded` are not D. With Phoenix's $0.50 withdrawal fee "passed to the user",
  a repayment must apply only the USDC that reached the pool (stated on the `reduce_debt` seam).
- **Pause switches**: one `deposits_paused` switch now stops both collateral deposits and lending; the
  admin cannot pause one without the other.
- **The design's "cap on total Phoenix exposure"**: `max_total_debt` becomes that cap only once `borrow`
  replaces `fund_trade`; today `fund_trade` moves pool USDC outside every cap.
- Error 6049's message still says "version 1" though it now also covers version 2 (messages left
  frozen with the codes).

## Not proven

- **Interest on real debt on chain**: no instruction issues debt in this slice, so `add_debt`,
  `reduce_debt`, `write_off`, the reserve's growth and the socialised loss ran only in host tests
  (same source, not the SBF binary). On chain, accrual was exercised with no debt. **Since 4 to
  7 Dec:** the deployed binary accrued interest on real debt on mainnet, repaid it and grew the
  reserve (0.000251 USDC, `docs/launch-facts.md` section 4); `write_off` and a socialised loss have
  not run there.
- Ten years of per-second accruals were not run (hourly for ten years and per-second for one day
  were; the per-second bound is the analytic e^10).
- The compute cost of an accrual with debt (one more 256-bit product for the reserve, which stays on
  the fast path within the bounds [I]).
- Phoenix's withdrawal fee against the redemption limit (the fixture has none); nothing on mainnet
  as of 2 Dec.
- The TypeScript side: no vector for the `"lender"` seed; `LenderPosition` is not in the IDL, so a
  client generated from it (the TypeScript client) has no decoder for it. **Since then:** the
  client decodes it by hand (`decodeLenderPosition` in `packages/client/src/accounts.ts`) and the
  app derives the address with `deriveLenderPosition`; the lends the app built on 7 and 8 Dec were
  accepted on mainnet (`docs/launch-facts.md`, section 9). The seed still has no Rust vector.
- That the linker drops the unreferenced debt seams from the binary [I].
