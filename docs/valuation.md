# Valuation slice: receipt (2026-12-02)

Phoenix's price read on chain (the values match Phoenix's API, the compute units are measured), the
two clocks and `CORPORATE_ACTION`. Run on 2026-12-02 between 09:00 and 09:52 UTC, on macOS
(Apple Silicon), `cargo build-sbf` from the Solana CLI's platform tools, LiteSVM 0.16 with the
pinned mainnet Phoenix binaries. Nothing was deployed, signed or sent to a cluster. One read-only
`getAccountInfo` went to the public mainnet RPC and eighteen GETs to Phoenix's public API (the
fixture below); the first attempt of the account read was cut by the network (`IncompleteRead`)
and was repeated once.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`) and
has valued one real position there, 0.02619886 TSLAx against the TSLA perp, in the transactions of
4 to 7 Dec that check health; on 7 Dec at 14:37 UTC it priced TSLAx at 360.57 (`liquidate-bot-2FxFC69R…`).
Phoenix's weekend band was read by read-only passes from 4 to 7 Dec (`evidence/weekend-20261205/`).
Source: `docs/launch-facts.md`, sections 3 to 5.

Labels: **[E]** executed here, **[I]** inferred, **[D]** decision taken in this slice where the
spec was silent.

## What was built

| Item | Where | Status |
|---|---|---|
| Zero-copy decoder of one `PerpAssetMap` entry: mark, five oracle spot prices with their slots, stale threshold, orderbook, tick size, asset id, base-lot decimals, flags, after-hours radius, last known index and its expiry, band in bps; bounds-checked (short account, wrong discriminant, index ≥ `slots_used`, spot-collateral slot, tombstone: errors) | `crates/phoenix-cpi/src/perp_asset_map.rs` | [E] unit tests; pinned against the SDK on every active mainnet entry (115) and the fixture exchange's map (3) |
| Mainnet fixture: the whole account (1,622,064 B) gzip-compressed, slot 476,510,927, SHA-256 `5ddbaddc28a22bc039dc3e855ffa9db23a32a76e2a225929aedd728cf8471eea`, with Phoenix's API answers for NVDA, TSLA, SPY, QQQ, AAPL, GOOGL, META, MU, CRCL | `tests/fixtures/perp-asset-map/`, fetched by `tests/tools/fetch_perp_asset_map.py` | [E]; length and hash checked on every load |
| Price rules (staleness, index, both regimes, stale value, deviation, band saturated, reopen) | `programs/vigil/src/valuation.rs::price_state` | [E] unit + LiteSVM |
| Two clocks | `valuation::combine_clocks` | [E] unit + property test + LiteSVM |
| Bracketed size tiers (credit function replacing the single-weight lookup) | `registry::bracket_credit`, `credit_for_rows`, `Asset::credit` | [E] unit + property tests |
| Corporate-action detection on chain | `valuation::assess_multiplier`; `Asset` fields; `refresh_asset` | [E] unit + LiteSVM on real mints and forged variants |
| Position valuation (pure) and `view_collateral` (read-only, `set_return_data`) | `valuation::value_position`; `instructions/valuation.rs` | [E] LiteSVM on the real map and mints |
| `set_valuation_guards` (admin; shares the `AdminAsset` account context) | `instructions/asset_admin.rs` | [E] LiteSVM |

New `Asset` fields (appended, 478 → 508 bytes): `last_multiplier`, `corporate_action_until`,
`corporate_action_multiplier`, `deviation_limit_bps` (default 100), `band_margin_bps` (default 50),
`corporate_action_threshold_bps` (default 100). New errors 6069 to 6073, appended. New events
`ValuationGuardsSet`, `MultiplierRefreshed`. No PDA seed and no existing error code changed.
Interface: `docs/contracts/program-interface.md` ("Valuation"); IDL regenerated.

## Commands and results [E]

From the repository root, with
`PATH=$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH`:

| Command | Exit | Summary |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | no output |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | 0 | `Finished release profile [optimized]`; `target/deploy/vigil.so` 537,808 B, SHA-256 `2b4dcf840b65ca3ac349e7bc871a0560328d1a252e19605f62ff109e892cd60e` |
| `cargo test --workspace` | 0 | 132 passed, 0 failed (lines below) |
| `cargo clippy --workspace --all-targets` | 0 | no warning, no error |
| `cd risk && uv run pytest` | 0 | `26 passed in 1.65s` |
| `pnpm run test` | 0 | `Test Files 14 passed (14)`, `Tests 457 passed (457)` |
| `VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl` | 0 | `27 instructions, 74 errors, 25 events, 5 account types` |

`cargo test --workspace`, one line per test binary:

```
phoenix-cpi lib             test result: ok. 3 passed; 0 failed
phoenix-cpi pin_against_sdk test result: ok. 14 passed; 0 failed
vigil lib                   test result: ok. 55 passed; 0 failed
vigil-tests lib             test result: ok. 0 passed; 0 failed
collateral                  test result: ok. 19 passed; 0 failed
collateral_pda_vectors      test result: ok. 2 passed; 0 failed
fixture_guard               test result: ok. 5 passed; 0 failed
g0_local                    test result: ok. 5 passed; 0 failed
idl                         test result: ok. 1 passed; 0 failed
pda_vectors                 test result: ok. 3 passed; 0 failed
perp_asset_map              test result: ok. 3 passed; 0 failed
predeploy                   test result: ok. 6 passed; 0 failed
probes                      test result: ok. 2 passed; 0 failed
scaled_ui                   test result: ok. 2 passed; 0 failed
sessions_cross              test result: ok. 3 passed; 0 failed
valuation                   test result: ok. 9 passed; 0 failed
```

`pda_vectors` and `collateral_pda_vectors` pass unchanged.

## Size and rent [E]

| Binary | Bytes | Deploy rent, (bytes + 173) × 6,960 lamports |
|---|---|---|
| Before this slice | 485,960 | 3,383,485,680 lamports = 3.383 SOL |
| After | 537,808 | 3,744,347,760 lamports = 3.744 SOL |
| Difference | +51,848 | +0.361 SOL |

Budget: under 700,000 B, 162,192 B left.

**Sharing account contexts (attempted before adding code).** Every group of admin instructions with
identical account lists already shared one context (`AdminAsset` for four asset writes,
`UpdateCalendar` for two calendar writes); no other pair of admin instructions of the registry,
calendar or pool has the same accounts, so any further sharing changes an instruction's interface.
Measured: `set_pool_switches` moved onto `AdminAsset` (which adds an `asset` account to it) built at
483,776 B, **2,184 B saved**, with an interface change. Reverted on both counts (below 10 KB, and an
interface change); the rebuilt binary was 485,960 B again. The new `set_valuation_guards` reuses
`AdminAsset`.

## Compute units [E]

LiteSVM 0.16, binary above, the real mainnet map (1.62 MB) installed at its mainnet address and
recorded by the pool, the real mints, no compute-budget instruction; the figure is Vigil's whole
invocation (`tests/valuation.rs`).

| `view_collateral` | CU |
|---|---|
| 1 position (NVDAx, at the fetch instant, `EXTENDED`) | 47,368 |
| 4 positions (NVDAx, TSLAx, SPYx, QQQx) | 100,331 |
| 8 positions (+ NVDAon, NVDA_BP, and two copies of real mints at new addresses linked to AAPL and META) | 170,533 |
| 1 position across sessions (`OPEN` … Christmas, outside the calendar) | 43,512 to 55,984 |

The marginal position costs about 17,550 CU ((170,533 − 100,331) / 4): asset deserialization, mint
TLV walk, multiplier conversion, the price rules and two bracket credits. The 1k to 3k CU
estimate of our read-only mainnet measurements of 1 to 2 Dec 2026 for the raw read alone is not contradicted, but the read is a small part of a position's
cost; where the rest goes was not profiled. The session spread comes from the exit clock's
boundary search. Other instructions: `refresh_asset` 18,906 to 19,142; `set_valuation_guards`
23,775; `list_asset` 29,341 to 35,343 (it now reads the Clock and the multiplier; 27,587 to 29,087
before). Hawkeye `view_bbo`, the alternative, costs 171k to 251k CU for one market (our read-only mainnet measurements of 1 to 2 Dec 2026).

## Decode against Phoenix's API, same moment [E]

Account read at slot 476,510,927 (2026-12-02 09:02:33 UTC, 04:02 ET, pre-market); the API's
mark-price answers came 19 to 41 slots later. Identity and scales are exact on all nine markets
(asset id = API `assetId`, orderbook = `marketPubkey`, tick size, base-lot decimals,
`isAfterHours`/`isReopen` = flag bits 2/1, after-hours radius 0). Marks:

| Market | Entry | Decoded mark | API mark (slots later) | Difference | Median of 5 spot | Band bps |
|---|---|---|---|---|---|---|
| NVDA | 39 | 152.92 | 152.92 (19) | +0.00 bps | 15,292 ticks | 500 |
| TSLA | 42 | 418.77 | 418.76 (22) | +0.24 | 41,867 | 500 |
| SPY | 78 | 737.09 | 737.02 (25) | +0.95 | 73,709 | 500 |
| QQQ | 79 | 663.73 | 663.73 (25) | +0.00 | 66,358 | 500 |
| AAPL | 40 | 352.94 | 352.81 (29) | +3.68 | 35,278 | 500 |
| GOOGL | 43 | 296.10 | 296.07 (33) | +1.01 | 29,610 | 500 |
| META | 49 | 644.05 | 644.22 (33) | −2.64 | 64,384 | 500 |
| MU | 44 | 711.90 | 712.00 (39) | −1.40 | 7,117 | 667 |
| CRCL | 52 | 48.885 | 48.837 (41) | +9.83 | 48,885 | 1,000 |

Tolerance asserted: 13 bps. It is not the "identical, or 2 to 3 ticks at 18 to 26 slots of
lag", of our read-only mainnet measurements of 1 to 2 Dec 2026, which AAPL (13 ticks), META (17) and CRCL (48) exceed at 29 to 41 slots of lag. It is the drift
of the mark over that lag as the cadence logs of the same measurements show it: 18,801 pairs of polls 15 to 45
slots apart (NVDA, TSLA, SPY; cash, post-market, overnight), p50 0.24, p99 10.3, **p99.9 12.14**,
max 31.7 bps, rounded up. The exact field-by-field agreement is with the SDK's decoder on the same
bytes (115 mainnet entries, 3 fixture entries).

On-chain against host: every `view_collateral` answer in `tests/valuation.rs` is compared field by
field with `valuation::value_position` run on the host on the bytes LiteSVM holds; the main scenario
is also checked against an independent computation written in the test (median of five, min with
the mark, `floor(q·m·P / 10^20)` in u128, the brackets of the `EXTENDED` row): 1,000 NVDAx =
$153,351.25 (index $152.92, multiplier 1.002820094544), `C_init` $104,678.31, `C_maint` $112,345.87.

## Tests added and changed

Added: decoder unit tests (3); `tests/perp_asset_map.rs` (3: SDK pin on mainnet, API comparison,
SDK pin on the fixture exchange); valuation unit tests in `valuation.rs` (11, including the property
"adding Phoenix's clock never raises a weight or a credit" on 20,000 random tables and states);
bracket tests in `registry.rs` (3: worked brackets, properties on 3,000 random valid tables:
non-decreasing, ≤ value, marginal ≤ 1 micro-USD; equality with the old single-weight result when the
three tier weights are equal, 5,000 tables); `tests/valuation.rs` (9 LiteSVM tests: external regime
against an independent computation, eight sessions through warped clocks, internal regime with band
saturation and a missed transition, stale oracles and deviation, a pending 10:1 split with
`refresh_asset`, an in-place rewrite with a zero timestamp and a dividend-sized change, an event
window, CU for 1/4/8 positions, account validation and read-only).

Changed (the decided behaviour change of the bracketed tiers, and the new fields):

| Test | Change | Why |
|---|---|---|
| `registry::tests::the_size_tier_follows_the_thresholds` | removed, replaced by `brackets_apply_each_tier_to_its_own_slice` | it asserted the single-weight lookup (`weight_for_rows`, `size_tier`), which no longer exists |
| `registry::tests::pre_takes_the_lower_of_the_two_sessions`, `event_takes_the_lower_of_the_event_and_session_rows`, `asset_weight_uses_its_own_event_windows` | `weight_for_rows(…, 0, …)` / `Asset::weight_bps` became `credit_for_rows(…, 10_000, …)` / `Asset::credit`; same expected numbers (a credit of 10,000 micro-USD inside tier 0 equals the weight in bps); the `Asset` literal gained the six new fields | API replaced |
| `tests/collateral.rs::account_sizes_are_the_ones_the_interface_documents` | `Asset` 478 → 508 | six appended fields |
| `tests/idl.rs::committed_idl_matches_the_program` | three instructions, two events and two named errors added to the expected sets; the last error is now `InvalidValuationGuard` (6073) instead of `InvalidMultiplier` (6068, still checked by name) | errors appended |

## Mutation checks [E]

Each: the guard removed or weakened, the named tests run, the source restored (byte-compared with a
copy) and the suite re-run green.

| # | Mutation | Caught by |
|---|---|---|
| M1 | index needs 1 fresh write instead of 3 (`price_state`) | `external_regime_prices_and_staleness` |
| M2 | deviation check removed | `deviation_freezes_strictly_above_the_limit` |
| M3 | two-clock disagreement never detected | `two_clocks_agree_or_take_every_session_row`, `a_position_is_valued_with_both_prices_and_the_brackets` |
| M4 | band margin dropped from the saturation test | `internal_regime_band_and_expiry` |
| M5 | corporate-action window never active | `a_pending_split_opens_the_window…`, `an_in_place_rewrite…`, `a_small_change_only_updates_the_stored_value` |
| M6 | `perp_asset_map` owner constraint removed (SBF rebuilt) | LiteSVM `the_view_validates_its_accounts_and_writes_nothing` ("map not owned by Phoenix should fail but succeeded") |
| M7 | orderbook identity not checked | `the_perp_link_and_the_mint_are_checked` |
| M8 | extra remaining accounts accepted (SBF rebuilt) | LiteSVM `the_view_validates_its_accounts_and_writes_nothing` ("an extra pair should fail but succeeded") |

## Decisions where the spec was silent [D]

1. **Identity of the perp entry**: the entry's orderbook (+920) must equal `asset.perp.orderbook`;
   the index only locates it. Phoenix's `asset_id` is not usable as identity: on mainnet it differs
   from the entry index on ten entries (GOLD `0x1_0014`, SNDK `0x2_0017`, SILVER, COPPER, BP, TXN,
   PEARL, EURUSD, GBPUSD, USDJPY), though it equals it on every listed equity.
2. **The pinned address** is the one `init_pool` recorded (`pool.perp_asset_map`, mainnet
   `2nHGAaEw…MFUC`), plus owner Phoenix and the discriminant; a compile-time constant would make the
   program unusable on the LiteSVM fixture exchange.
3. **Even count of fresh writes**: the lower middle value. A write from a slot after the current
   one is not counted.
4. **Stale value**: the lowest non-zero price recorded in the entry (mark, five spot writes of any
   age, last known index), 0 if none; borrowing frozen. The next slice must decide whether a
   liquidation may use it (the design allows liquidation only in `OPEN`).
5. **Internal expiry**: expired at `now >= expiry` (Phoenix's own rule is `now > expiry`, one
   second later).
6. **Deviation in the internal regime** is measured against the fresh oracle median (Phoenix's
   internal price published through the oracles) when three writes are fresh, else not measured.
7. **Band radius**: the smaller of the stored radius in ticks (when non-zero) and
   `floor(lki · bps / 10,000)`; margin `ceil(lki · margin_bps / 10,000)`; saturated also when the
   last known index or the mark is 0.
8. **Two-clock disagreement**: every session row joins the candidate set (the lowest applies);
   calendar not covering the instant: the same set plus `EVENT` if active, flag
   `CLOCK_UNAVAILABLE` instead of an error, so the view still values for de-risking.
9. **Reopen** (`asset_flags` bit 1) freezes borrowing (as proposed after our read-only mainnet measurements of 1 to 2 Dec 2026).
10. **Corporate action, effect time**: the mint's timestamp only when non-zero, past, less than 24 h
    old and the new multiplier is the one in force; otherwise the first instant the program sees
    the change. A change with no usable timestamp keeps its in-memory window open until
    `refresh_asset` records it (conservative; a keeper must run the refresh). An admin
    `corporate_action` window freezes borrowing but does not change the multiplier. The
    threshold is strict: exactly 1% is a small change.
11. **Value outputs**: both `value_init` (at `P_init`) and `value` (at `P_maint`); `credit_init` uses
    the first with initial weights, `credit_maint` the second with maintenance weights.
12. **Return data** fixed layout of 56 + 104 bytes per position (with the mint, the multiplier and
    both prices, so a client needs no other read).

## Decisions that changed during the build, and notes

1. **The design's `PhoenixIndex{asset_id}` and "entry at `48 + 1584·i`"**: the asset id is not the
   entry index on ten mainnet entries; the entry is located by index and proven by its orderbook.
2. **The two-clock rule**: "the most conservative row" does not say which rows are candidates when
   the calendar says `WEEKEND` and Phoenix prices externally (decision 8).
3. **The design's overlay list vs the 2 Dec decision**: "`CORPORATE_ACTION` (24 hours **around** a multiplier
   change)" against "until 24 hours **after** it takes effect"; built: from detection (or from the
   pending observation) to 24 h after the effect.
4. **Staleness**: "staleness limit of 50 slots" does not say per write or for the freshest one;
   after our read-only mainnet measurements of 1 to 2 Dec 2026 we proposed "freshest ≤ 50 slots and 3 of 5 within 150 slots"; the rule built
   (3 writes each ≤ 50 slots) is stricter. Per-signer intervals measured then reach 70 slots
   (p90 27 to 29), so three writes within 50 slots may fail occasionally and freeze borrowing
   spuriously [I]; at the fixture's instant the ages were 0 to 11 slots on every market read.
5. **Band saturated**: "the unhedged `WEEKEND` row applies" is not implementable here (no hedge
   yet); only the flag is produced.
6. **The design's size-tier example**: with brackets, $100,000 of stock gets $80,000 of credit at 80/75 (tested), not
   $75,000.
7. **LiteSVM fixture exchange**: its map's five spot prices are 0 on BTC, ETH and SOL, so the price
   rules read every fixture market as stale; valuation tests must use the mainnet map, as these do.
8. **The design's note** "the next slices share account structures across admin instructions": no unshared pair
   with identical accounts remains (measured above).

## Not proven

As written on 2 Dec, with what happened since:

- Nothing ran on mainnet; compute units are LiteSVM's. On mainnet the 1.62 MB map counts toward the
  transaction's loaded-data limit (64 MiB) [I]. **Since 4 Dec:** the valuation ran on mainnet inside
  the launch's transactions (above); `view_collateral` alone was not measured there.
- The internal regime, the band, the reopen bit and expired indexes were forged on real bytes; a
  real internal period (first chance Fri 4 Dec 20:00 ET) has not been read, and the stored radius in
  ticks has never been seen non-zero. **Since then:** the weekend of 5 to 7 Dec was read by
  read-only passes, every weekend pass priced on Phoenix's internal band (`evidence/weekend-20261205/`);
  no transaction was sent to the program during that band.
- Oracle cadence overnight and on weekends is unmeasured, so how often the 3-of-5-within-50-slots
  rule freezes borrowing in those sessions is unknown. **Since then:** the oracles were read writing
  about 18 times a minute through the night of 1 to 2 Dec and the weekend of 5 to 7 Dec
  (`evidence/night-20261202/`, `evidence/weekend-20261205/`); how often the rule freezes borrowing
  in those sessions is still not measured.
- The hedged notional is always 0 (no hedge account read yet); hedge relief and its withholding on
  a saturated band are untested on chain. **Since then:** hedge relief is tested on LiteSVM
  (`docs/hedge.md`) and a real hedge was held on mainnet from 4 to 7 Dec; its withholding on a
  saturated band has not been exercised on chain.
- The eight-position CU figure uses two copies of real mints at new addresses; `RateTimesIndex`
  assets are still refused at listing and not valued.
- The view was executed as a transaction in LiteSVM, not simulated through an RPC; mainnet
  Token-2022's build may differ from LiteSVM's 11.0.0.
- Where a position's ~17.5k CU goes was not profiled.
