# Collateral side: registry, calendar, escrow, allowlist (receipt, 2026-12-02)

The asset registry, the escrow, the exit clock (without Phoenix's price regime) and the guarded
launch's allowlist and pause switches. Built and run on LiteSVM 0.16 on 2026-12-02 between 08:20 and 08:50 UTC.
Nothing was deployed, signed or sent; the only network access was seven read-only `getAccountInfo`
calls to `api.mainnet-beta.solana.com` for the mint fixtures. The interface is in
`docs/contracts/program-interface.md` ("Collateral side"); the IDL is regenerated.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`). There,
TSLAx was listed with an escrow cap of 0.03 (`list-asset-2ewuHbxK…`), the calendar was written to
31 Dec 2027 (`init-calendar-3Loxero7…`), one wallet was allowlisted, 0.02619886 TSLAx was escrowed
on 4 Dec and 0.02181622 TSLAx withdrawn on 7 Dec (`deposit-473qGb7f…`, `withdraw-2bK8T2qk…`), and
the allowlist entry was closed (`revoke-2zkKf2qV…`). Source: `docs/launch-facts.md`, sections 2
and 3.

Labels: [E] executed here, [I] inferred, [D] decision taken here.

## What was built

| Item | Where | Status |
|---|---|---|
| `Asset` account `["asset", pool, mint]`: mint, token program (SPL Token or Token-2022, read from the mint's owner), decimals (read from the mint), class, issuer id, valuation kind (`PhoenixIndex`; `RateTimesIndex` laid out and refused), perp link, status (deposits paused, borrowing frozen, delisted), cap and escrowed total, `params_version`, weight table, 8 event windows, a corporate-action window | `state.rs`, `instructions/asset_admin.rs` | [E] |
| Weight table: 5 rows × 3 size tiers × (initial, maintenance) + `w_hedged` per row, 2 thresholds; invariants on write | `registry::validate_weight_table` | [E] unit + LiteSVM |
| Pool `risk_params_version` + `risk_params_hash`, written with a table, event `RiskParamsUpdated` | `set_weight_table` | [E] |
| Weight lookup `(asset, session state, value, level) → bps`: size tier, `EVENT` (min with the session row), `PRE` (min of current and next session) | `Asset::weight_bps`, `registry::exit_clock_rows`, `weight_for_rows` | [E] unit; not called on chain yet |
| Event windows: admin-set, sorted, ≤ 8; pruning by anyone | `set_event_windows`, `prune_event_windows` | [E] |
| `Calendar` account `["calendar", pool]`: coverage + closures (48) + early closes (16), init / replace / append with validation | `instructions/calendar.rs`, `registry::validate_calendar` | [E] |
| Exit clock: unix → ET (DST computed on chain) → session → next boundary → `PRE` | `sessions.rs` | [E] unit, cross-language, properties; not called on chain yet |
| Escrow: `deposit_collateral` / `withdraw_collateral`, escrow `["escrow", margin, mint]` created on first deposit, both token programs, 8 positions per margin account | `instructions/collateral.rs` | [E] on real mint bytes |
| Margin account layout version 2 + `migrate_margin_account` (realloc of version 1) | `instructions/migrate_margin_account.rs` | [E] on a forged version 1 account |
| Effective ScaledUiAmount multiplier, `floor(m · 10^12)` by exact integer decomposition of the f64 | `token_ext.rs` | [E] on real mint bytes |
| Allowlist `["allowed", pool, owner]` (`allow_owner`, `revoke_owner`), pool `guarded` (true at init), `deposits_paused`, `borrowing_paused` (stored only) | `instructions/pool_admin.rs` | [E] |

## Commands and their summary lines (repository root, 2026-12-02 08:49 UTC)

```
cargo fmt --all -- --check                                   exit 0
cargo build-sbf --manifest-path programs/vigil/Cargo.toml    exit 0
cargo test --workspace                                       exit 0
cargo clippy --workspace --all-targets                       exit 0, 0 warnings
cd risk && uv run pytest                                     26 passed in 1.59s, exit 0
pnpm run test                                                Test Files 14 passed (14), Tests 457 passed (457), exit 0
```

`cargo test --workspace`, per binary:

| Binary | Result |
|---|---|
| phoenix-cpi `pin_against_sdk` | 14 passed |
| vigil unit tests | 42 passed (17 before; 25 new: sessions 10, registry 8, token_ext 6, migration 1) |
| `collateral` (new, LiteSVM) | 19 passed |
| `collateral_pda_vectors` (new) | 2 passed |
| `fixture_guard` | 5 passed |
| `g0_local` | 5 passed |
| `idl` | 1 passed |
| `pda_vectors` (committed vectors unchanged) | 3 passed |
| `predeploy` | 6 passed |
| `probes` | 2 passed |
| `scaled_ui` (new) | 2 passed |
| `sessions_cross` (new) | 3 passed |
| **Total** | **104 passed, 0 failed** (53 before) |

`risk/` now has 26 tests (23 before; 3 new in `tests/test_session_vectors.py`).

Existing tests were changed in one way only: `g0_local.rs`, `predeploy.rs` and `idl.rs` allowlist
the user before `open_margin_account` (the pool is now guarded at init), and `idl.rs` lists the new
instructions, events, accounts and last error code. No assertion was removed or relaxed.

## Binary size and deploy rent

| | Bytes | Rent at (bytes + 173) × 6,960 lamports |
|---|---|---|
| Before (pre-deploy pass) | 324,984 | 2,263,092,720 (2.263 SOL) |
| After | **485,960** | **3,383,485,680 (3.383 SOL)** |
| Difference | +160,976 (+49.5%) | +1.120 SOL |

SHA-256 `44e09fe3afbc2a3ad22360a7e35a7c30a3af56090ba833d310b8b2dd32a59875`, opt-level "z", same hash
on a rebuild. No dependency was added to the program: Token-2022 extensions, token accounts and the
three token CPIs (`TransferChecked`, `InitializeAccount3`, `GetAccountDataSize`) are hand-built and
pinned by tests. By symbol size the growth is Anchor's account validation and Borsh code of the 15
new instructions and 3 new account types (collateral 35 kB, asset admin 21 kB, calendar 17 kB, pool
admin 16 kB, migration 7 kB, state serialization). The exit clock, the weight lookup and the
multiplier conversion are **not in the binary yet** (no instruction calls them; the linker drops
them): they arrive with the health engine.

## Compute units (LiteSVM, z build, whole Vigil invocation)

| Instruction | CU |
|---|---|
| `deposit_collateral`, first (creates the escrow) | 52,916 to 53,210 SPL Token; 56,037 to 60,776 Token-2022 |
| `deposit_collateral`, escrow exists | 41,234 to 43,247 |
| `withdraw_collateral` | 38,616 to 41,796 |
| `list_asset` | 27,587 to 29,087 |
| `set_weight_table` | 27,073 to 27,775 |
| `set_asset_config` | 22,764 to 22,770 |
| `set_event_windows` (4) / `set_corporate_action_window` / `prune_event_windows` | 23,439 / 22,682 to 22,685 / 16,742 |
| `init_calendar` / `replace_calendar` / `append_calendar` | 30,872 / 29,674 / 28,840 |
| `allow_owner` / `revoke_owner` / `set_pool_switches` | 15,205 / 9,916 / 8,253 to 8,261 |
| `migrate_margin_account` | 12,083 |
| `open_margin_account` (allowlisted) / `init_pool` | 38,403 / 46,487 |

Escrow accounts: 175 bytes and 2,108,880 lamports for the xStocks (Token-2022: account type,
`TransferHookAccount`, `PausableAccount`), 165 bytes and 2,039,280 lamports for JitoSOL [E].

## Real mint fixtures and the effective multiplier

`tests/fixtures/mints/*.json`: `getAccountInfo` (base64, finalized) at slots 476,500,173 to
476,500,192, 2026-12-02 08:24 UTC. All seven escrow on LiteSVM (deposit then partial withdrawal)
[E, `every_t22_fixture_and_the_legacy_one_can_be_escrowed`].

| Mint | Program | Decimals | Effective at the first read (12-01 20:40 UTC) | At the fetch (12-02 08:25 UTC) | As read on mainnet on 2026-12-01 |
|---|---|---|---|---|---|
| SPYx | Token-2022 | 8 | 1.007474126658 | same | 1.0074741 ✓ |
| QQQx | Token-2022 | 8 | 1.003456075896 | same | 1.0034561 ✓ |
| NVDAx | Token-2022 | 8 | 1.001701196801 | **1.002820094544** | 1.0017012 ✓ (then) |
| TSLAx | Token-2022 | 8 | 1 | 1 | 1 ✓ |
| NVDAon | Token-2022 | 9 | 1.002833173827 | same | 1.0017152: **stale**, both fields rewritten since |
| NVDA (Backpack) | Token-2022 | 6 | 1.001116999160 | same | 1: **stale**, rewritten in place, timestamp 0 |
| JitoSOL | SPL Token | 9 | 1 (no extension) | 1 | 1 ✓ |

Scale 10^12, rounding toward zero, computed exactly from the f64's mantissa and exponent with
integers (the conversion performs no floating-point operation); expected integers from Python
`fractions.Fraction` on the same bits. NVDAx staged a new multiplier activated at 2026-12-02 01:30
UTC (1796175000), not the 00:30 UTC xStocks documents: a reader of the stored `multiplier` alone
would undervalue NVDAx by 11.2 bps from then on [E].

## Cross-language session check

`risk/scripts/export_session_vectors.py` exports 19,071 instants (11,680 boundary edges ±1 s for
04:00, 09:30, 13:00, 16:00, 20:00 ET every day; 2,920 PRE starts; 1,460 midnights; 12 around the
four DST changes; 2,999 random), all in [2026-01-01, 2028-01-01) UTC, with Python's
`session_at` and `phase_at`; `risk/tests/test_session_vectors.py` pins the committed file to a
fresh export. `tests/sessions_cross.rs` recomputes all of them with the program's exit clock on
the calendar the tests load (2025-12-01 to 2027-12-31; the design's calendar for 2026-12 onward and
Python's computed dates before, which agree on the overlap) [E]:

| Result | Vectors |
|---|---|
| Agree (Python `OPEN` = `OPEN` with the same `PRE`; `OVERNIGHT` = `EXTENDED` in pre/post, `NIGHT` when closed; `WEEKEND` = `WEEKEND`) | 17,509 |
| Python `WEEKEND`, program `EXTENDED`: post-market 16:00 to 20:00 before a closed day (every Friday, holiday eves). First: Wed 2025-12-31 19:07:15 EST | 494 |
| Python `WEEKEND`, program `NIGHT`: 20:00 on the eve of the reopening day to 04:00 (every Sunday night, holiday evenings). First: Thu 2026-01-01 20:00 EST | 656 |
| Python `WEEKEND`, program `EXTENDED`: pre-market 04:00 to 09:30 of the reopening day (every Monday, the day after a holiday). First: Fri 2026-01-02 04:00 EST | 412 |
| Unclassified | **0** |

**Finding: the two do not define the same thing.** `vigil_risk.sessions` labels an instant by the
close-to-open interval around it (`OPEN`, `OVERNIGHT`, `WEEKEND`, the unit the gap dataset is
calibrated on); the program's exit clock labels it by the hour (`OPEN`, `EXTENDED`, `NIGHT`,
`WEEKEND`, weekend = Friday 20:00 to Sunday 20:00), as the design specifies. The 1,562 disagreements (8.2%) are
all of the three kinds above, counted and pinned in the test; none was aligned. The PRE flag agrees
everywhere Python defines one (the last 15 minutes of `OPEN`). Consequence for the risk model [I]:
the `WEEKEND` weights are calibrated on the whole Friday-close-to-Monday-open gap but apply on chain
only from Friday 20:00 to Sunday 20:00; Friday post-market and Sunday night to Monday's open use the
`EXTENDED` and `NIGHT` rows. That is right only if the perp can be traded at external prices in
those hours (rule C of the hedge, which is the premise of the design); otherwise those rows must carry
the weekend tail.

Properties [E]: walking every boundary from 2026-01-01T00:00Z to 2027-12-31 20:00 ET, each is
strictly later than the previous one, changes the session, falls on 04:00/09:30/13:00/16:00/20:00
ET, and the session holds up to it and changes exactly at it; 200,000 random instants in that range
each lie in exactly one segment and have its session (all four sessions hit); the clock never fails
inside it. Outside the coverage, 20,000 random instants give either `CalendarNotCovered` or, for a
Saturday or Sunday whose next day is known, `WEEKEND`/`NIGHT`; never `OPEN` or `EXTENDED`.

## Mutation checks [E]

Each removes one check, rebuilds the SBF program, runs the test that should catch it, and restores
(`cargo test -p vigil-tests --test <binary> <filter>`):

| Mutation | Test | Result with the mutation | Restored |
|---|---|---|---|
| deposit: allowlist check removed | `collateral the_guarded_pool` | FAILED, exit 101 | ok, exit 0 |
| deposit: transfer-hook check removed | `collateral transfer_hook_or_paused` | FAILED, exit 101 | ok, exit 0 |
| deposit: cap check removed | `collateral cap_across_users` | FAILED, exit 101 | ok, exit 0 |
| withdraw: destination-owner check removed | `collateral only_to_the_owner` | FAILED, exit 101 | ok, exit 0 |
| withdraw: interim funding condition replaced by `true` | `collateral no_phoenix_funding` | FAILED, exit 101 | ok, exit 0 |
| escrow frozen check removed | `collateral frozen_escrow` | FAILED, exit 101 | ok, exit 0 |
| exit clock: early-close afternoon `EXTENDED` instead of `WEEKEND` | `sessions_cross every_python_vector` | FAILED, exit 101 | ok, exit 0 |
| weight table: hedged ≥ unhedged invariant removed | `collateral weight_tables_are_validated` | FAILED, exit 101 | ok, exit 0 |

## Decisions where the design was silent [D]

1. **Holidays in the hourly sessions.** A weekday closure is treated like a Saturday: `WEEKEND` from
   20:00 on the last trading day before it (13:00 after an early close) to 20:00 on the eve of the
   next trading day; the night after it is `NIGHT`. This keeps the exit clock's weekend (Friday 20:00 to
   Sunday 20:00), matches Phoenix's published pattern for 2026-12-24/25, and agrees with the
   Python test that puts 20:00 on the eve of Thanksgiving in `WEEKEND`.
2. An early-close day followed by a trading day (none in 2026–2027) is `WEEKEND` from 13:00 to
   20:00, then `NIGHT`.
3. `PRE` applies before **every** boundary, as `next_boundary − ts ≤ 900 s`, with the lower of the
   two rows: before a rising boundary that is the current row, so it changes nothing.
4. The size tier applies to the whole value of a position (the weight `w(a, s, x)` of the design), not by bracket.
5. Units: weights in bps (`u16`); USD in micro-USD (`u64`); calendar dates as day numbers (`u32`,
   days since 1970-01-01, ET days); windows `[start, end)` in unix seconds.
6. Calendar capacity 48 closures, 16 early closes; weekends never listed; append only after the old
   coverage. The test calendar covers 2025-12-01 to 2027-12-31 so that every UTC instant of 2026 and
   2027 has a session; dates before 2026-12-01 come from `vigil_risk.sessions` (the calendar file
   the design came with starts on 2026-12-01).
7. Risk parameters: version ≥ 1, never decreasing; a higher version replaces the pool's hash, the
   same version must carry the same hash; each asset records the version it was written under.
8. Revoking an owner closes its `Allowed` account. `set_pool_switches` sets all three switches at
   once. Withdrawals have no switch.
9. Escrow at a Vigil PDA (not an associated token account), sized by `GetAccountDataSize` (175 bytes
   for xStocks, no `ImmutableOwner`), never closed by this slice; lamports pre-sent to its address
   do not block its creation.
10. Deposits record what reached the escrow (balance difference), check the cap against `amount`
    before the transfer, and stay open while USDC is outstanding on Phoenix.
11. Interim withdrawal rule: `usdc_defunded >= usdc_funded`. The destination must be a token account
    of the mint whose owner field is the margin account's owner (any such account, not only the ATA).
12. Margin layout: version 2 appended after the first layout's fields (`docs/g0-local.md`); version 1 accounts are reallocated by a
    permissionless `migrate_margin_account`. Pool fields were appended without migration (on 2 Dec
    no pool existed anywhere; the mainnet pool was created on 4 Dec by the deployed binary).
13. Listing refuses a mint with a transfer-hook program set and the `RateTimesIndex` valuation; a
    hook installed later blocks deposits (6038).
14. Event windows: starts strictly increasing, overlaps allowed, pruned when `end ≤ now`. One
    corporate-action window, admin-set, `{0, 0}` clears it; not derived from the mint.
15. Multiplier fixed point `floor(m · 10^12)`, computed without floating-point operations; a
    non-positive, non-finite or sub-10^-12 multiplier is an error (6068), never 0 or 1.
16. New errors 6030 to 6068 appended; 6067 and 6068 are for the next slice's use of the pure functions.

## Decisions that changed during the build, and findings

1. **The design's exit clock vs `vigil_risk.sessions`**: different taxonomies (interval vs hour), 1,562 of 19,071
   vectors differ, all classified above. Either the design's weekend boundaries or the calibration
   unit should be stated as the one the weights mean.
2. **The exit clock is silent on the night before a weekday holiday** ("NIGHT ... Sunday to Thursday nights"
   would make the eve of Thanksgiving a NIGHT): decision 1.
3. **The design's whole-position size tiers make credit non-monotonic**: with weights 80% below $100k
   and 75% above, $99,999 of collateral gives $79,999 of credit and $100,000 gives $75,000. Use
   bracket (marginal) tiers or constrain the published tables.
4. **`CORPORATE_ACTION` cannot always be placed "24 hours around a multiplier change"**:
   Backpack rewrote NVDA's multiplier in place with timestamp 0 (no advance notice), Ondo rewrote both
   fields of NVDAon, and NVDAx activated at 01:30 UTC rather than the documented 00:30. The admin
   window cannot anticipate the first two; reading the effective multiplier at every valuation (as
   built) is what protects the value.
5. **Our token survey of 1 Dec 2026 is stale for two mints one day later**: NVDAon 1.0017152 → 1.0028332,
   Backpack NVDA 1 → 1.0011170 (fixtures of 2026-12-02).
6. **The design's escrow "179-byte account, 0.00214 SOL"** is the associated token account (with
   `ImmutableOwner`); the PDA escrow is 175 bytes, 0.00211 SOL.
7. **Interim withdrawals and Phoenix's $0.50 fee **: `defund` records what
   arrives, so after any fee `usdc_defunded < usdc_funded` and the interim rule blocks withdrawals
   until the health engine replaces it.
8. **Rent of the decisions of 2 Dec**: the program is now 485,960 B, 3.383 SOL.

## What is not proven

- Nothing on mainnet: no escrow transaction there, and LiteSVM's Token-2022 is build 11.0.0,
  not necessarily mainnet's. **Since 4 Dec:** a deposit, a withdrawal and the seizure of a
  liquidation ran on mainnet's Token-2022 with TSLAx (above, and `liquidate-bot-2FxFC69R…`); other
  mints have not.
- Pause, hook and freeze refusals were exercised by editing the real mint and escrow bytes, not by
  an issuer action. A transfer-fee mint (the `received < amount` path) and a permanent-delegate
  seizure (escrow below the recorded position) were not exercised.
- The migration ran on a version 1 account forged from a version 2 one, not on an account written
  by the first binary (`docs/g0-local.md`).
- The exit clock, the weight lookup and the multiplier are pure functions tested on the host; no
  instruction calls them yet, so their on-chain compute cost is unmeasured. Phoenix's price regime
  is not read; `borrowing_paused`, `borrowing_frozen` and the corporate-action window are stored and
  not enforced.
- The 2027 calendar rests on NYSE's page alone (the note of the calendar file the design came with); dates before 2026-12-01 rest
  on `vigil_risk.sessions`' rules.
- No TypeScript client or Vitest vector for the four new seeds at the time; `tests/collateral_pda_vectors.rs`
  freezes them on the Rust side only.
