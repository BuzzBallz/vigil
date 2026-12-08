# Vigil program interface

State of the program on 2026-12-02 (the first instructions, `docs/g0-local.md`, then the collateral side: registry, calendar,
escrow, allowlist; then valuation: Phoenix's price read on chain, guards, two clocks, corporate
actions, bracketed credit, `view_collateral`; then the lender pool: `lend`, `redeem`, `accrue`,
rate curve, insurance reserve, caps, two-step admin transfer, debt shares in the margin account;
then the health engine and borrowing: `borrow`, `repay`, `withdraw_from_trade`, `view_health`, the
health check of `withdraw_collateral`, hedge margin booked as debt; then the hedge:
`rebalance_hedge`, permissionless, with its margin by direct deposit, and the owner's carry floor
`set_hedge_floor`, the admin's hedge scaffolding removed; then recovery: `sweep`, permissionless and
called until done, the owner's `restore_delegate`, permissionless `liquidate`, the admin's
`revoke_delegate` removed; then, 3 Dec, the atomic unwind: `begin_unwind`, `end_unwind`, the
write-off at the top level only, and the owner's `withdraw_from_hedge`), for whoever writes the
TypeScript client. Generated from
`docs/contracts/vigil.idl.json` (account order, flags, PDA seeds, arguments, errors, events,
discriminators), then completed by hand where the IDL is silent: who may call, remaining accounts,
the derivations Anchor cannot express, compute units. `tests/idl.rs` rebuilds the IDL from the code
on every `cargo test --workspace` and fails if the committed file differs; it also checks every
instruction's discriminator and account flags against the Anchor-generated client builders.

- Program id: `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`. It was first a throwaway keypair; the
  program was deployed at this id on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`), and the binary on
  chain is the one this document describes (`docs/launch-facts.md`, section 2).
- Framework: Anchor 1.2.2. Instruction data = 8-byte discriminator + Borsh arguments.
- IDL: `docs/contracts/vigil.idl.json` (Anchor IDL spec 0.1.0), usable with `@coral-xyz/anchor`'s
  `Program`. Regenerate: `VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl`.

## Scaffolding status

Since the health slice (2026-12-02), borrowing is the owner's and is health-checked: `borrow`,
`repay`, `withdraw_from_trade` (see "Health and borrowing"). **`fund_trade` and `defund` are
removed** (their discriminators `ffaf9699b0edbc18` and `40b910c86d613464` no longer exist); what
replaced what:

| Removed | Replaced by | Difference |
|---|---|---|
| `fund_trade(amount)` (admin, outside the books) | `borrow(amount)` (owner) | books debt (`add_debt`: pause, caps, cash), borrowing ceiling, allowlist while guarded, initial health after |
| `defund(amount)` (admin, outside the books) | `repay(amount, TradeAccount)` (owner) | capped at the debt first; the debt falls by what reached the pool |
| (none) | `repay(amount, Wallet)` | from the owner's USDC account |
| (none) | `withdraw_from_trade(amount)` | trading-account cash to the owner, initial health after |
| interim rule of `withdraw_collateral` (`usdc_defunded >= usdc_funded`, 6045) | `C_init + E >= D` after the withdrawal, plus the corporate-action rule, only while debt is owed | 6045 `FundingOutstanding` is no longer raised (its code stays reserved) |

Since the hedging slice (2026-12-02) the hedge is `rebalance_hedge` (anyone) and
`set_hedge_floor` (the owner), see "Hedging". **`move_to_hedge`, `move_from_hedge` and
`hedge_order` are removed** (discriminators `594cf2ce91bf39ba`, `d4f1291f6b6b9869`,
`d839a5121b66e1b6` no longer exist; events `MovedToHedge`, `MovedFromHedge`, `HedgeOrderPlaced`
are gone; the Borsh type `OrderSide` is gone; error 6023 `InvalidOrder` is no longer raised, its
code stays reserved):

| Removed | Replaced by | Difference |
|---|---|---|
| `move_to_hedge(amount)` (admin) | `rebalance_hedge()` (anyone), growing | the margin a target hedge needs, by direct deposit into the hedge account (no trading-account round trip, so Phoenix's deposit cooldown does not block it), booked as debt |
| `hedge_order(...)` (admin, any size, any side) | `rebalance_hedge()` | size from the health engine and the owner's floor; sell to grow, buy reduce-only to shrink; limit = valuation price moved by the asset's slippage cap; refused on a stale price or saturated band |
| `move_from_hedge(amount)` (admin) | `rebalance_hedge()`, shrinking or with excess margin | margin back to the pool by the hedge account's own withdrawal, at most the debt; the debt falls by what arrived |

Since the recovery slice (2026-12-02) the delegate is taken back only by `sweep`, under its
condition, and given back only to the owner by `restore_delegate` (see "Recovery"). **`revoke_delegate`
is removed** (discriminator `8e42627e663c5ca3` and event `DelegateRevoked` `0ac8851deecfc17c` no
longer exist):

| Removed | Replaced by | Difference |
|---|---|---|
| `revoke_delegate()` (admin, any time) | `sweep(None)` step A (anyone) | only when the account would be unhealthy at maintenance even fully hedged; records `recovery = Sweeping`; emits `SweepProgress` |
| (none) | `restore_delegate()` (owner) | after a sweep opened, once `C_init + E ≥ D` |

`init_pool`, `open_margin_account` and `link_phoenix` are meant to stay.
`pool.usdc_funded` / `usdc_defunded` and the margin account's two counters remain, informational
only: USDC sent to Phoenix (`borrow`, margin of `rebalance_hedge`) and USDC that came back into the
pool (`repay` from the trading account, margin returned by `rebalance_hedge`).

## Addresses

### Vigil PDAs (seeds frozen: mainnet Phoenix accounts are tied to them)

| Account | Seeds | Program |
|---|---|---|
| pool | `"pool"`, usdc_mint | Vigil |
| pool USDC vault | `"pool_usdc"`, pool | Vigil |
| pool PhUSD transit | `"pool_phusd"`, pool | Vigil |
| margin account | `"margin"`, pool, owner | Vigil |
| trade authority | `"trade"`, pool, owner | Vigil |
| hedge authority | `"hedge"`, pool, owner | Vigil |
| trade authority's PhUSD account | `"trade_phusd"`, margin_account | Vigil |
| asset (one per collateral mint) | `"asset"`, pool, mint | Vigil |
| calendar (one per pool) | `"calendar"`, pool | Vigil |
| escrow token account (one per margin account and mint) | `"escrow"`, margin_account, mint | Vigil |
| allowlist entry | `"allowed"`, pool, owner | Vigil |
| lender position (one per lender) | `"lender"`, pool, owner | Vigil |
| hedge authority's PhUSD account (one per margin account) | `"hedge_phusd"`, margin_account | Vigil |

Seeds are UTF-8 bytes, keys are 32 raw bytes. `scripts/g0-mainnet/pda-vectors.json` holds test
vectors for the first seven; `tests/pda_vectors.rs` and a Vitest test check both implementations.
The next four (added 2026-12-02) are frozen by `tests/collateral_pda_vectors.rs` (literal addresses
for the mainnet USDC pool under the spike's program id); there is no TypeScript vector for them yet.
The lender position seed (lender pool, 2026-12-02) is frozen from now on; it has no vector yet.
The hedge PhUSD seed (hedging slice, 2026-12-02) is frozen by `tests/collateral_pda_vectors.rs`
(`BtcRRNpx3iy8jUgA6bCW53RBHUS29FFf2hT7ooqXtu96`, bump 255, for owner `[2; 32]` in the mainnet USDC
pool); it is an SPL Token account of PhUSD whose token authority is the hedge authority PDA,
created by the first `rebalance_hedge` that moves margin (the caller pays its rent, 165 bytes).
The escrow is a token account of the asset's token program whose token **authority** is the margin
account PDA; its address is the Vigil PDA above, not an associated token account.

### Derived elsewhere

| Account | Derivation |
|---|---|
| Vigil ProgramData | PDA `[vigil program id]` under `BPFLoaderUpgradeab1e11111111111111111111111` |
| Phoenix trader account (trade or hedge) | PDA `["trader", authority, [0u8, 0u8]]` under Phoenix (`pda_index` 0, `subaccount_index` 0) |
| Phoenix global vault | PDA `["vault", phusd_mint]` under Phoenix |
| GTI arena `i` (i ≥ 1) | PDA `["global_trader_index", i as u16 LE]` under Phoenix; `i = 0` is the header |
| ATB arena `i` (i ≥ 1) | PDA `["active_trader_buffer", i as u16 LE]` under Phoenix; `i = 0` is the header |

### Fixed addresses (mainnet and the SDK fixture alike)

| Name | Address |
|---|---|
| Phoenix | `EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih` |
| Phoenix log authority | `GdxfTLSsdSY37G6fZoYtdGDSfgFnbT2EmRpuePZxWShS` |
| Phoenix global config | `2zskx2iyCvb6Stg7RBZkt1f6MrF4dpYtMG3yMvKwqtUZ` |
| GTI header | `HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK` |
| ATB header | `2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok` |
| Ember | `EMBERpYNE6ehWmXymZZS2skiFmCa9V5dp14e1iduM5qy` |
| Ember state | `6ur7v6AXNpnHeEb6xuk7PyezvZ1i5GrgYyWZkNCpzbRz` |
| Ember vault | `FKcEb4TdPDTRuMnQDpSEPQBcrm15S73xiUD6Qf8ZLUkq` |
| SPL Token | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` |
| Token-2022 (collateral mints only) | `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb` |

Mainnet only (keypair accounts or real mints; `crates/phoenix-cpi/src/ids.rs`, module `mainnet`):
USDC `EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v`, PhUSD `PhUsd11YkbjSaWjFncfAAmatntsjx3MgDR9B6g1ks3A`,
PhUSD global vault `csZXgw2G58hbiWc9ndxaxrQVYVvqdXgQzYLuznEzHJu`, perp asset map
`2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC`, withdraw queue `3c3NTwpg7yW91FxijkHBXwVH1xUifun3Z8TC5eW5Si3K`.
`init_pool` records the perp asset map and withdraw queue in the pool; later instructions require
exactly those.

## Remaining accounts: Phoenix's trader index lists

Phoenix's global trader index (GTI) and active trader buffer (ATB) are each a header followed by
zero or more overflow arenas; the header's superblock (`num_arenas`, u16 at byte 52) counts them,
header included. Mainnet has one of each today (`num_arenas = 1`). Instructions that call Phoenix
or Hawkeye take both lists as **remaining accounts**, after their named accounts (and after the
`(asset, mint)` pairs where there are some, see below), in this order:

```
GTI header, GTI arena 1, ..., GTI arena n, ATB header, ATB arena 1, ..., ATB arena m
```

| Instruction | Remaining accounts | Lists writable? |
|---|---|---|
| `rebalance_hedge` | one `(asset, mint)` pair per non-empty position in slot order (read-only), then GTI list, ATB list | yes |
| `repay` | from the trading account: GTI list, ATB list; from the wallet: none | yes |
| `borrow`, `withdraw_from_trade` | one `(asset, mint)` pair per non-empty position in slot order (read-only), then GTI list, ATB list | yes |
| `withdraw_collateral` | while debt is owed: the pairs of the positions **after** the withdrawal, then GTI list, ATB list; with no debt, none are read | no (read-only accepted) |
| `view_health` | the pairs, then (once linked) GTI list, ATB list | no: every account read-only |
| `sweep` | the pairs, then GTI list, ATB list | yes |
| `restore_delegate`, `liquidate` | the pairs, then GTI list, ATB list | no (read-only accepted) |

(`link_phoenix` and `restore_delegate` call Phoenix's `DelegateTrader`, which takes neither list;
`restore_delegate` reads them for Hawkeye's view of the hedge account.)

Vigil checks: the first account of the lists is the GTI header (else 6026); the ATB list starts at
the first ATB header after it (else 6027); every account is owned by Phoenix (else 6028) and, where
the table says so, writable (else 6029). It passes the lists to Phoenix (and read-only to Hawkeye)
in the order given; Phoenix checks that the arenas are the ones its headers register, complete and
in order (`InvalidAccountData` otherwise, measured with one and two forged arenas per list). A
client must therefore read `num_arenas` from both headers before building a transaction and append
that many accounts per list. Today: two accounts, `[GTI header, ATB header]`.

## Instructions

`w` writable, `s` signer. "PDA" accounts are checked by seeds; "recorded" means the address must
equal the one stored in the pool (at `init_pool`) or margin account (at `link_phoenix`).

### `init_pool()` — upgrade authority only

Creates the pool for one USDC mint, its USDC vault and its PhUSD transit account (both owned by the
pool PDA). The signer must be the program's upgrade authority and becomes `pool.admin`. A program
deployed `--final` (no upgrade authority) can never create a pool. The pool starts **guarded**
(`guarded = true`, allowlist required), with `deposits_paused = borrowing_paused = false` and no
risk parameters (`risk_params_version = 0`). Since the lender pool it also writes the launch lending
parameters (`max_total_lent` 200 USDC, both debt caps 0, curve 2% + 10% to a kink at 80% + 60%
above it, reserve factor 10%: "Lender pool" below), empty books (`borrow_index = 10^18`,
`last_accrual_ts` = the Clock's `unix_timestamp`) and no pending admin. Accounts and arguments
unchanged. Discriminator `74e9c7cc739fab24`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | w | s | payer; must equal the ProgramData's upgrade authority |
| 1 | `program` | | | the Vigil program id |
| 2 | `program_data` | | | Vigil's ProgramData PDA (see above); must be the one the program account names |
| 3 | `usdc_mint` | | | SPL mint |
| 4 | `phusd_mint` | | | Phoenix collateral mint |
| 5 | `pool` | w | | PDA `["pool", usdc_mint]`, created |
| 6 | `usdc_vault` | w | | PDA `["pool_usdc", pool]`, created |
| 7 | `phusd_transit` | w | | PDA `["pool_phusd", pool]`, created |
| 8 | `phoenix_global_vault` | | | token account of `phusd_mint`; must be PDA `["vault", phusd_mint]` under Phoenix |
| 9 | `perp_asset_map` | | | owned by Phoenix; recorded |
| 10 | `withdraw_queue` | | | owned by Phoenix; recorded |
| 11 | `token_program` | | | SPL Token |
| 12 | `system_program` | | | System |

Errors: 6024 `NotUpgradeAuthority`, 6025 `ProgramDataMismatch`, 6005 `GlobalVaultMismatch`, 6003
`PoolAccountMismatch`; Anchor 2014 `ConstraintTokenMint`; the account-already-in-use error if the pool
exists. Event: `PoolInitialized`.

### `open_margin_account()` — any allowlisted wallet (any wallet when the pool is not guarded), once per pool

Creates the caller's margin account (layout version 5: eight empty collateral positions,
`debt_shares = 0`, no carry floor) and the trade authority's PhUSD token account. While `pool.guarded`, the owner's `Allowed` account must
exist (6034 `NotAllowlisted` otherwise). Discriminator `fb3636e9b47dcb6b`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | w | s | payer |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` (the IDL writes the seed as `pool.usdc_mint`: pass the address) |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]`, created |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4 | `hedge_authority` | | | PDA `["hedge", pool, owner]` |
| 5 | `phusd_mint` | | | must equal `pool.phusd_mint` |
| 6 | `trade_phusd` | w | | PDA `["trade_phusd", margin_account]`, created, authority = trade authority |
| 7 | `token_program` | | | SPL Token |
| 8 | `system_program` | | | System |
| 9 | `allowed` | | | PDA `["allowed", pool, owner]`; may not exist; read only while `pool.guarded` (appended 2026-12-02: accounts 0 to 8 kept their positions) |

Errors: 6003, 6034. Event: `MarginAccountOpened`.

Between this and `link_phoenix`, both Phoenix trader accounts must exist: `RegisterTrader` for each
authority PDA (permissionless; the PDA does not sign), then activation by Phoenix's onboarding on
mainnet. Neither is a Vigil instruction.

### `link_phoenix()` — the margin account's owner, once

Verifies both Phoenix trader accounts (owner Phoenix, address = trader PDA of the authority,
authority field, key field, cross account, capabilities `0x3c`, `max_positions` 32 to 128,
`DisablePositionAuthoritySwap` set, hedge not delegated, trade not delegated to a stranger), then
makes the owner position authority of the trading account. One-shot. Discriminator `725f70de589026a6`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | | s | must equal `margin_account.owner` |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]` |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4 | `hedge_authority` | | | PDA `["hedge", pool, owner]` |
| 5 | `trade_trader` | w | | Phoenix PDA `["trader", trade_authority, [0, 0]]` |
| 6 | `hedge_trader` | | | Phoenix PDA `["trader", hedge_authority, [0, 0]]` |
| 7 | `phoenix_program` | | | fixed |
| 8 | `phoenix_log_authority` | | | fixed |
| 9 | `phoenix_global_config` | | | fixed |

Errors: 6004, 6006, 6008 to 6019; Anchor 2006 `ConstraintSeeds` if signed by someone else. Event:
`PhoenixLinked`.

### `revoke_delegate()` — removed with the recovery slice

See "Scaffolding status" and "Recovery".

## Collateral side (2026-12-02): registry, calendar, escrow, allowlist

The asset registry, the escrow, the exit clock (alone) and the guarded launch's allowlist. No price is
read and no health is computed here; the seams for the next slice are listed at the end.

### Units and encodings

| Quantity | Encoding |
|---|---|
| Token amounts (`amount`, `cap_raw`, positions) | raw token units: no decimals, no ScaledUiAmount multiplier |
| Weights | basis points, `u16`, 0 to 10,000 |
| USD values and size thresholds | micro-USD (`u64`, 1 = 10^-6 USD, the unit of a USDC atom) |
| Dates of the calendar | day numbers, `u32`: days since 1970-01-01 of the **ET calendar day** (`Math.floor(Date.UTC(y, m - 1, d) / 86_400_000)`) |
| Time windows | `TimeWindow { start: i64, end: i64 }`, unix seconds, `[start, end)` |
| Effective multiplier | `floor(m * 10^12)` as `u64` (rounded toward zero: never overvalues); stored in `Asset.last_multiplier` and `corporate_action_multiplier` since the valuation slice |
| Prices (valuation) | micro-USD per share (`u64`), from Phoenix ticks: `ticks * tick_size * 10^base_lot_decimals`, floored when the decimals are negative |

### Pool fields added

`guarded: bool`, `deposits_paused: bool`, `borrowing_paused: bool`, `risk_params_version: u32`,
`risk_params_hash: [u8; 32]`, appended after `phusd_transit_bump`. `borrowing_paused` is stored now
and enforced by the borrowing slice. There is no switch that pauses withdrawals. Since the lender
pool, `deposits_paused` also blocks `lend` (6077) and `borrowing_paused` is checked by
`Pool::add_debt` (6083); neither ever blocks `redeem` or a repayment.

### Accounts

| Account | Discriminator | Size (bytes, with discriminator) | Content |
|---|---|---|---|
| `Pool` | `f19a6d0411b16dbc` | 472 (322 before the lender pool, 468 before the health slice, 470 before the recovery slice) | as above, then (lender pool, appended) `pending_admin: pubkey, lending: LendingParams, ledger: Ledger` |
| `MarginAccount` | `85dcadd5b3d32bee` | 543 (version 5); 542 (version 4); 526 (version 3); 510 (version 2); 189 (version 1) | the first layout's fields, then `layout_version: u8` (5), `positions: [CollateralPosition { mint, amount }; 8]` (empty slot: default mint, 0), then (version 3) `debt_shares: u128`, then (version 4) `hedge_floor_bps: [u16; 8]` (the carry floor of `positions[i]`), then (version 5) `recovery: RecoveryState` (Borsh enum, one byte: 0 `Active`, 1 `Sweeping`, 2 `Swept`) |
| `Asset` | `eab4f1fc8be0a008` | 534 for a new listing (508 before the hedging slice, 478 before the valuation slice) | `pool, mint, token_program, decimals, class, issuer_id: u16, valuation, perp, status, cap_raw, total_escrowed_raw, params_version: u32, weights, event_windows: [TimeWindow; 8], event_window_count: u8, corporate_action: TimeWindow, bump`, then (valuation, appended) `last_multiplier: u64, corporate_action_until: i64, corporate_action_multiplier: u64, deviation_limit_bps: u16, band_margin_bps: u16, corporate_action_threshold_bps: u16`, then (hedging, appended) `hedge: HedgeParams` (26 bytes). Borsh data, not fixed offsets: `valuation` is an enum written at its variant's size (`PhoenixIndex` 5 bytes, `RateTimesIndex` 37), so a `PhoenixIndex` asset's data is 32 bytes shorter than the account and ends in zeros. An asset listed before the hedging slice (508 bytes) therefore still loads, with `hedge` all zero (not hedgeable), and `set_weight_table` writes `hedge` into the same 508 bytes (502 used): no reallocation (`tests/hedge.rs`) |
| `Calendar` | `9df0ba39d593972e` | 311 | `pool, first_day, last_day, closure_count, early_close_count, closures: [u32; 48], early_closes: [u32; 16], revision: u32, bump` |
| `Allowed` | `de9ed0cca806d147` | 73 | `pool, owner, bump` |

Types (Borsh, in the IDL): `AssetClass` = `Stock` 0, `Etf` 1, `LeveragedEtf` 2, `StakedSol` 3,
`Gold` 4, `TBill` 5. `ValuationKind` = `PhoenixIndex { perp_asset_index: u32 }` 0,
`RateTimesIndex { perp_asset_index: u32, rate_account: pubkey }` 1 (laid out, refused at listing
with 6066 until the valuation slice reads `rate_account`). `PerpLink { perp_asset_index: u32,
orderbook, spline_collection }`: recorded, not verified against Phoenix yet. `AssetStatus {
deposits_paused, borrowing_frozen, delisted }` (delisted = withdraw only). `WeightTable {
size_thresholds_usd: [u64; 2], rows: [WeightRow; 5] }`, rows in the order `OPEN`, `EXTENDED`,
`NIGHT`, `WEEKEND`, `EVENT`; `WeightRow { tiers: [WeightPair; 3], hedged: WeightPair }`;
`WeightPair { initial: u16, maintenance: u16 }`. `HedgeParams { margin_bps: [WeightPair; 5],
max_slippage_bps: u16, rebalance_fee_bps: u16, liq_bonus_bps: u16 }` (hedging slice; rows in the
weight table's order; see "Hedging"). **Size tiers are brackets** (valuation slice, spec
4.4 decision of 2 Dec): the slice of a position's unhedged value below `size_thresholds_usd[0]` takes
tier 0's weight, the slice between the thresholds tier 1's, the rest tier 2's; credit =
`floor((w0·s0 + w1·s1 + w2·s2) / 10_000)` micro-USD. (Until the valuation slice the tier of the whole
value applied to the whole value.)

### `set_pool_switches(guarded: bool, deposits_paused: bool, borrowing_paused: bool)` — pool admin

Discriminator `7d0f5a75f9958b34`. Accounts: 0 `admin` (s, must equal `pool.admin`), 1 `pool` (w).
Errors: 6002. Event: `PoolSwitchesSet`.

### `allow_owner(owner: pubkey)` — pool admin

Creates `["allowed", pool, owner]` (the admin pays the rent). Discriminator `8bf5f533d20e90fb`.
Accounts: 0 `admin` (w, s), 1 `pool`, 2 `allowed` (w, PDA `["allowed", pool, owner]`, created),
3 `system_program`. Errors: 6002; the system program's account-already-in-use error if allowed
already. Event: `OwnerAllowed`.

### `revoke_owner()` — pool admin

Closes the owner's `Allowed` account (rent to the admin). Blocks new deposits (and, once it exists,
new borrowing) while the pool is guarded; never withdrawals or repayments. Discriminator
`c899c140590d1a30`. Accounts: 0 `admin` (w, s), 1 `pool`, 2 `allowed` (w, PDA
`["allowed", pool, allowed.owner]`). Errors: 6002, 6003. Event: `OwnerRevoked`.

### `list_asset(params: ListAssetParams)` — pool admin

`ListAssetParams { class: AssetClass, issuer_id: u16, valuation: ValuationKind, perp: PerpLink,
cap_raw: u64 }`. Creates the asset of `mint`. The token program is the mint account's owner, which
must be SPL Token or Token-2022 (6035); the mint must parse (initialized; exactly 82 bytes for SPL
Token; 82 bytes or account type 1 with TLV extensions for Token-2022) (6037); a set transfer-hook
program is refused (6038); `RateTimesIndex` is refused (6066). Decimals are read from the mint.
Status starts all false, weights all zero with `params_version = 0` (weight 0: no credit until a
table is written), no windows. Since the valuation slice it also records `last_multiplier` = the
mint's effective multiplier at the Clock's `unix_timestamp` (6068 if it is not a positive finite
number) and the default guards: `deviation_limit_bps = 100`, `band_margin_bps = 50`,
`corporate_action_threshold_bps = 100`; `corporate_action_until = corporate_action_multiplier = 0`.
Discriminator `0b19fecd3dfc170f`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | w | s | payer; must equal `pool.admin` |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `mint` | | | owned by SPL Token or Token-2022 |
| 3 | `asset` | w | | PDA `["asset", pool, mint]`, created |
| 4 | `system_program` | | | System |

Errors: 6002, 6035, 6037, 6038, 6066, 6068. Event: `AssetListed`.

### Admin writes to an asset — pool admin

Five instructions share one account list (`set_valuation_guards`, below in "Valuation", is the fifth): 0 `admin` (s, must equal `pool.admin`), 1 `pool` (w, PDA
`["pool", usdc_mint]`), 2 `asset` (w, PDA `["asset", pool, asset.mint]`, `asset.pool` = pool).

| Instruction | Discriminator | Arguments | Rule | Errors | Event |
|---|---|---|---|---|---|
| `set_asset_config` | `6ec6ab6f3cea08c5` | `status: AssetStatus, cap_raw: u64` | overwrites both; a cap below the escrowed total blocks deposits only | 6002, 6003 | `AssetConfigSet` |
| `set_weight_table` | `dfc9e8efd368d45b` | `table: WeightTable, risk_params_version: u32, risk_params_hash: [u8; 32], hedge: HedgeParams` (the last argument appended with the hedging slice) | invariants below, then the hedge parameters' bounds (6094, see "Hedging"); version ≥ 1 and ≥ `pool.risk_params_version`; a higher version replaces the pool's version and hash (`RiskParamsUpdated`), the same version requires the same hash; `asset.params_version` = version; `asset.hedge` = `hedge` | 6002, 6003, 6050 to 6056, 6094 | `WeightTableSet` (+ `RiskParamsUpdated`) |
| `set_event_windows` | `78be8c625819e011` | `windows: Vec<TimeWindow>` | replaces the list: at most 8, each `start < end`, starts strictly increasing | 6002, 6003, 6057, 6058, 6059 | `EventWindowsSet` |
| `set_corporate_action_window` | `6a0713c65a3d3189` | `window: TimeWindow` | `start < end`, or `{0, 0}` to clear | 6002, 6003, 6057 | `CorporateActionWindowSet` |

Weight-table invariants, checked on write (`registry::validate_weight_table`, in this order per
row): every weight ≤ 10,000 (6051); `initial ≤ maintenance` in every cell, hedged cells included
(6052); weights do not increase from tier 0 to tier 2, for either level (6053); `hedged ≥` the tier 0
(hence every tier) unhedged weight of the same row and level (6054). Before the rows:
`0 < size_thresholds_usd[0] < size_thresholds_usd[1]` (6050).

### `prune_event_windows()` — anyone

Removes the asset's event windows whose `end ≤ now` (Clock sysvar), keeping the order. Never fails
for having nothing to remove. Discriminator `087c13b40068db96`. Accounts: 0 `asset` (w, PDA
`["asset", asset.pool, asset.mint]`). Event: `EventWindowsPruned`.

### Calendar — pool admin

NYSE full closures and 13:00 ET early closes. Every weekday in `[first_day, last_day]` that is not
listed is a trading day; Saturdays and Sundays are closed whatever the coverage. Validation
(`registry::validate_calendar`): `first_day ≤ last_day` (6060); each list strictly increasing
(6061), weekdays only (6062), inside the coverage (6063), at most 48 closures and 16 early closes
(6065); no date in both lists (6064).

| Instruction | Discriminator | Accounts | Arguments | Rule |
|---|---|---|---|---|
| `init_calendar` | `b2965aa39a48de66` | 0 `admin` (w, s), 1 `pool`, 2 `calendar` (w, PDA `["calendar", pool]`, created), 3 `system_program` | `first_day: u32, last_day: u32, closures: Vec<u32>, early_closes: Vec<u32>` | creates, then as `replace_calendar` |
| `replace_calendar` | `5009f593d2998e84` | 0 `admin` (s), 1 `pool`, 2 `calendar` (w) | same | overwrites coverage and both lists |
| `append_calendar` | `09e44a8656b17612` | same as `replace_calendar` | `new_last_day: u32, closures: Vec<u32>, early_closes: Vec<u32>` | `new_last_day ≥ last_day` (6060); every new date after the old `last_day` (6063); merged lists validated as above |

Errors: 6002, 6003, 6060 to 6065. Event: `CalendarUpdated` (with `revision`, incremented on every
write). The tests load 2025-12-01 to 2027-12-31: 21 closures, 4 early closes.

### `deposit_collateral(amount: u64)` — the margin account's owner

`transfer_checked` of `amount` raw units from the owner's token account into the escrow, for SPL
Token and Token-2022 mints alike. The escrow is created on the first deposit at its PDA, sized by
the token program (`GetAccountDataSize`, so a Token-2022 mint's required account extensions are
included: 175 bytes for the xStocks fixtures, 165 for SPL Token), owned by the token program, token
authority = the margin account PDA. Lamports already sent to the escrow address do not block the
creation. The position records what reached the escrow (the escrow's balance difference). A
position in a new slot starts with no carry floor (`hedge_floor_bps[slot] = 0`, hedging slice).
Discriminator `9c838e7492f7a278`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | w | s | payer of the escrow's rent on first deposit |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]`, layout version 5 |
| 3 | `allowed` | | | PDA `["allowed", pool, owner]`; may not exist; read only while `pool.guarded` |
| 4 | `asset` | w | | PDA `["asset", pool, mint]`; may not exist (then 6030) |
| 5 | `mint` | | | the asset's mint |
| 6 | `source` | w | | the owner's token account of `mint` (checked by the token program) |
| 7 | `escrow` | w | | PDA `["escrow", margin_account, mint]`, created on first deposit |
| 8 | `token_program` | | | must equal `asset.token_program` |
| 9 | `system_program` | | | System |

Checks, in order: `amount > 0` (6000); pool deposits not paused (6033); allowlisted if guarded
(6034); margin layout version 5 (6047; a version 1, 2, 3 or 4 account fails earlier with Anchor 3003
`AccountDidNotDeserialize`: call `migrate_margin_account`); asset listed (6030), not delisted
(6032), deposits not paused (6031); `total_escrowed_raw + amount ≤ cap_raw` (6042); token program
(6036); mint owned by the asset's token program (6035), parses (6037), no transfer-hook program
(6038), not paused (6039); a free position slot, 8 mints at most (6043); escrow is the margin
account's token account of the mint (6041) and not frozen (6040). Token-program errors pass through
(e.g. insufficient funds). Event: `CollateralDeposited`.

### `withdraw_collateral(amount: u64)` — the margin account's owner

`transfer_checked` of `amount` raw units from the escrow back to a token account of the owner,
signed by the margin account PDA. Never blocked by the allowlist, the pool's switches or the
asset's status. **With no debt it always succeeds** (the health accounts are not read). **While
debt is owed** (health slice, replacing the interim rule): the asset must be outside every
corporate-action window, the admin's or the detected one (6091), and `C_init + E >= D` must hold
after the withdrawal (6089), `C_init` the borrowing measure ("Health", rule of 3 Dec). A position that reaches 0 frees its slot (its carry floor returns to
0); the escrow account stays open. Discriminator `7387a86a8bd68a96`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | | s | |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]` |
| 3 | `asset` | w | | PDA `["asset", pool, asset.mint]`; `asset.pool` = pool, `asset.mint` = mint |
| 4 | `mint` | | | the asset's mint |
| 5 | `destination` | w | | token account of `mint` under the asset's token program whose owner field is `owner` |
| 6 | `escrow` | w | | PDA `["escrow", margin_account, mint]` |
| 7 | `token_program` | | | must equal `asset.token_program` |
| 8 | `phoenix.perp_asset_map` | | | recorded (read with debt only) |
| 9 | `phoenix.phoenix_global_config` | | | fixed |
| 10 | `phoenix.phoenix_program` | | | fixed |
| 11 | `health.calendar` | | | the pool's calendar (read with debt only) |
| 12 | `health.hedge_trader` | | | recorded at link (read with debt only) |
| 13 | `health.hawkeye_program` | | | fixed |
| 14.. | pairs after the withdrawal, GTI list, ATB list | | | remaining accounts, read with debt only |

Checks, in order: `amount > 0` (6000); layout version 5 (6047); a position of the mint holding at
least `amount` (6044); destination (6046); escrow valid (6041), not frozen (6040); the transfer;
then, with debt, no sweep open or done (6104, recovery slice: with no debt the collateral leaves
whatever the recovery state), the corporate-action rule (6091) and the health check (6089, and every error of
"Health accounts"). Errors also 6003, 6030 (`asset.mint` ≠ `mint`), 6036, Anchor 2006 if signed by
another wallet. Event: `CollateralWithdrawn`.

### `migrate_margin_account()` — anyone

Reallocates a version 1 margin account (the first layout, 189 bytes), a version 2 one (collateral
side, 510 bytes, recognised by its length and its layout byte, 2), a version 3 one (lender pool,
526 bytes, layout byte 3) or a version 4 one (hedging slice, 542 bytes, layout byte 4) to version 5
(543 bytes, recovery slice): the payer tops up the rent, every existing byte is kept except the
layout byte (now 5), the added bytes are zero (version 1: empty positions; versions 1 and 2:
`debt_shares = 0`; versions 1 to 3: `hedge_floor_bps = 0`; all: `recovery = Active`).
Discriminator `707996058631057d`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `payer` | w | s | pays the added rent |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `owner` | | | any key: the margin account's owner |
| 3 | `margin_account` | w | | PDA `["margin", pool, owner]`; owned by Vigil, 189 bytes, or 510 bytes with layout byte 2, or 526 bytes with layout byte 3, or 542 bytes with layout byte 4, `MarginAccount` discriminator, pool and owner fields matching |

Errors: 6048 (already version 5), 6049 (anything else; its message still says "version 1": error
messages are left as they were). Event: `MarginAccountMigrated`.

### The exit clock and the credit function (pure functions)

`sessions::session_state(&calendar.view(), unix_ts)` → `{ session, next_boundary, next_session,
pre }` or `CalendarNotCovered`. Sessions (ET; US daylight-saving rule computed on chain: second
Sunday of March 07:00 UTC to first Sunday of November 06:00 UTC):

| Session | When |
|---|---|
| `OPEN` | 09:30 to the close (16:00, or 13:00 on an early-close day), trading days |
| `EXTENDED` | 04:00 to 09:30 on trading days; 16:00 to 20:00 after a regular close |
| `NIGHT` | 20:00 to 04:00 when the next calendar day is a trading day |
| `WEEKEND` | from 20:00 (13:00 after an early close) on the last trading day before one or more closed days to 20:00 on the eve of the next trading day: Friday 20:00 to Sunday 20:00, a holiday from 20:00 the evening before to 20:00 on the holiday |

`pre` is `next_boundary - ts <= 900`. A weekday outside `[first_day, last_day]` is never guessed.

`registry::credit_for_rows(table, rows, value_usd, level)` → micro-USD: the bracketed credit (above)
of each row in `rows`, minimum over the rows. `Asset::credit(&state, value_usd, level)` applies it
with the exit clock's rows (current session, next session while `pre`, `EVENT` while an event window
contains `state.ts`); `valuation::value_position` adds Phoenix's clock (below).
`registry::hedged_weight_for_rows` / `Asset::hedged_weight_bps` give `w_hedged` (one weight, no
tiers) over the same rows. The single-weight lookup `Asset::weight_bps` / `weight_for_rows` /
`size_tier` was removed in the valuation slice.

## Valuation (2026-12-02): Phoenix's price on chain, guards, two clocks, `view_collateral`

Phoenix's price read on chain, the two clocks and `CORPORATE_ACTION`. Rules in
`programs/vigil/src/valuation.rs`, decoder in `crates/phoenix-cpi/src/perp_asset_map.rs`; receipt
`docs/valuation.md`. No new PDA, no new seed.

### Price source

Phoenix's `PerpAssetMap` (mainnet `2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC`), the address
`init_pool` recorded in `pool.perp_asset_map`; it must be owned by Phoenix (6069 otherwise) and carry
the discriminant `8e3673df7cef6c26` (6069). The asset's entry is `perp.perp_asset_index` (entry at
byte `48 + 1584·i`, `i < slots_used`, a perp, not tombstoned: 6070 otherwise). **Identity**: the
entry's market account (byte +920, the perp's orderbook) must equal `asset.perp.orderbook`, the
index must equal the `PhoenixIndex` valuation's index (6071 otherwise). Phoenix's `asset_id` is not
used: it carries high bits on ten mainnet entries (GOLD `0x1_0014`, SNDK `0x2_0017`, …), though it
equals the index on every equity perp. List an asset with the orderbook of its perp
(`marketPubkey` of Phoenix's API, or the entry's bytes +920..+952).

### Rules (per position; all integer, every rounding down)

| Quantity | Rule |
|---|---|
| Fresh oracle write | spot price at entry +48+16·k (k < 5): non-zero, written at a slot ≤ now and at most 50 slots ago |
| Index | median of the fresh writes, lower middle for an even count; needs ≥ 3 fresh writes |
| External regime (`asset_flags` bit 2 clear) | `P_init = min(mark, index)`, `P_maint = index`; stale when < 3 fresh writes or mark 0 |
| Internal regime (bit 2 set) | `P_init = P_maint = min(mark, last_known_index)`; stale when `last_known_index = 0` or `now ≥ last_index_expiry` |
| Stale value | `P_init = P_maint =` the lowest non-zero of: mark, the five spot writes (any age), last known index; 0 if none |
| Deviation | `|mark − index|·10_000 > deviation_limit_bps · index`, with the fresh index, in either regime |
| Band saturated | internal and (`lki = 0` or mark 0 or `|mark − lki| + ceil(lki·band_margin_bps/10_000) ≥ radius`), `radius` = the smaller non-zero of the stored radius in ticks (+1480) and `floor(lki·band_bps/10_000)` (+1504) |
| Two clocks | agree when `internal == (session == WEEKEND)` and not (internal and the lki expired): the exit clock's rows; otherwise every session row (`OPEN`, `EXTENDED`, `NIGHT`, `WEEKEND`) joins the set, so the lowest applies; calendar not covering now: the same set (+ `EVENT` if active) |
| Multiplier | `valuation::assess_multiplier`: a change of the effective multiplier from `last_multiplier` strictly above `corporate_action_threshold_bps` (observed), or a `new_multiplier` with a future effective time that far from the one in force (pending), opens the window until 24 h after the change takes effect (the mint's timestamp when it is non-zero, past, within 24 h and the new multiplier is in force; else the instant the change is first seen); while `now < corporate_action_until` the value uses `min(effective, corporate_action_multiplier)`; a smaller change only updates `last_multiplier`. Every valuation applies it in memory to the stored fields; `refresh_asset` stores the result |
| Value | `floor(q · m · P / (10^12 · 10^d))` micro-USD (exact in u128; for a product above 2^128, m first, then P, both floored) at `P_init` (`value_init`) and `P_maint` (`value`) |
| Credit | `C = floor(min(V, H) · w_hedged / 10_000) + brackets(V − min(V, H))`, initial weights on `value_init`, maintenance weights on `value`; `H` = hedged notional, **0 in this slice** |

### Flags (u16, per position; the header ORs them)

| Bit | Name | Freezes borrowing | Meaning |
|---|---|---|---|
| 0 | `STALE` | yes | stale price (above); valued at the stale value |
| 1 | `DEVIATION` | yes | mark-to-index deviation above the asset's limit |
| 2 | `TWO_CLOCK_DISAGREEMENT` | yes | calendar and Phoenix's regime disagree, or the last known index expired while internal |
| 3 | `BAND_SATURATED` | no | internal and the mark at (or within the margin of) a band edge; the next slice withholds hedge relief on it |
| 4 | `EVENT_ACTIVE` | no | an event window contains now (`EVENT` row in the set) |
| 5 | `CORPORATE_ACTION` | yes | detected window active, or the admin `corporate_action` window contains now |
| 6 | `INTERNAL_REGIME` | no | `asset_flags` bit 2 |
| 7 | `REOPEN` | yes | `asset_flags` bit 1 (seconds after an internal period) |
| 8 | `CLOCK_UNAVAILABLE` | yes | the calendar does not cover now |
| 9 | `PRE` | no | within 15 minutes of a session boundary |
| 10 | `ASSET_FROZEN` | yes | `status.borrowing_frozen` or `status.delisted` |
| 11 | `POOL_PAUSED` | yes | header only: `pool.borrowing_paused` |
| 15 | `BORROWING_FROZEN` | — | set when any freezing bit is set |

### `set_valuation_guards(deviation_limit_bps: u16, band_margin_bps: u16, corporate_action_threshold_bps: u16)` — pool admin

Accounts as the other admin writes to an asset: 0 `admin` (s), 1 `pool` (w), 2 `asset` (w). Each
value at most 10,000 (6073). Discriminator `0ce7239b921c62c0`. Errors: 6002, 6003, 6073. Event:
`ValuationGuardsSet`.

### `refresh_asset()` — anyone

Applies the multiplier rule to the mint's current bytes and stores `last_multiplier`,
`corporate_action_until`, `corporate_action_multiplier` (a keeper runs it; valuation does not need
it to have run). Discriminator `1fcfef9d1ed14237`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `asset` | w | | PDA `["asset", asset.pool, asset.mint]`; `asset.mint` = `mint` (6030) |
| 1 | `mint` | | | owned by `asset.token_program` (6035) |

Errors: 6030, 6035, 6037, 6068. Event: `MultiplierRefreshed`.

### `view_collateral()` — anyone; read-only (no signer, no writable account; emits nothing)

Values every collateral position of a margin account and returns the result with
`set_return_data` (program id = Vigil). Meant to be simulated (front end, keeper). Discriminator
`7cbc94c92c3ab26d`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `pool` | | | PDA `["pool", usdc_mint]` |
| 1 | `margin_account` | | | PDA `["margin", pool, margin_account.owner]`, `margin_account.pool` = pool, layout version 5 (6047) |
| 2 | `calendar` | | | PDA `["calendar", pool]` |
| 3 | `perp_asset_map` | | | `pool.perp_asset_map`, owned by Phoenix (6069) |
| 4.. | `asset_k`, `mint_k` | | | remaining accounts: one pair per position whose mint is not the default key, in slot order (k = 0, 1, …); `asset_k` owned by Vigil with `pool` = pool and `mint` = the position's mint (6030); `mint_k` = `asset_k.mint` (6072), owned by its token program (6035). Exactly one pair per position (6072) |

Errors: 6030, 6035, 6037, 6047, 6068, 6069, 6070, 6071, 6072, 6001 (overflow), Anchor 2006 on a
wrong PDA.

**Return data**, little-endian, length `56 + 104 · count`:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | layout version = 1 |
| 1 | 1 | `count`: positions that follow |
| 2 | 2 | flags: OR of the positions' flags, plus `POOL_PAUSED` and `BORROWING_FROZEN` when `pool.borrowing_paused` |
| 4 | 1 | session now: 0 `OPEN`, 1 `EXTENDED`, 2 `NIGHT`, 3 `WEEKEND`, 255 none (calendar not covering now) |
| 5 | 1 | next session (same codes) |
| 6 | 2 | reserved, 0 |
| 8 | 8 | Clock `unix_timestamp` (i64) |
| 16 | 8 | Clock `slot` |
| 24 | 8 | Σ `value` (micro-USD) |
| 32 | 8 | Σ `value_init` |
| 40 | 8 | Σ `credit_init` |
| 48 | 8 | Σ `credit_maint` |
| 56 + 104·k | 32 | position k: mint |
| +32 | 8 | raw amount escrowed |
| +40 | 8 | multiplier used, `floor(m · 10^12)` |
| +48 | 8 | `P_init`, micro-USD per share |
| +56 | 8 | `P_maint`, micro-USD per share |
| +64 | 8 | `value_init` (at `P_init`), micro-USD |
| +72 | 8 | `value` (at `P_maint`), micro-USD |
| +80 | 8 | `credit_init` |
| +88 | 8 | `credit_maint` |
| +96 | 2 | flags (table above) |
| +98 | 6 | reserved, 0 |

**Seams for the next slice.** `valuation::value_position(asset, mint_bytes, token_2022, entry,
clock, amount, hedged_usd)` is the pure function the health engine calls (hedged notional from the
hedge account); `BAND_SATURATED` withholds hedge relief; `BORROWING_FROZEN` and its reasons gate
borrowing and (for `CORPORATE_ACTION`) collateral withdrawal; the interim withdrawal rule of
"Scaffolding status" is still in force.

## Lender pool (2026-12-02): lend, redeem, accrue, reserve, caps, admin transfer, debt shares

The lender pool and its invariants. Rules in `programs/vigil/src/lending.rs` (plain
functions, unit and property tests in `lending/tests.rs`), instructions in
`instructions/lender.rs` and `instructions/pool_admin.rs`; receipt `docs/pool.md`. One new PDA:
the lender position `["lender", pool, owner]` (frozen from now on).

### Units and the books

All amounts are USDC atoms (micro-USDC, `u64` on the wire). `WAD` = 10^18.

| Field (`pool.ledger`, type `Ledger`) | Type | Meaning |
|---|---|---|
| `cash` | u64 | USDC the books hold in the pool's USDC account: lent in − redeemed − borrowed + repaid. A direct transfer to the account (a donation) is **not** counted; `withdraw_from_trade` passes through the account without touching it |
| `total_shares` | u128 | lender shares outstanding = Σ `LenderPosition.shares` |
| `total_debt_shares` | u128 | debt shares outstanding = Σ `MarginAccount.debt_shares` |
| `borrow_index` | u128 | × `WAD`; `WAD` at `init_pool`; only grows |
| `reserve_scaled` | u128 | insurance reserve, atoms × `WAD` |
| `last_accrual_ts` | i64 | Clock `unix_timestamp` of the last accrual |

| Quantity | Formula |
|---|---|
| debt (exact, atoms × `WAD`) | `total_debt_shares · borrow_index` |
| one account's debt | `ceil(debt_shares · borrow_index / WAD)` atoms |
| lenders' assets `A` (atoms × `WAD`) | `cash · WAD + debt − reserve_scaled` (never negative: proven and property-tested) |
| share value | `(A / WAD + 1) / (total_shares + 1000)` atoms per share: 1,000 virtual shares, 1 virtual atom |
| utilisation `U` | `debt / (cash · WAD + debt)`, × `WAD`, rounded up; 0 when both are 0; always in [0, 1] |
| borrow rate (bps per year × `WAD`) | `base + below · min(U, k) / k + above · max(U − k, 0) / (1 − k)`, `k` = kink, rounded up |
| accrual over `dt` seconds | `index += ceil(index · rate · dt / (10,000 · 31,536,000 · WAD))`; `reserve_scaled += floor(total_debt_shares · Δindex · reserve_factor / 10,000)` |

`accrue` runs at the start of `lend`, `redeem`, `set_lending_params` and of every debt function.
Nothing changes when the Clock's timestamp is not after `last_accrual_ts` (twice in one second, or
a clock going back). Interest compounds at each accrual (simple interest between two).

### Rounding: every rounding favours the pool

| Where | Rule |
|---|---|
| `lend` | shares minted = `floor(amount · (S + 1000) / (ceil(A) + 1))` |
| `redeem` | USDC paid = `floor(shares · (floor(A) + 1) / (S + 1000))` |
| new debt (`add_debt`) | debt shares issued = `ceil(amount · WAD / index)` |
| repayment (`reduce_debt`) | paying at least `ceil(debt)` applies exactly `ceil(debt)` and clears every share; paying less burns `floor(amount · WAD / index)` shares (the debt forgiven rounds down) |
| an account's debt | rounded up |
| accrual | utilisation, rate and index growth rounded up; the reserve's share rounded down (the remainder stays with the lenders) |

First-deposit inflation attack: (1) donations do not move the share price, since the books ignore
them; (2) the 1,000 virtual shares against 1 virtual atom bound what rounding can take from a
depositor to one share's worth, and raising that worth through interest costs the attacker 1,000
times what the victim can lose. A `lend` that would mint 0 shares, or a `redeem` that would pay 0,
is refused (6079) rather than taking the funds.

### Parameters (`pool.lending`, type `LendingParams`) and bounds

`LendingParams { curve: RateCurve { base_rate_bps: u16, slope_below_bps: u16,
kink_utilisation_bps: u16, slope_above_bps: u16 }, reserve_factor_bps: u16, max_total_lent: u64,
max_total_debt: u64, max_debt_per_account: u64, max_utilisation_bps: u16, sweep_slippage_bps:
u16 }` (`max_utilisation_bps` appended with the health slice: `Pool` grew from 468 to 470 bytes;
`sweep_slippage_bps` with the recovery slice: 472 bytes).

| Bound (checked by `set_lending_params`) | Error |
|---|---|
| `1 ≤ kink_utilisation_bps ≤ 9,999` | 6074 |
| `base + slope_below + slope_above ≤ 10,000` bps per year (the rate at 100% utilisation) | 6074 |
| `reserve_factor_bps ≤ 10,000` | 6075 |
| each cap ≤ 10,000,000 USDC (`CAP_LIMIT` = 10^13 atoms) | 6076 |
| `max_utilisation_bps ≤ 10,000` | 6087 |
| `sweep_slippage_bps ≤ 2,000` (`MAX_HEDGE_SLIPPAGE_BPS`) | 6102 |

Launch values (`init_pool`): base 200, below 1,000, kink 8,000, above 6,000 (2% at 0, 12% at the
kink, 72% at 100%), reserve factor 1,000, `max_total_lent` 200 USDC, `max_total_debt` 0,
`max_debt_per_account` 0 (no borrowing until the admin sets them), `max_utilisation_bps` 5,000,
`sweep_slippage_bps` 100 (the limit of `sweep`'s closing orders, see "Recovery").

**Borrowing ceiling.** `borrow` is refused (6088) when the pool's utilisation after it,
`debt / (cash + debt)` rounded up, exceeds `max_utilisation_bps`. The hedge is not bound by it
(`rebalance_hedge`'s margin and fee).

**Caps.** `lend` is refused (6078) when `ceil(A) + amount > max_total_lent`; new debt is refused when
the account's debt after it (rounded up) exceeds `max_debt_per_account` (6084) or the pool's exceeds
`max_total_debt` (6085). A cap may be set below the current level: it then blocks new lending or
borrowing and never blocks `redeem` or a repayment. Interest can take a level above its cap.

### `lend(amount: u64)` and `redeem(shares: u128)` — the lender

One account list for both. `lend` moves `amount` USDC atoms from `lender_usdc` (signed by the
lender) into the pool's USDC account and credits the shares; the first `lend` creates the position
(the lender pays its rent; lamports already sent to its address do not block it). `redeem` burns
`shares` and pays out of the pool's USDC account (signed by the pool PDA) into `lender_usdc`.
Discriminators `59224ba87a2fb92d` (`lend`), `b80c569546c461e1` (`redeem`).

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `lender` | w | s | pays the position's rent on the first `lend` |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `lender_position` | w | | PDA `["lender", pool, lender]`; created by the first `lend` |
| 3 | `allowed` | | | PDA `["allowed", pool, lender]`; may not exist; read by `lend` only while `pool.guarded` |
| 4 | `usdc_mint` | | | recorded (`pool.usdc_mint`) |
| 5 | `usdc_vault` | w | | recorded (`["pool_usdc", pool]`) |
| 6 | `lender_usdc` | w | | a USDC token account: the source of `lend` (the lender must be its owner or delegate), the destination of `redeem` (any USDC account); the token program checks the mint |
| 7 | `token_program` | | | SPL Token |
| 8 | `system_program` | | | System |

`lend` checks, in order: not `deposits_paused` (6077); allowlisted while guarded (6034); the position
(6082 if the address holds something else); `amount > 0` (6000); accrue; the cap (6078); at least one
share (6079); then the token transfer (token-program errors pass through). Event `Lent`.

`redeem` checks, in order: the position exists and is the lender's (6082); `shares > 0` (6000);
`shares ≤` the position (6080); accrue; at least one atom paid (6079); the payment
`≤ min(ledger.cash, balance of the pool's USDC account)` (6081, after a log line
`Vigil: N USDC atoms available for redemption now`). Never blocked by the allowlist, a pause or a cap.
Partial redemption: pass fewer shares. Event `Redeemed`.

`LenderPosition` (absent from the IDL: no account context takes it as `Account<LenderPosition>`):
discriminator `a562f4ccd19e5813` (`sha256("account:LenderPosition")[..8]`, pinned by
`tests/pool.rs`), 89 bytes: `pool: pubkey, owner: pubkey, shares: u128, bump: u8`. It stays open at
0 shares after a full redemption.

### `accrue()` — anyone; `accept_admin()` — the proposed admin

One account list: 0 `caller` (s; any signer for `accrue`), 1 `pool` (w, PDA `["pool", usdc_mint]`).

| Instruction | Discriminator | Rule | Errors | Event |
|---|---|---|---|---|
| `accrue` | `174c8095e5f748e4` | brings the books to the Clock's timestamp | 6001, 6074 | `PoolAccrued` (the whole `Ledger` after the accrual) |
| `accept_admin` | `702a2d5a74b50daa` | `caller` must equal `pool.pending_admin` (not the default key); becomes `pool.admin`, the proposal is cleared | 6086 | `AdminTransferred` |

### `propose_admin(new_admin: pubkey)` and `set_lending_params(params: LendingParams)` — pool admin

The account list of `set_pool_switches`: 0 `admin` (s, must equal `pool.admin`), 1 `pool` (w).

| Instruction | Discriminator | Rule | Errors | Event |
|---|---|---|---|---|
| `propose_admin` | `79d6c7d4572775ea` | sets `pool.pending_admin`; a new call replaces the proposal; the default key cancels it. `pool.admin` (the upgrade authority until then) stays admin until `accept_admin` | 6002 | `AdminProposed` |
| `set_lending_params` | `5bb6883766445654` | bounds above, then accrue at the old parameters, then write | 6002, 6074, 6075, 6076 | `LendingParamsSet` (old and new) |

### Debt in the margin account and the seams of the borrowing slice

`MarginAccount.debt_shares: u128` (layout version 3 and later). Debt is issued by `borrow` and
`rebalance_hedge` (margin and fee) and reduced by `repay` and `rebalance_hedge` (margin returned),
through these functions on `Pool`
(all in `crate::lending`; each accrues first; errors are `VigilError`, converted by `?`):

| Function | Returns | Rule |
|---|---|---|
| `Pool::add_debt(&mut self, &mut MarginAccount, amount: u64, now: i64)` | debt shares issued (u128) | refused while `borrowing_paused` (6083), with `amount = 0` (6000), without the cash (`amount > ledger.cash`, 6081), above either debt cap (6084, 6085); books `cash −= amount`. The caller moves the USDC |
| `Pool::reduce_debt(&mut self, &mut MarginAccount, amount: u64, now: i64)` | atoms applied (u64, ≤ `amount`) | never refused for paying too much (capped at the debt rounded up), for a pause or a cap; 0 for `amount = 0` or no debt; books `cash += applied`. The caller must pass what actually reached the pool (Phoenix's withdrawal fee is the borrower's, spec 4.2) |
| `Pool::debt_of(&self, &MarginAccount, now: i64)` | debt in atoms, rounded up (u128) | accrues on a copy: writes nothing |
| `Pool::debt_headroom(&self, &MarginAccount, now: i64)` | new debt `add_debt` accepts, atoms, from below (u64) | 0 while paused; else the least of the cash and the two caps' room, less `ceil(index) + 1` atoms of share rounding; writes nothing (hedging slice) |
| `Pool::write_off_debt(&mut self, &mut MarginAccount, now: i64)` | `Loss { debt_scaled, absorbed_scaled, socialised_scaled }` | for the liquidation slice, after it has applied what it recovered with `reduce_debt`: removes every share of the account; the reserve absorbs first; the rest lowers the lenders' assets (the share price). No instruction exposes it yet |
| `lending::lend`, `redeem`, `accrue`, `share_value`, `borrow_rate`, `mul_div` | | the same rules on a bare `Ledger` |

## Health and borrowing (2026-12-02): `borrow`, `repay`, `withdraw_from_trade`, `view_health`

### Health (code `programs/vigil/src/health.rs`)

**Rule of 3 Dec: three measures.** A hedge the program placed to protect an account gives that
account no new borrowing power.

| Measure | Definition | Judges |
|---|---|---|
| maintenance `C_maint` | full hedge relief, every position | `healthy`; `rebalance_hedge`'s trigger, `sweep`, `liquidate` (unhealthy) |
| restoring (`credit_init_all`) | initial weights, full hedge relief, frozen collateral counted | `rebalance_hedge`'s target and shrink, its unreliable-price shrink check (6100), the liquidation cap |
| borrowing `C_init` | initial weights, frozen collateral 0, and per position the hedged notional earning the hedged weight capped at the owner's floor: `min(H_init, floor(V_init · hedge_floor_bps / 10,000))`; the rest of the hedge earns nothing | every action by which the owner adds risk: `borrow`, `withdraw_from_trade`, `withdraw_collateral` with debt, `restore_delegate`; `view_health`'s `C_init`, initial excess and status bit 0 |

The cap rounds down (against the borrower), so the up to one lot by which a floor's hedge exceeds
the floor (`ceil` in the floor's lots) earns no borrowing relief either. The borrowing measure never
exceeds the restoring one, equals it when no position is hedged beyond its floor and none is
frozen, and is non-decreasing in the floor. Lowering a floor is always allowed: if debt was drawn
against the floor's relief, the account is then below its borrowing measure, which blocks the four
risk-adding actions and nothing else; the hedge stays as long as the restoring measure needs it.
Below, `C_init` is the borrowing measure.

```
C_init  = Σ credit_init  of each position, the hedge relief capped at the owner's floor; 0 for a
          position whose BORROWING_FROZEN flag is set, and for every position while
          pool.borrowing_paused
C_maint = Σ credit_maint of each position (frozen or not)
D       = the account's debt after accrual, rounded up (Pool::debt_of)
E       = effective_collateral of Hawkeye ViewMargin on the HEDGE account (signed; negative counts
          as negative); 0 when the account is not linked
healthy    ⇔ C_maint + E ≥ D          initial ok ⇔ C_init + E ≥ D
```

Each position's credit is valuation's (`view_collateral`'s rules) with the hedged notional `H` of
that position: the short (negative base lots) of the hedge account on the asset's linked perp,
`|base lots| · ticks · tick_size` micro-USD, at `P_init` for the initial credit and at `P_maint` for
maintenance. A long gives no relief; the trading account is never read. Two positions on the same
perp: the whole short goes to the first in slot order. While the asset's band is saturated
(`BAND_SATURATED`), the initial credit gets no hedge relief (`HEDGE_WITHHELD`); maintenance keeps it.
Units micro-USD; credits round down, `D` rounds up, comparisons in i128.

**Health accounts.** Checked by every instruction that evaluates health: the margin layout (6047);
`calendar` is a `Calendar` (Anchor 3002 otherwise) owned by Vigil whose `pool` is this pool (6003);
the perp asset map is the pool's and Phoenix's (6069); one `(asset, mint)` pair per non-empty
position in slot order (6072; an asset of another pool or mint 6030; a mint owned by another program
6035); each asset's perp link (6070, 6071); once linked, `hedge_trader` is the one recorded at link
(6004) and Phoenix's (6008, 6010), the GTI and ATB lists (6026 to 6029), and Hawkeye's answer comes
from Hawkeye with the 112-byte `ViewMargin` layout, magic and version 1 (6090 otherwise).

### The cash path (`cash.*`, shared by `borrow`, `repay`, `withdraw_from_trade`, `rebalance_hedge`)

| # in `cash` | Account | w | Rule |
|---|---|---|---|
| 0 | `usdc_mint` | | recorded (`pool.usdc_mint`) |
| 1 | `phusd_mint` | w | recorded |
| 2 | `usdc_vault` | w | recorded (`["pool_usdc", pool]`) |
| 3 | `phusd_transit` | w | recorded (`["pool_phusd", pool]`) |
| 4 | `trade_phusd` | w | recorded in the margin account |
| 5 | `trade_trader` | w | recorded at link |
| 6 | `ember_program` | | fixed |
| 7 | `ember_state` | | fixed |
| 8 | `ember_vault` | w | fixed |
| 9 | `phoenix_program` | | fixed |
| 10 | `phoenix_log_authority` | | fixed |
| 11 | `phoenix_global_config` | w | fixed |
| 12 | `phoenix_global_vault` | w | recorded |
| 13 | `perp_asset_map` | w | recorded (Phoenix's withdraw takes it writable) |
| 14 | `withdraw_queue` | w | recorded |
| 15 | `token_program` | | SPL Token |

Checked by Vigil: the margin account is linked (6007), each recorded address (6003 for the pool's,
6004 for the margin account's). In: Ember deposit signed by the pool PDA, SPL transfer to the
authority's PhUSD account, Phoenix `DepositFunds` signed by the authority. Out: Phoenix
`WithdrawFunds` signed by the authority, SPL transfer to the transit, Ember withdraw into the
pool's USDC account; the result is the USDC that reached the pool, never the amount asked; 0 (a
queued withdrawal) is refused (6021). The transit accounts must end where they started (6022);
Ember must convert 1:1 (6020). The authority is the trade authority with `trade_phusd` and the
trading account (`borrow`, `repay`, `withdraw_from_trade`), or the hedge authority with
`hedge_phusd` and the hedge account (`rebalance_hedge`; `trade_phusd` and `trade_trader` are then
checked but unused).

### `borrow(amount: u64)`, `repay(amount: u64, source: RepaySource)`, `withdraw_from_trade(amount: u64)` — the margin account's owner

One account list (`OwnerCash`). Discriminators `e4fd83cacf745912` (`borrow`), `ea674352d0eadba6`
(`repay`), `027b9bd71ef61288` (`withdraw_from_trade`). `RepaySource` is a Borsh enum: `Wallet` = 0,
`TradeAccount` = 1.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | | s | the margin account's owner |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]` |
| 3 | `allowed` | | | PDA `["allowed", pool, owner]`; may not exist; read by `borrow` only, while guarded |
| 4 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 5 | `owner_usdc` | w | | the owner's USDC token account: source of `repay` from the wallet, destination of `withdraw_from_trade` (mint and owner checked, 6046); unused by `borrow` (any account) |
| 6 to 21 | `cash.*` | | | the cash path above |
| 22 | `health.calendar` | | | the pool's calendar |
| 23 | `health.hedge_trader` | | | recorded at link |
| 24 | `health.hawkeye_program` | | | fixed (`RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj`) |
| 25.. | remaining accounts | | | see "Remaining accounts" |

**`borrow`.** Checks and effects, in order: `amount > 0` (6000); allowlisted while guarded (6034);
the cash path (6003, 6004, 6007); no sweep open or done (6104, recovery slice); the lists (6026 to 6029, 6072); accrue and book the debt
(`add_debt`: 6083 paused, 6081 cash, 6084/6085 caps); the borrowing ceiling on the utilisation after
(6088); the USDC to the **trading** account; then `C_init + E ≥ D` on the borrowing measure (6089,
and the health-account errors). Event `Borrowed`.

**`repay`.** `amount > 0` (6000); from the trading account the cash path and the lists, from the
wallet the pool's USDC account and mint (6003); accrue; a debt above 0 (6093). The amount is
**capped at the debt (rounded up) before anything moves**: from the wallet only that much leaves the
wallet; from the trading account only that much is withdrawn from Phoenix. **The excess stays where
it was** (the wallet, or the trading account). The debt then falls by exactly the USDC that reached
the pool (measured on the pool's USDC account). Never blocked by a pause, a freeze, a corporate
action, a delisting, a revoked allowlist entry, a sweep (open or done) or a revoked delegate, and
never health-checked.
Event `Repaid`.

**`withdraw_from_trade`.** `amount > 0` (6000); the cash path; no sweep open or done (6104,
recovery slice); `owner_usdc` is a USDC account of the
owner (6046); the lists; Phoenix withdraw, Ember, the pool's USDC account, then on to `owner_usdc`
(the pool's books never hold it); then `C_init + E ≥ D` on the borrowing measure (6089). By the health condition, that cash was never
counted, so its departure changes no health figure; it is refused only when the account is already
below the initial level. Event `WithdrawnFromTrade`.

### `view_health(session_override: Option<u8>)` — anyone; read-only (no signer, no writable account)

Discriminator `2b5e2fde55a5e2b0`. Argument: Borsh `Option<u8>` (`00` = now; `01 XX` = a what-if).
`XX`: 0 `OPEN`, 1 `EXTENDED`, 2 `NIGHT`, 3 `WEEKEND`, 4 `EVENT` (an earnings night: `NIGHT` with
every asset's `EVENT` row); anything else 6092. The override forces the exit clock's session (no
`PRE` overlay); Phoenix's regime at that hypothetical instant cannot be observed now, so the two
clocks are taken to agree (internal pricing iff `WEEKEND`); prices, staleness, deviation, the band,
corporate actions and the switches are read as they are now. It exists only in this instruction:
no state-changing instruction takes it (checked against this IDL by `tests/health.rs`).

| # | Account | Rule |
|---|---|---|
| 0 | `pool` | PDA `["pool", usdc_mint]` |
| 1 | `margin_account` | PDA `["margin", pool, owner]`, `has_one = pool` |
| 2 | `phoenix.perp_asset_map` | recorded |
| 3 | `phoenix.phoenix_global_config` | fixed |
| 4 | `phoenix.phoenix_program` | fixed |
| 5 | `health.calendar` | the pool's calendar |
| 6 | `health.hedge_trader` | recorded at link (any key before) |
| 7 | `health.hawkeye_program` | fixed |
| 8.. | pairs, then GTI list, ATB list (read-only) | remaining accounts |

Return data (`set_return_data`, program = Vigil), little-endian, 64-byte header then 120 bytes per
non-empty position in slot order (at most 8: 1,024 bytes, the maximum):

| Bytes | Field | Type | Meaning |
|---|---|---|---|
| 0 | version | u8 | 1 |
| 1 | count | u8 | positions that follow |
| 2..4 | flags | u16 | OR of every position's flags, plus `POOL_PAUSED`, `NOT_LINKED`, `SESSION_OVERRIDE` |
| 4 | session | u8 | 0 `OPEN`, 1 `EXTENDED`, 2 `NIGHT`, 3 `WEEKEND`, 255 calendar does not cover now; under an override, the forced session |
| 5 | next_session | u8 | the same codes; under an override, the forced session |
| 6 | override | u8 | the override code, 255 when none |
| 7 | status | u8 | bit 0 initial ok (`C_init + E ≥ D`, the borrowing measure), bit 1 healthy (`C_maint + E ≥ D`), bit 2 linked, bit 3 relief capped (since 3 Dec: some position's hedge exceeds its owner's floor, so part of it earned no relief in `C_init`; the OR of the positions' byte 114 bit 0); other bits 0 |
| 8..16 | now | i64 | the Clock's unix time |
| 16..24 | slot | u64 | the Clock's slot |
| 24..32 | `C_init` | u64 | micro-USD, the **borrowing measure** (since 3 Dec): frozen collateral excluded, hedge relief capped at each position's floor. What the front end shows as buying power, under a session override too |
| 32..40 | `C_maint` | u64 | micro-USD (full hedge relief: what a keeper reads) |
| 40..48 | `E` | i64 | micro-USD (quote lots), signed |
| 48..56 | `D` | u64 | USDC atoms, rounded up |
| 56..64 | initial excess | i64 | `C_init + E − D` on the borrowing measure, saturated to the i64 range (negative: the owner can add no risk): the buying power |

Size and offsets are those of version 1; the version byte did not change. The restoring measure
(full relief, frozen counted) is **not** in the record: the header has no reserved byte and a
position has 5 reserved bytes, too few for a u64. A reader that needs it recomputes it from each
position's `value_init`, `hedged_init` (uncapped) and the asset's weight table.

Per position, at `64 + 120·i`:

| Bytes | Field | Type | Meaning |
|---|---|---|---|
| 0..32 | mint | pubkey | |
| 32..40 | amount | u64 | raw units escrowed |
| 40..48 | multiplier | u64 | `floor(m · 10^12)` the value uses |
| 48..56 | price_init | u64 | `P_init`, micro-USD per share |
| 56..64 | price_maint | u64 | `P_maint`, micro-USD per share |
| 64..72 | value_init | u64 | value at `P_init`, micro-USD |
| 72..80 | value | u64 | value at `P_maint`, micro-USD |
| 80..88 | credit_init | u64 | the position's own initial credit on the borrowing measure (relief capped at its floor; counted in `C_init` only if not frozen) |
| 88..96 | credit_maint | u64 | maintenance credit |
| 96..104 | hedged_init | u64 | `H` at `P_init`: the short's notional, **not** capped by the floor (0 when withheld); only `min(hedged_init, floor(value_init · floor_bps / 10,000))` earns the hedged weight in `credit_init` |
| 104..112 | hedged_maint | u64 | `H` used by the maintenance credit |
| 112..114 | flags | u16 | below |
| 114 | relief | u8 | bit 0: relief capped (`hedged_init` above the floor's cap); other bits 0 (since 3 Dec; was reserved, zero) |
| 115..120 | reserved | | zero |

Flags (u16): bits 0 to 11 and 15 as in "Valuation" (`STALE` 0, `DEVIATION` 1,
`TWO_CLOCK_DISAGREEMENT` 2, `BAND_SATURATED` 3, `EVENT_ACTIVE` 4, `CORPORATE_ACTION` 5,
`INTERNAL_REGIME` 6, `REOPEN` 7, `CLOCK_UNAVAILABLE` 8, `PRE` 9, `ASSET_FROZEN` 10, `POOL_PAUSED` 11,
`BORROWING_FROZEN` 15), plus `HEDGE_WITHHELD` 12 (a position under a saturated band with a short:
no initial relief), `NOT_LINKED` 13 (header), `SESSION_OVERRIDE` 14 (header).

## Hedging (2026-12-02): `rebalance_hedge`, `set_hedge_floor`

The hedge and the carry floor: the first five points of how the three defences are built. Rules in
`programs/vigil/src/hedge.rs` (plain functions, unit and property tests in `hedge/tests.rs`),
instructions in `instructions/rebalance_hedge.rs`; receipt `docs/hedge.md`. One new PDA: the hedge
authority's PhUSD account `["hedge_phusd", margin_account]` (frozen, see "Addresses").

### Hedge parameters (`Asset.hedge`, written by `set_weight_table`)

| Field | Meaning | Bound (6094 otherwise) |
|---|---|---|
| `margin_bps[row]` (`WeightPair`, rows `OPEN` .. `EVENT`) | the calibration's `hedge_margin`: the hedge account's margin, bps of the hedged notional at the index; `initial` is what a rebalance brings it to, `maintenance` the level below which it tops it up | every cell `1 ≤ maintenance ≤ initial ≤ 50,000`, or all ten zero (the asset cannot be hedged: 6095) |
| `max_slippage_bps` | the order's limit: the valuation price moved this far against us | ≤ 2,000 |
| `rebalance_fee_bps` | paid to the caller, bps of the notional traded, booked as the borrower's debt; 0 is the default | ≤ 100 |
| `liq_bonus_bps` | the calibration's `liq_bonus_bps`, stored for the liquidation slice (not read yet) | ≤ 2,000 |

The margin of a set of rows (the valuation's: the current session, the next one inside `PRE`,
`EVENT`, every session on a clock disagreement) is the **largest** of theirs, per level. An asset
listed before this slice has `hedge` all zero until `set_weight_table` writes it.

### `rebalance_hedge()` — anyone

For the position of `asset` in one margin account. The owner's signature is not taken and the
owner cannot block it: the only signer is the caller. Discriminator `23d39f372ac8b3ac`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `caller` | w | s | anyone; pays `hedge_phusd`'s rent when it is created (once per margin account) |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, margin_account.owner]`, `margin_account.pool` = pool (6004) |
| 3 | `asset` | | | PDA `["asset", pool, asset.mint]`; `asset.pool` = pool (6003), `asset.mint` = `mint` (6030) |
| 4 | `mint` | | | the asset's mint |
| 5 | `hedge_authority` | | | PDA `["hedge", pool, owner]` |
| 6 | `hedge_trader` | w | | recorded at link (6004; before a link the default key is recorded, so any real account is refused with 6004) |
| 7 | `hedge_phusd` | w | | PDA `["hedge_phusd", margin_account]`; created if missing (SPL Token account of PhUSD, authority the hedge authority) |
| 8 | `orderbook` | w | | `asset.perp.orderbook` (6071), also checked against Phoenix's map entry |
| 9 | `spline_collection` | w | | `asset.perp.spline_collection` (6071); Phoenix checks it against the orderbook |
| 10 | `caller_usdc` | w | | a USDC token account whose owner is the caller; read only when a fee is paid (6046) |
| 11 to 26 | `cash.*` | | | the cash path ("Health and borrowing") |
| 27 | `calendar` | | | the pool's calendar |
| 28 | `hawkeye_program` | | | fixed |
| 29 | `system_program` | | | System |
| 30.. | pairs, GTI list, ATB list | w | | remaining accounts ("Remaining accounts") |

A transaction must set `SetComputeUnitLimit` (the default 200,000 is not enough; see "Compute
units" below).

**Steps.**
1. Checks: the cash path (linked 6007, recorded addresses 6003/6004), the asset hedgeable (6095),
   the lists (6026 to 6029), the health accounts (as `borrow`).
2. **Before**: accrue; health with the position captured: `E` and Phoenix's withdrawable collateral
   from Hawkeye, `D`, every credit (`C_init` on the borrowing measure, as
   `view_health`, and the restoring measure: full relief, frozen counted, the hedge's), the position's prices, rows and flags, the
   short on its perp. An earlier position on the same perp holds that perp's short (health gives
   it to the first in slot order): refused (6099). An account holding no position of the asset
   (an orphaned short) has target 0: the short can only be closed.
3. **Target** `L*` in base lots (`hedge::hedge_target`): with `q` one lot's notional at `P_init`,
   `L0` the current short, `f(L) = credit_init(V, L·q) + base − cost(|L − L0|)`, `base` = the other
   positions' initial credit (frozen counted) `+ E − D`, `cost(n) = ceil(n·q·(slippage + fee + 10)/10,000)`
   (10 bps: an allowance for Phoenix's taker fee):
   - `f(L0) < 0`: the smallest `L` in `(L0, Lmax]` with `f(L) ≥ 0`; none: `Lmax`, flag `FULL_NOT_ENOUGH`;
   - `f(L0) ≥ 0`: the smallest `L` in `[0, L0]` with `f(L) ≥ cost(L0)` (a shrink keeps the cost of
     rebuilding the hedge as a buffer: no flapping), or `L0`;
   - then the larger of that and the owner's floor `ceil(V·floor_bps/(10,000·q))`, at most
     `Lmax = floor(V/q)` (never short more than the collateral). `V` is the value at `P_init`; under
     a saturated band the hedge gives the initial credit nothing (as health).
4. **Permission** (`hedge::size_action`): within one lot of `L0` nothing moves (a target of 0 is
   never within one lot); growing needs the account unhealthy at maintenance (`C_maint + E < D`,
   the applicable rows: in `PRE` the next session's) or `L0` below the floor, and a reliable price
   (not `STALE`, not `BAND_SATURATED`: 6097); shrinking is always allowed, reduce-only.
5. **Grow**: the margin `ceil(L*·n·margin_init/10,000)` (`n` one lot's notional at the index) less
   the position's own equity `E_own` (below), if positive, lent by the pool (`Pool::add_debt`: pause 6083, cash 6081, caps 6084/6085; not
   the borrowing ceiling) and deposited directly: pool USDC → Ember → `hedge_phusd` → Phoenix
   `DepositFunds` signed by the hedge authority. If the pool cannot lend it all
   (`Pool::debt_headroom`), the target falls to what the lendable margin supports, rounded down,
   flag `MARGIN_LIMITED` (no lot above `L0` supported: 6081). Then a limit-priced IOC **sell**.
   **Shrink**: an IOC **buy**, reduce-only. Limit: the index (`P_maint` ticks) moved
   `max_slippage_bps` against us, a sell's rounded up and a buy's down (the cap is never exceeded).
   Self-trade: abort; no minimum fill: a partial fill is accepted (`PARTIAL_FILL`), none is 6098.
6. **Margin**, after a shrink on what Hawkeye now reports, or alone when the size does not move
   (the top-up after a rally). The hedge account is shared, so the rules see the position's own
   equity `E_own = E − R`, `R` the initial margin (`ceil(lots·n·margin_init/10,000)`, each
   position's rows) of the shorts given to the **other** positions: no call on one position takes
   the margin another one's short needs.
   - **Release** (`hedge::release_all`): when this hedge ends at zero (target 0 and no short left
     on its perp after the trade, or none to begin with) and the hedge account holds no position on
     any other perp, everything Phoenix will release comes back, **with no minimum**:
     `min(E_own, withdrawable)`, at most the debt.
   - **Otherwise** (`hedge::margin_move`): below `ceil(L·n·margin_maint/10,000)` it is brought to
     the initial margin (lent as above, at most the headroom, `MARGIN_LIMITED` when short; nothing
     lendable and nothing else to do: 6081); above the initial margin by more than
     `max(initial − maintenance margin, 1 USDC)` the excess is returned, at most Phoenix's
     withdrawable collateral and the debt, from 1 USDC up (a position with no short while another
     position's short stays returns `E_own` from 1 USDC up). The 1 USDC minimum prevents churn
     while a hedge lives.

   A return goes Phoenix `WithdrawFunds` signed by the hedge authority → `hedge_phusd` → Ember → the
   pool, and the debt falls by what arrived. What exceeds the debt is the owner's money and stays in
   the hedge account (no instruction sends it elsewhere). Nothing to move in size or margin: 6096.
7. **Fee**: `ceil(filled · n · fee_bps / 10,000)` from the pool's USDC account to `caller_usdc`,
   booked as debt; when the pool cannot lend it, none is paid (`FEE_UNPAID`).
8. **After**: the hedge account re-read and health recomputed (another Hawkeye view); a shrink on
   an unreliable price must leave `C_init + E ≥ D` with frozen collateral counted (6100). Event.

Errors: 6003, 6004, 6007, 6026 to 6030, 6035, 6037, 6046, 6047, 6069 to 6072, 6081, 6083 to
6085, 6090, 6095 to 6100; Phoenix's and Ember's (e.g. 37123 `WithdrawDepositCooldownActive` on a
margin return within the deposit cooldown: the whole call reverts) and Hawkeye's (0x3001 on a stale
oracle with a position open).

**Event `HedgeRebalanced`** (discriminator `a8451ff66be121ee`), fields in order: `margin_account,
asset, caller` (pubkey); `lots_before, lots_target, lots_after` (u64, the short in base lots);
`filled_lots` (u64), `fill_quote_lots` (u64: quote lots exchanged all-in, the change of the hedge
account's cash plus its virtual quote lots, so Phoenix's fee is included), `avg_fill_price` (u64,
micro-USD per share, all-in, rounded down), `limit_ticks` (u64, 0 when no order); `hedged_before,
hedged_after` (u64, notional at the index); `equity_before, equity_after` (i64, `E`); `debt_before,
debt_after` (u64); `credit_init_before, credit_init_after, credit_maint_before, credit_maint_after`
(u64; `C_init` on the borrowing measure, as `view_health`: since 3 Dec a keeper's hedge beyond the floor adds nothing to `credit_init_after`); `margin_added, margin_returned,
fee` (u64, USDC atoms; `margin_returned` is what reached the pool); `position_flags` (u16, the
position's `view_health` flags before); `flags` (u8, below). Figures after are Phoenix's, re-read.

| `flags` bit | Name | Meaning |
|---|---|---|
| 0 | `FULL_NOT_ENOUGH` | even a full hedge of the position does not restore the initial condition |
| 1 | `MARGIN_LIMITED` | the pool could not lend the whole margin: a smaller hedge, or a partial top-up |
| 2 | `PARTIAL_FILL` | the order filled less than asked |
| 3 | `FLOOR_BINDING` | the owner's floor set the target |
| 4 | `FEE_UNPAID` | the pool could not lend the fee: none paid |
| 5 | `NO_POSITION` | the account holds no position of the asset: an orphaned short, closed |

### `set_hedge_floor(floor_bps: u16)` — the margin account's owner

The carry floor of the owner's position of `asset`: the minimum hedged share of its value
(`MarginAccount.hedge_floor_bps[slot]`); `rebalance_hedge` then applies it. Discriminator
`8370bca7a5f9619e`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | | s | the margin account's owner (another signer derives another margin account: Anchor 2006 or 3012) |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]`, layout version 5 (6047) |
| 3 | `asset` | | | PDA `["asset", pool, asset.mint]`, `asset.mint` = `mint` |
| 4 | `mint` | | | read when the floor rises |
| 5 | `calendar` | | | the pool's calendar; read when the floor rises |
| 6 | `perp_asset_map` | | | `pool.perp_asset_map`, Phoenix's (6069); read when the floor rises |

Rules: `floor_bps ≤ 10,000` on a position the account holds (6101). **Lowering** is always allowed
(pause, freeze, anything). **Raising** needs the asset hedgeable (6095) and the pool able to lend,
now, the whole margin of a hedge at the new floor (`ceil(V·floor/(10,000·q))` lots at the initial
`hedge_margin` of the applicable rows, `V` at `P_init`): a dry run of `Pool::add_debt` on a copy
(pause 6083, cash 6081, caps 6084/6085). A slot freed by a withdrawal, or taken by a new mint,
starts at 0. Event `HedgeFloorSet` (`003842a15d97f7b7`): margin_account, mint (pubkey), floor_bps (u16).

### Compute units

Measured on LiteSVM 0.16 with the mainnet Phoenix binaries on the fixture exchange, the 639,688 B
binary at opt-level "z" (`tests/hedge.rs::compute_units_for_one_four_and_eight_positions`): TSLAx
first on SOL with a 10% floor (1,000 lots, one book level), the other positions synthetic mints on
the fixture's three perps; deposit cooldown 0 so that the shrink returns margin in the next slot.

| `rebalance_hedge` | 1 position | 4 positions | 8 positions | Recommended limit (1 / 4 / 8) |
|---|---|---|---|---|
| grow (deposit and sell) | 273,089 | 374,690 | 507,285 | 700,000 / 900,000 / 1,100,000 |
| top-up (no order) | 207,919 | 309,613 | 442,204 | 600,000 / 800,000 / 1,000,000 |
| shrink (buy and margin return) | 304,617 | 406,221 | 538,816 | 750,000 / 950,000 / 1,150,000 |
| `set_hedge_floor`, raising (values the one position) | 53,271 | | | 100,000 |
| `set_hedge_floor`, lowering | 28,779 | | | 50,000 |

The scenario's first call (it also creates `hedge_phusd`, fills 6,079 lots over two book levels and
accrues five days of interest) used 325,804 CU; its release 333,768. About 33k to 34k CU per extra
position (two health evaluations). Mainnet will cost more [I]: Phoenix's market order is about 120k
more there (164k against 41k on the fixture, `docs/g0-local.md`), a withdrawal about 18k more, the
larger GTI and ATB about 0.5k per CPI, and Hawkeye's `ViewMargin` (two or three per call) is not
measured on mainnet: our read-only mainnet measurements of 1 to 2 Dec 2026 put `view_bbo` at 171k to 251k there. If `ViewMargin` costs as much,
three of them alone add up to 750k and eight positions would not fit the 1.4M transaction maximum:
on 2 Dec the limits above were [I] until a mainnet simulation. **Measured on mainnet since [E]:**
with one position, `rebalance_hedge` used 405,415 units to open a short (4 Dec,
`rebalance-hedge-nrLqsmF5…`) and 420,202 to close it (7 Dec, `rebalance-hedge-3BsRvoXL…`), under
the 750,000 limit; four and eight positions have not been measured on mainnet.

## Recovery (2026-12-02): `sweep`, `restore_delegate`, `liquidate`

The last two points of how the three defences are built: sweep and liquidation. The
pure rules are `programs/vigil/src/recovery.rs`; the instructions
`programs/vigil/src/instructions/recovery.rs`. Receipt: `docs/recovery.md`.

### The order of the defences, as a keeper runs them

Decision of 2 Dec (follow-up): `liquidate` needs no sweep. An account that a full hedge would cure
on paper, but whose hedge Phoenix refuses (open-interest cap, no depth inside the slippage cap) or
the pool cannot fund, could otherwise be neither swept nor liquidated while the price falls; nothing
on chain can see why Phoenix refused, so the rule is the simple one.

1. **`rebalance_hedge`** whenever an account is unhealthy at maintenance (or in the `PRE` window,
   see "Hedging"). Outside `OPEN`, where liquidation does not exist, the hedge is the only tool.
2. **In `OPEN`, `liquidate` is available at once** on any account unhealthy at maintenance,
   whatever its recovery state and whether or not it is linked; hedging first is keeper policy, not
   an on-chain guarantee. When the account is hedged, put a `rebalance_hedge` in the same
   transaction: the liquidation does not trade, the rebalance trims the short to the collateral left
   and returns the margin it frees. The owner keeps the delegation and the trading account's cash.
   **Size (2026-12-03)** [E, `tools/vigil-cli/tests/recovery.rs` on LiteSVM, one position, the
   liquidator's collateral account created in the same transaction]: the pair is **1,422 bytes as
   a legacy transaction** (38 accounts), above Solana's 1,232-byte packet limit, so it needs an
   address lookup table: through Vigil's table for the owner and the asset (the 37 addresses of
   `scripts/g0-mainnet`'s `lut`) it is a v0 transaction of 466 bytes, 6 accounts static (the
   liquidator, its USDC and collateral accounts, Vigil, the Associated Token program, the compute
   budget) and 32 through the table. **A lone `rebalance_hedge` is 1,243 bytes as legacy** (34
   accounts) and needs a table too: 318 bytes through it when the caller is the owner (3 static, 31
   through the table), 4 static when a keeper calls (its USDC account stays static).
3. **`sweep`** only when the account would be unhealthy at maintenance **even if every position
   were fully hedged**: `Σ floor(V_maint · w_hedged(maintenance, applicable rows)) + E < D` (else
   6103). Call it with no market (step A), then once per market the trading account holds a
   position or an order on (step B; a market can need more than one call when a fill is partial),
   then with no market until it answers step C. The trading account's markets are read from
   Phoenix: perp entries of its position map (an entry at zero base lots means resting orders) and
   the HOT capability bit (set while any order rests).
4. **Write-off** last: `sweep` with no market on a **swept** account with no collateral left, no
   position and less than 1 USDC withdrawable in the hedge account, and debt owed. (A hedge
   released by `rebalance_hedge` leaves nothing withdrawable while debt is owed; the 1 USDC
   threshold, `MIN_MARGIN_RETURN`, is unchanged.)

### State machine (`MarginAccount.recovery`)

```
          sweep A (condition)              sweep C (flat)
 Active ─────────────────────▶ Sweeping ────────────────────▶ Swept ──▶ sweep: C again or write-off
   ▲                              │  │ sweep B (per market)      │
   │      restore_delegate        │  └──────────┘                │
   └──── (owner, C_init+E ≥ D) ───┴──────────────────────────────┘
```

While `Sweeping` or `Swept`: `borrow`, `withdraw_from_trade` and `withdraw_collateral` with debt are
refused (6104); `repay`, `deposit_collateral`, `rebalance_hedge`, `set_hedge_floor` and
`liquidate` work. `liquidate` does not depend on the state at all.

### `sweep(market: Option<u32>)` — anyone

Discriminator `2817eaaf0e3d9ab1`. `market` is an entry index of Phoenix's perp asset map (step B
only; the same index `PerpLink.perp_asset_index` uses).

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `caller` | | s | anyone |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, margin_account.owner]`, linked (6007), layout version 5 |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4..19 | `cash.*` | | | the cash path, as `borrow` |
| 20..22 | `health.calendar`, `health.hedge_trader`, `health.hawkeye_program` | | | as `borrow` |
| 23 | `orderbook` | w | | optional (Anchor: pass the program id for none); step B: the market account of entry `market` |
| 24 | `spline_collection` | w | | optional; step B: that market's spline collection (Phoenix checks it) |
| 25.. | remaining accounts | | | pairs, GTI list, ATB list (writable) |

The step comes from the state and the argument:

| State | `market` | Step | Checks (refusals) | Effects |
|---|---|---|---|---|
| `Active` | any | **A** | sweep condition (6103) | `DelegateTrader(trade authority → itself)`, read back (6019); state `Sweeping` |
| `Sweeping` | `Some(i)` | **B** | both market accounts given and `orderbook` = entry `i`'s market account, owned by Phoenix (6107; also an index past the map); the trading account has an entry for that perp or is HOT (6105); when closing, a price that is not stale by the entry's own rules (6108) | `CancelAll` on the market, then a reduce-only IOC of `|base lots|`, the opposite side, limit = the entry's price (index; internal regime `min(mark, last index)`) moved `pool.lending.sweep_slippage_bps` against the account (`hedge::limit_ticks`), both signed by the trade authority. A partial fill is accepted |
| `Sweeping` | `None` | **C** | trading account flat: no perp entry and HOT clear (6106) | Hawkeye `ViewMargin` of the trading account; `requested = min(withdrawable_collateral, D)`; when above 0, Phoenix withdraw, Ember, the pool's USDC account; the debt falls by what arrived; the rest stays in the trading account; state `Swept` |
| `Swept` | `None` | **C again** | as C, when `requested ≥ 1 USDC` | as C |
| `Swept` | `None` | **write-off** | otherwise: debt above 0 (6109); **a top-level instruction** (6122, 3 Dec); no collateral position (6110); the hedge account (recorded, 6004) holds no open position and less than 1 USDC withdrawable (6110) | `Pool::write_off_debt`: every debt share removed, the insurance reserve absorbs first, the lenders' assets fall by the rest (the share price) |
| `Swept` | `Some(_)` | | 6109 | |

Other errors: the cash path and lists (6003, 6004, 6026 to 6029, 6072), health accounts (as
`borrow`), Phoenix's own (`MarginInsufficient`, `IncorrectAuthority`), 6007 when the account is not
linked, 6047 when it is not migrated. Events: `SweepProgress` (A, B, C) or `DebtWrittenOff`.

### `restore_delegate()` — the margin account's owner

Discriminator `e39aa0d682dd3abb`. Accounts: exactly `borrow`'s (`OwnerCash`; `owner_usdc` and
`allowed` unused), remaining accounts the pairs then the GTI and ATB lists (read-only accepted).
Allowed in `Sweeping` or `Swept` (6111 in `Active`) when `C_init + E ≥ D` on the borrowing measure:
frozen collateral excluded, hedge relief capped at each floor (6089; rule of 3 Dec). `DelegateTrader(trade authority → owner)`, read back (6019); state `Active`. Event
`DelegateRestored`. Anchor 2006 when signed by another wallet (it names its own margin account).

### `liquidate(repay_amount: u64)` — anyone

Discriminator `dfb3e27d302e274a`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `liquidator` | | s | anyone; signs the USDC transfer |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, margin_account.owner]` |
| 3 | `asset` | w | | PDA `["asset", pool, asset.mint]`, `asset.mint` = `mint` (6030) |
| 4 | `mint` | | | the collateral mint |
| 5 | `escrow` | w | | PDA `["escrow", margin_account, mint]` |
| 6 | `collateral_token_program` | | | `asset.token_program` (6036): SPL Token or Token-2022 |
| 7 | `liquidator_collateral` | w | | receives the collateral (a token account of `mint`; the token program checks it) |
| 8 | `liquidator_usdc` | w | | pays `repay_amount` (the token program checks signature and mint) |
| 9 | `usdc_mint` | | | `pool.usdc_mint` (6003) |
| 10 | `usdc_vault` | w | | `pool.usdc_vault` (6003) |
| 11 | `token_program` | | | SPL Token (USDC) |
| 12..14 | `phoenix.*` | | | as `withdraw_collateral` |
| 15..17 | `health.*` | | | as `withdraw_collateral` |
| 18.. | remaining accounts | | | pairs, GTI list, ATB list (read-only accepted) |

Checks, in order (any recovery state, linked or not; 6116 is no longer raised): the health
accounts; a position of the asset
(6044); exit clock `OPEN` (its last 15 minutes included: the `PRE` overlay only lowers weights),
Phoenix pricing the perp externally and the two clocks agreeing (6112); the price fresh and within
the deviation limit (6113); no corporate-action window, admin or detected (6114); unhealthy at
maintenance (6115); `repay_amount` at most the cap (6117, the cap is logged) and buying at least one
raw unit (6000); escrow valid and not frozen (6041, 6040), holding the seizure (6044); the mint not
paused (6039). Then the USDC from the liquidator to the pool (the debt falls by it), the collateral
from the escrow to the liquidator with the mint's own token program, signed by the margin account
PDA; position and `asset.total_escrowed_raw` reduced (an emptied slot is cleared, its floor reset);
finally `C_maint + E − D` must not be lower than before (6118). Event `Liquidated`.

- **Seizure**: `floor(repay · (10,000 + liq_bonus_bps) · 10^decimals · 10^12 / (10,000 · P_maint ·
  m))` raw units, at most the position: collateral worth `repay · (1 + bonus)` at the maintenance
  valuation price and the effective multiplier, rounded down.
- **Cap**: the smallest repayment that restores `C_init + E ≥ D` (frozen collateral counted, as the
  hedge measures it) **after** the trim `rebalance_hedge` then performs (the short cut to
  `floor(V_init' / lot)` lots, at the asset's worst trade cost), found by the hedge target's binary
  search; at most the debt and at most `ceil(q · C / A)`, the repayment that buys the whole position
  (no dust is left). When even that does not restore the condition, the cap is that repayment
  (`restores_initial = false`).
- No Phoenix trade; no caller fee (the bonus is the incentive).

### Events

| Event | Fields |
|---|---|
| `SweepProgress` | margin_account, caller (pubkey), step (u8: 1 A, 2 B, 3 C), asset_id (u32, B), base_before, base_after (i64, B), limit_ticks (u64, B; 0 when nothing to close), withdrawable, requested, received (u64, C), debt_before, debt_after (u64), maint_margin, maint_margin_fully_hedged (i64, A; 0 otherwise) |
| `DebtWrittenOff` | margin_account, caller (pubkey), debt, absorbed_by_reserve (rounded down), borne_by_lenders (rounded up) (u64) |
| `DelegateRestored` | margin_account, position_authority (pubkey), initial_excess (i64; the borrowing measure since 3 Dec) |
| `Liquidated` | margin_account, liquidator, mint (pubkey), repay, received, cap (u64), restores_initial (bool), seized, position_after, price_maint, multiplier, debt_before, debt_after (u64), maint_margin_before, maint_margin_after, initial_excess_before, initial_excess_after (i64; the restoring measure, the last after the trim) |

### Compute units

Measured on LiteSVM 0.16 with the mainnet Phoenix binaries on the fixture exchange, the 695,688 B
binary at opt-level "z" (`tests/recovery.rs::compute_units_for_one_four_and_eight_positions`): TSLAx
on SOL, the other positions synthetic legacy mints on the three fixture perps, the owner long 5 SOL;
step B closes it against two book levels; `liquidate` repays 1,000 USDC.

| Instruction | 1 position | 4 positions | 8 positions | Recommended limit (1 / 4 / 8) |
|---|---|---|---|---|
| `sweep` A (health, revoke) | 98,739 | 152,723 | 223,143 | 300,000 / 400,000 / 550,000 |
| `sweep` B (cancel, close) | 140,239 | 142,150 | 144,698 | 400,000 |
| `sweep` C (view, withdraw) | 110,858 | 112,769 | 115,317 | 300,000 |
| `sweep` write-off (no position) | 69,477 | | | 300,000 |
| `liquidate` | 352,851 | 406,449 | 471,099 | 700,000 / 800,000 / 950,000 |
| `restore_delegate` | 98,533 | 152,514 | 222,930 | 300,000 / 400,000 / 550,000 |

`liquidate` spends most of its units in the cap's binary search (about 34 evaluations of the
position's credit). A `liquidate` and a `rebalance_hedge` in one transaction (the scenario, one
position) add the rebalance's 323,472 CU: about 680k on the fixture; with eight positions about
1.0M on the fixture, and mainnet costs more (see "Hedging": Hawkeye's view and Phoenix's order are
not measured there). On mainnet, one `liquidate` with one position and no trim used 288,477 units
(7 Dec, `liquidate-bot-2FxFC69R…`); a `liquidate` with a trim has not run there. Send them in
separate transactions when the sum does not fit 1.4M. Either
way the transaction needs an address lookup table: the pair is 1,422 bytes as legacy, a lone
`rebalance_hedge` 1,243, both above the 1,232-byte packet limit (see "Recovery", item 2).

## Atomic unwind (2026-12-03): `begin_unwind`, `end_unwind`

An owner with a debt and no USDC sells escrowed shares and repays with the proceeds in **one
transaction**. The program does not swap: `begin_unwind` lets the shares leave the escrow without
the health check, the client swaps them on any venue with ordinary top-level instructions, the
existing `repay(amount, Wallet)` returns the USDC, and `end_unwind` makes the check
`withdraw_collateral` makes with debt (`C_init + E >= D`, the borrowing measure). If `end_unwind`
fails, the transaction fails and nothing happened. Nothing is stored: `begin_unwind` reads the
instructions sysvar to find its `end_unwind`. Rules and measured cases: `docs/unwind.md`; tests:
`tests/unwind.rs`; byte-exact transactions: flows `unwind` and `hedge_cash` of
`fixtures/litesvm-flow.json`.

**Invariant: no debt is written off in a transaction that unwinds.** It is held at its two ends:
`begin_unwind` refuses a transaction that carries a top-level `sweep` of this program anywhere in
it (6121), and the write-off of `sweep` refuses to run below the top level (6122). The write-off
is the only path that lowers a debt without USDC arriving.

### The transaction a client builds

```text
0  ComputeBudget SetComputeUnitLimit      first, always (end_unwind's health read needs it)
1  vigil begin_unwind(amount)             one or several, each for this margin account
2… the swap route (any program)           shares out of the owner's token account, USDC in
k  vigil repay(amount, Wallet)            capped at the debt; the rest stays in the wallet
n  vigil end_unwind()                     after every begin_unwind, same margin account
```

A full exit is `begin_unwind` of every share, the swap, `repay` of the whole debt, `end_unwind`
(with no position left, `end_unwind` takes no pair). `vigil_ix::unwind(net, &UnwindPlan, swap)`
returns exactly this list (`tools/vigil-ix`).

Rules a client must respect:

- `begin_unwind` must be a **top-level** instruction (6119 when reached by CPI).
- A later top-level instruction of the **same transaction** must be this program's `end_unwind`
  whose account 1 (`margin_account`) is the same margin account (6120 otherwise; also 6120 when
  remaining account 0 is not the instructions sysvar). An `end_unwind` placed only before, one for
  another margin account, or the same bytes sent to another program do not count. Several
  `begin_unwind` may share one `end_unwind`.
- **No top-level `sweep` of this program anywhere in the transaction** (6121), before or after.
  A `sweep` reached by CPI runs its steps A, B and C, but its write-off refuses (6122).
- Every guard of `withdraw_collateral` applies to `begin_unwind` except two: no health check (it
  is deferred) and **no recovery-state check** (a swept account may sell to repay). With debt
  owed, a corporate-action window on the asset refuses it (6091), as for a withdrawal.
- Instructions placed between the two keep their own checks (`borrow`, `withdraw_collateral`,
  `withdraw_from_trade`, `restore_delegate`, `liquidate`, ...): each is judged on the state at its
  own position in the transaction, and `end_unwind` judges the end.

### `begin_unwind(amount: u64)` — the margin account's owner

Accounts: exactly those of `withdraw_collateral` (0 to 13, same flags and derivations, table
above); `phoenix.*` and `health.*` are not read here (they are the accounts `end_unwind` reads).
Remaining account 0: the instructions sysvar `Sysvar1nstructions1111111111111111111111111`,
read-only. No other remaining account. Discriminator `36068a839b2a8a6d`.

Checks, in order: top level (6119); the instructions sysvar at remaining 0, no top-level `sweep`
of this program in the transaction (6121), a later `end_unwind` for this margin account (6120);
then `withdraw_collateral`'s checks: `amount > 0` (6000), layout version 5 (6047), a position
holding at least `amount` (6044), destination (6046), escrow valid (6041) and not frozen (6040),
the transfer (a paused Token-2022 mint fails in the token program); then, with debt owed, no
corporate-action window (6091). Event: `CollateralWithdrawn` (the same as a withdrawal).

### `end_unwind()` — anyone (no signer, no writable account)

Accounts: exactly those of `view_health` (8 accounts, read-only), then the remaining accounts of
`view_health`: one `(asset, mint)` pair per non-empty position **at that point of the
transaction**, in slot order, then the GTI list then the ATB list, read-only (read with debt
only). Discriminator `40bd304c5e6f9756`. No arguments, no event, no return data.

With no debt it succeeds. With debt it evaluates health now (Anchor loads the accounts as the
earlier instructions left them) and requires `C_init + E >= D` (6089, and every error of "Health
accounts"). Sent alone it is an assertion; it never writes.

### `withdraw_from_hedge()` — the margin account's owner

The cash of a **flat** hedge account (no perp entry, no resting order: 6123 otherwise) comes out,
as much as Phoenix releases (Hawkeye's `withdrawable_collateral`; 6021 when that is 0), through
the hedge authority's PhUSD account, Ember and the pool's vault: **first to the debt** (capped at
what is owed), **the rest to the owner's USDC account**. No health check: with no short and no
order the hedge account's equity is its cash, and the debt is paid first. Works with or without
debt, in any recovery state. Discriminator `38ab0bc2d06e828e`. Event `HedgeCashWithdrawn`
(`margin_account`, `withdrawn`, `repaid`, `to_owner`, `debt_after`).

Accounts: exactly those of `rebalance_hedge` (30, same flags and derivations), with `caller` =
the margin account's owner (signer; 6124 otherwise) and `caller_usdc` = the owner's USDC token
account (mint and owner checked, 6046). `asset`, `mint`, `orderbook`, `spline_collection` are any
listed asset of the pool and its perp link (constrained as in `rebalance_hedge`, not read);
`calendar` and `system_program` are not read. Remaining accounts: the GTI list then the ATB list,
writable (no position pair). The account list is `rebalance_hedge`'s for size: a struct of its own
cost 7,136 bytes more (`docs/unwind.md`).

### Accounts and compute (fixture exchange, one position)

| | Value |
|---|---|
| `begin_unwind` accounts | 15 (14 named + the sysvar) |
| `end_unwind` accounts | 12 (8 named + 1 pair + GTI header + ATB header); 10 after a full exit |
| `withdraw_from_hedge` accounts | 32 (30 named + the two list headers) |
| Distinct accounts of the Vigil part of an unwind (fee payer, budget, `begin_unwind`, `repay`, `end_unwind`) | 35 |
| Per-transaction account-lock limit, legacy and v0 transactions | 64 (Agave `DEFAULT_TX_ACCOUNT_LOCKS`, read 3 Dec 2026 [R]) |
| Left for a swap route's accounts not already in the transaction | 29 |
| Whole transaction, smallest sale, no hedge (2 transfers as the swap) | 162,542 CU (Vigil: `begin_unwind` 49,672, `repay` 39,493, `end_unwind` 69,358) |
| Whole transaction, sale of everything, a keeper's hedge open | 148,874 CU (`end_unwind` 55,687) |
| Full exit, no hedge | 108,162 CU |
| `withdraw_from_hedge` (budget first, with a debt) | 126,218 CU, 34 distinct accounts |
| Hedged full exit in **one** transaction (sale, `repay`, `rebalance_hedge`, `withdraw_from_hedge`, `end_unwind`) | 516,156 CU, 43 distinct accounts with the stand-in swap (40 without its 3 accounts) |

A single-pool route measured on the public quote service for TSLAx to USDC carries 18 to 20
distinct accounts including its program, of which the owner, the owner's two token accounts, both
mints and both token programs are already in the transaction [measured by us, 3 Dec]: about 11 to 13
new, which fits the 29 left (and the 24 left by the one-transaction hedged exit) [I]. `repay` from
the wallet carries the whole `OwnerCash` list although it reads only the vault and the mint (13 of
the 35). v1 transactions may have a higher lock limit (Agave raises it to 96 then 128 behind two
feature gates); not checked on mainnet. Address lookup tables shrink bytes, not locks.

## Errors

Anchor custom errors, `6000 + index`, appended only (never reordered).

| Code | Name | Message |
|---|---|---|
| 6000 | `ZeroAmount` | Amount must be greater than zero |
| 6001 | `MathOverflow` | Arithmetic overflow |
| 6002 | `NotPoolAdmin` | Signer is not the pool admin |
| 6003 | `PoolAccountMismatch` | Account does not match the address recorded in the pool |
| 6004 | `MarginAccountMismatch` | Account does not match the address recorded in the margin account |
| 6005 | `GlobalVaultMismatch` | Phoenix global vault is not the vault PDA of the collateral mint |
| 6006 | `AlreadyLinked` | Phoenix accounts are already linked to this margin account |
| 6007 | `NotLinked` | Phoenix accounts are not linked to this margin account yet |
| 6008 | `TraderNotOwnedByPhoenix` | Trader account is not owned by the Phoenix program |
| 6009 | `TraderAddressMismatch` | Trader account is not the Phoenix PDA of the expected authority |
| 6010 | `TraderDataInvalid` | Trader account data is not a Phoenix trader header |
| 6011 | `TraderAuthorityMismatch` | Trader account authority is not the expected program-derived authority |
| 6012 | `TraderKeyMismatch` | Trader account key field does not match its address |
| 6013 | `TraderNotCrossAccount` | Trader account is not the cross account (pda_index 0, subaccount_index 0) |
| 6014 | `TraderCapabilitiesInactive` | Trader account lacks the market, risk-increase, deposit or withdraw capability |
| 6015 | `TraderMaxPositionsOutOfRange` | Trader account max_positions is outside the accepted range |
| 6016 | `PositionAuthoritySwapEnabled` | Trader account allows swaps signed by its position authority |
| 6017 | `HedgeAccountDelegated` | Hedge account has a position authority other than its own authority |
| 6018 | `TradeAccountDelegatedToStranger` | Trading account is already delegated to someone other than the owner |
| 6019 | `DelegationNotApplied` | Phoenix did not apply the expected position authority |
| 6020 | `UnexpectedEmberAmount` | Ember did not convert at one to one |
| 6021 | `NothingWithdrawn` | Phoenix paid out nothing for this withdrawal |
| 6022 | `TransitBalanceNotRestored` | A transit token account did not return to its starting balance |
| 6023 | `InvalidOrder` | Order needs base lots, a limit price, and a minimum fill no larger than its size |
| 6024 | `NotUpgradeAuthority` | Signer is not the upgrade authority of the Vigil program |
| 6025 | `ProgramDataMismatch` | Account is not the ProgramData account of the Vigil program |
| 6026 | `GlobalTraderIndexMissing` | First remaining account is not Phoenix's global trader index header |
| 6027 | `ActiveTraderBufferMissing` | Phoenix's active trader buffer header does not follow the global trader index list |
| 6028 | `TraderIndexNotOwnedByPhoenix` | A global trader index or active trader buffer account is not owned by Phoenix |
| 6029 | `TraderIndexNotWritable` | A global trader index or active trader buffer account is not writable |
| 6030 | `AssetNotListed` | No asset account is listed for this mint in this pool |
| 6031 | `AssetDepositsPaused` | Deposits of this asset are paused |
| 6032 | `AssetDelisted` | This asset is delisted: withdrawals only |
| 6033 | `PoolDepositsPaused` | Collateral deposits are paused for the pool |
| 6034 | `NotAllowlisted` | The owner is not on the pool's allowlist |
| 6035 | `MintNotOwnedByTokenProgram` | Mint account is not owned by the asset's token program |
| 6036 | `TokenProgramMismatch` | Token program is not the asset's token program |
| 6037 | `MintDataInvalid` | Mint account data is not an initialized SPL Token or Token-2022 mint |
| 6038 | `TransferHookSet` | The mint has a transfer-hook program set |
| 6039 | `MintPaused` | The mint is paused |
| 6040 | `EscrowFrozen` | The escrow token account is frozen |
| 6041 | `EscrowInvalid` | The escrow token account is not the margin account's account for this mint |
| 6042 | `CapExceeded` | Deposit would exceed the asset's cap |
| 6043 | `TooManyCollateralPositions` | The margin account already holds the maximum number of collateral mints |
| 6044 | `InsufficientCollateral` | Withdrawal exceeds the collateral recorded for this mint |
| 6045 | `FundingOutstanding` | USDC advanced to Phoenix has not all come back: withdrawal blocked (no longer raised since the health slice; code reserved) |
| 6046 | `TokenAccountMismatch` | Token account is not the owner's account for this mint |
| 6047 | `MarginLayoutOutdated` | Margin account has the old layout: call migrate_margin_account first |
| 6048 | `MarginAlreadyMigrated` | Margin account already has the current layout |
| 6049 | `MarginAccountInvalid` | Account is not a version 1 margin account of this pool and owner |
| 6050 | `InvalidSizeThresholds` | Size thresholds must be above zero and strictly increasing |
| 6051 | `WeightAboveOne` | A weight is above 10,000 bps |
| 6052 | `InitialAboveMaintenance` | An initial weight is above its maintenance weight |
| 6053 | `WeightIncreasesWithSize` | A weight increases with the size tier |
| 6054 | `HedgedBelowUnhedged` | A hedged weight is below the unhedged weight of its row |
| 6055 | `RiskParamsVersionRegressed` | Risk parameters version is older than the pool's |
| 6056 | `RiskParamsHashMismatch` | Same risk parameters version with a different hash |
| 6057 | `InvalidTimeWindow` | A time window must start before it ends |
| 6058 | `EventWindowsNotSorted` | Event windows must be sorted by start, starts unique |
| 6059 | `TooManyEventWindows` | More event windows than an asset can hold |
| 6060 | `InvalidCalendarCoverage` | Calendar coverage must start on or before its end and may only grow |
| 6061 | `CalendarDatesNotSorted` | Calendar dates must be sorted and unique |
| 6062 | `CalendarWeekendDate` | A calendar date falls on a Saturday or Sunday |
| 6063 | `CalendarDateOutsideCoverage` | A calendar date is outside the coverage it is written with |
| 6064 | `CalendarDateInBothLists` | A date is both a full closure and an early close |
| 6065 | `CalendarCapacityExceeded` | More calendar dates than the account can hold |
| 6066 | `ValuationNotSupported` | Valuation kind not supported yet |
| 6067 | `CalendarNotCovered` | The calendar does not cover this time: no session, borrowing frozen |
| 6068 | `InvalidMultiplier` | The mint's ScaledUiAmount multiplier is not a positive finite number |
| 6069 | `PerpAssetMapInvalid` | Account is not Phoenix's perp asset map recorded in the pool |
| 6070 | `PerpEntryInvalid` | The asset's perp entry is out of range, tombstoned or not a perp |
| 6071 | `PerpLinkMismatch` | The perp entry's index or orderbook does not match the asset's perp link |
| 6072 | `ValuationAccountsMismatch` | Remaining accounts are not one (asset, mint) pair per collateral position, in order |
| 6073 | `InvalidValuationGuard` | A valuation guard is above 10,000 bps |
| 6074 | `InvalidRateCurve` | Rate curve: kink must be 1 to 9,999 bps and the rate at full utilisation at most 10,000 bps |
| 6075 | `ReserveFactorAboveOne` | Reserve factor is above 10,000 bps |
| 6076 | `CapAboveLimit` | A cap is above the program's limit of 10,000,000 USDC |
| 6077 | `LendingPaused` | Lending is paused for the pool |
| 6078 | `LendCapExceeded` | Lending would take the lenders' assets above the pool's maximum total lent |
| 6079 | `ZeroShares` | Amount too small: no share would be minted or no USDC paid out |
| 6080 | `InsufficientShares` | Redemption exceeds the shares held |
| 6081 | `InsufficientPoolCash` | Not enough USDC in the pool account; the amount available is in the logs |
| 6082 | `LenderPositionInvalid` | Account is not this owner's lender position in this pool |
| 6083 | `BorrowingPaused` | Borrowing is paused for the pool |
| 6084 | `AccountDebtCapExceeded` | New debt would exceed the margin account's debt cap |
| 6085 | `TotalDebtCapExceeded` | New debt would exceed the pool's total debt cap |
| 6086 | `NotPendingAdmin` | Signer is not the proposed pool admin |
| 6087 | `UtilisationCeilingAboveOne` | Borrowing ceiling is above 10,000 bps |
| 6088 | `UtilisationCeilingExceeded` | Borrowing would take the pool's utilisation above its ceiling |
| 6089 | `InitialHealthViolated` | Initial health violated: C_init + E would be below D after this action |
| 6090 | `HedgeEquityUnavailable` | Hawkeye returned no usable margin view of the hedge account |
| 6091 | `CorporateActionWithdrawalBlocked` | A corporate-action window blocks collateral withdrawal of this asset while debt is owed |
| 6092 | `InvalidSessionOverride` | Session override must be 0 to 4 (OPEN, EXTENDED, NIGHT, WEEKEND, EVENT) |
| 6093 | `NoDebt` | The margin account owes nothing |
| 6094 | `InvalidHedgeParams` | Hedge parameters out of bounds |
| 6095 | `HedgeNotConfigured` | The asset has no hedge margin configured |
| 6096 | `NothingToRebalance` | Nothing to rebalance: hedge at target and margin within tolerance |
| 6097 | `HedgePriceUnreliable` | No new hedge while the price is stale or the band is saturated |
| 6098 | `HedgeNotFilled` | The hedge order filled nothing |
| 6099 | `HedgePerpShared` | An earlier collateral position holds the hedge of this perp |
| 6100 | `HedgeShrinkUnsafe` | Shrinking the hedge now would leave the account below its initial level |
| 6101 | `InvalidHedgeFloor` | Hedge floor must be at most 10,000 bps, on a position the account holds |
| 6102 | `InvalidSweepSlippage` | Sweep slippage cap above its maximum |
| 6103 | `SweepNotAllowed` | Sweep refused: healthy at maintenance if fully hedged |
| 6104 | `AccountInRecovery` | Refused while a sweep is open or done |
| 6105 | `NothingToSweepOnMarket` | No position or order on this market |
| 6106 | `TradeAccountNotFlat` | Trading account not flat: sweep its markets first |
| 6107 | `SweepMarketMismatch` | Market accounts do not match the map entry |
| 6108 | `SweepPriceUnavailable` | No fresh price to limit the closing order |
| 6109 | `NothingToSweep` | Swept: nothing left to do |
| 6110 | `WriteOffNotAllowed` | Write-off refused: value can still come back |
| 6111 | `RestoreNotAllowed` | No sweep to restore from |
| 6112 | `LiquidationOutsideOpen` | Liquidation only in OPEN, external pricing |
| 6113 | `LiquidationPriceUnreliable` | Liquidation refused: stale or deviating price |
| 6114 | `LiquidationCorporateAction` | Liquidation refused: corporate action |
| 6115 | `LiquidationAccountHealthy` | Liquidation refused: account healthy |
| 6116 | `LiquidationNotSwept` | Liquidation refused: not swept (no longer raised since the decision of 2 Dec; code reserved) |
| 6117 | `LiquidationAboveCap` | Repay above the liquidation cap (in the logs) |
| 6118 | `LiquidationLowersHealth` | Liquidation would lower health |
| 6119 | `UnwindNotTopLevel` | begin_unwind must be a top-level instruction |
| 6120 | `UnwindEndMissing` | begin_unwind needs the instructions sysvar and a later end_unwind for this account |
| 6121 | `UnwindWithSweep` | begin_unwind refuses a transaction that carries a sweep |
| 6122 | `WriteOffNotTopLevel` | The write-off must be a top-level instruction |
| 6123 | `HedgeAccountNotFlat` | Hedge account holds a position or an order |
| 6124 | `NotMarginOwner` | Signer is not the margin account's owner |

6023 `InvalidOrder` is no longer raised (its only raiser, `hedge_order`, is removed); the code
stays reserved. 6067 is not raised by an instruction: `view_collateral` reports an uncovered instant as the
`CLOCK_UNAVAILABLE` flag (session byte 255) instead of failing. 6068 is raised by `list_asset`,
`refresh_asset` and `view_collateral`.

A failure inside Phoenix or Ember surfaces as that program's error on Vigil's instruction index
(e.g. Phoenix 20484 `MarginInsufficientCollateral`, 37123 `WithdrawDepositCooldownActive`,
`IncorrectAuthority`, `InvalidAccountData` for a wrong arena list; Hawkeye 0x3001 (12289)
`OracleMarkPriceUnavailable` when the hedge account holds a position on a perp whose oracle Phoenix
finds stale: every health evaluation of that account fails then, `rebalance_hedge` included).

## Events

Emitted with Anchor's `emit!` (program log, base64, 8-byte discriminator then Borsh fields).

| Event | Discriminator | Fields |
|---|---|---|
| `PoolInitialized` | `6476ad570cc6fee5` | pool, admin, usdc_mint, phusd_mint (pubkey) |
| `MarginAccountOpened` | `bdfa0da0fdcddbfb` | margin_account, pool, owner, trade_authority, hedge_authority (pubkey) |
| `PhoenixLinked` | `34b8d80cbc4c74e1` | margin_account, trade_trader, hedge_trader, position_authority (pubkey) |
| `PoolSwitchesSet` | `21e97a301f34407e` | pool (pubkey), guarded, deposits_paused, borrowing_paused (bool) |
| `OwnerAllowed` | `9058a5bbbdd4d140` | pool, owner (pubkey) |
| `OwnerRevoked` | `d08ccfaffbd028d6` | pool, owner (pubkey) |
| `AssetListed` | `274061a2bd969602` | pool, asset, mint, token_program (pubkey), decimals (u8) |
| `AssetConfigSet` | `c5bbebafe48a044e` | asset (pubkey), deposits_paused, borrowing_frozen, delisted (bool), cap_raw (u64) |
| `WeightTableSet` | `ada1a764a4ad8c00` | asset (pubkey), risk_params_version (u32), risk_params_hash ([u8; 32]) |
| `RiskParamsUpdated` | `0dc9984d0a20bdf2` | pool (pubkey), risk_params_version (u32), risk_params_hash ([u8; 32]) |
| `EventWindowsSet` | `1b34b54507d351a0` | asset (pubkey), count (u8) |
| `EventWindowsPruned` | `e231162121e71c3e` | asset (pubkey), removed, remaining (u8) |
| `CorporateActionWindowSet` | `cee7c8456a53c7e1` | asset (pubkey), start, end (i64) |
| `CalendarUpdated` | `8ded6af7464a4740` | calendar (pubkey), first_day, last_day (u32), closures, early_closes (u8), revision (u32) |
| `MarginAccountMigrated` | `f41d3d5e810f8ca1` | margin_account (pubkey), layout_version (u8) |
| `CollateralDeposited` | `f43e4d0b87703d60` | margin_account, mint (pubkey), amount, received, position (u64) |
| `CollateralWithdrawn` | `33e0856a4aad4852` | margin_account, mint (pubkey), amount, position (u64) |
| `ValuationGuardsSet` | `f2e9856035f8d260` | asset (pubkey), deviation_limit_bps, band_margin_bps, corporate_action_threshold_bps (u16) |
| `MultiplierRefreshed` | `5210013d79676d96` | asset (pubkey), multiplier (u64), corporate_action_until (i64), corporate_action_multiplier (u64) |
| `Lent` | `167889f600dbb649` | pool, lender (pubkey), amount (u64), shares, position_shares (u128) |
| `Redeemed` | `0e1db7471fa56b26` | pool, lender (pubkey), shares (u128), amount (u64), position_shares (u128) |
| `PoolAccrued` | `7aa66fdfda7a4614` | pool (pubkey), ledger (`Ledger`) |
| `AdminProposed` | `81f9e2e3c7526ef3` | pool, admin, pending_admin (pubkey; default = cancelled) |
| `AdminTransferred` | `ff93b605c7d926b3` | pool, old_admin, new_admin (pubkey) |
| `LendingParamsSet` | `bb6989b2b59db7f5` | pool (pubkey), old, new (`LendingParams`) |
| `Borrowed` | `e1b6f14e2291fde6` | margin_account (pubkey), amount, debt (u64; after, rounded up) |
| `Repaid` | `26f8e70796a4ac17` | margin_account (pubkey), from_trade_account (bool), requested, received, applied, debt (u64; after, rounded up) |
| `WithdrawnFromTrade` | `e1a99a2446b35e48` | margin_account (pubkey), requested, received (u64) |
| `HedgeRebalanced` | `a8451ff66be121ee` | see "Hedging" |
| `HedgeFloorSet` | `003842a15d97f7b7` | margin_account, mint (pubkey), floor_bps (u16) |
| `SweepProgress` | `fcd41d78b2651303` | see "Recovery" |
| `DebtWrittenOff` | `d1026e52c3e0f044` | see "Recovery" |
| `DelegateRestored` | `18389f2dd26dd345` | see "Recovery" |
| `Liquidated` | `e739374b00aaf644` | see "Recovery" |

Removed with the health slice: `TradeFunded` (`83e8236d6ffb4725`), `TradeDefunded`
(`7c5f5ebbdea42edd`). Removed with the hedging slice: `MovedToHedge` (`f200045b40fa9013`),
`MovedFromHedge` (`fbd89493a4d5f036`), `HedgeOrderPlaced` (`d8244fa6b05a1b6e`). Removed with the
recovery slice: `DelegateRevoked` (`0ac8851deecfc17c`).

Accounts: `Pool` (discriminator `f19a6d0411b16dbc`), `MarginAccount` (`85dcadd5b3d32bee`), `Asset`
(`eab4f1fc8be0a008`), `Calendar` (`9df0ba39d593972e`), `Allowed` (`de9ed0cca806d147`); fields in
the IDL, sizes in "Collateral side". `LenderPosition` (`a562f4ccd19e5813`, 89 bytes) is not in the
IDL: layout in "Lender pool".

## Compute units and the limit a client should set

**Borrowing measure [E, 2026-12-03, `vigil.so` 699,008 B].** The floor cap adds a few hundred units to
every health evaluation (one more credit computation on a capped position): on the contract fixtures'
flows `borrow` +261, `view_health` +287, `withdraw_from_trade` +261, `rebalance_hedge` (grow) +1,788,
`sweep` A +279, `liquidate` +280. The tables below were measured before; the recommended limits are
unchanged.

**Order of instructions for the views [E, 2026-12-02, found with the operator tool].** A transaction's
return data is that of the **last** instruction that set it or ran after it: when `view_collateral` or
`view_health` is followed by another instruction, the simulation returns no data. Put the compute-budget
instruction **before** the view, never after, and keep the view last in the transaction.

**Cost of Phoenix's margin view on mainnet [E, 2026-12-02, read-only simulation on 14 real accounts].**
Every instruction that reads health calls Hawkeye `ViewMargin` on the hedge account: about 7.5k compute
units with no position there, 13.5k to 15.6k with one, 19k with two, up to 110k with six. The fixture
figures below include that view at 5k to 10k, so add the difference per call (`rebalance_hedge` makes up
to three calls) when the hedge account holds several positions.

Measured on LiteSVM 0.16 with the mainnet Phoenix binaries on the SDK fixture exchange, binary built
with the committed profile (`opt-level = "z"`), one Vigil instruction per transaction, no
compute-budget instruction; the figure is Vigil's whole invocation, Phoenix and Ember CPIs included
(`tests/g0_local.rs::g0_scenario`, `tests/predeploy.rs`). [E] = executed here, [I] = inferred.

Mainnet state is larger than the fixture: Phoenix's own market order costs 159k to 164k CU on
mainnet against 41k here [E, our read-only mainnet measurements of 1 to 2 Dec 2026 and `docs/g0-local.md`], a withdrawal 42k [E, same measurements]; the GTI
and ATB are 6.6 and 14.5 times the fixture's size, about +0.5k CU per CPI [I]. Each extra arena pair
(one GTI and one ATB arena) costs 2.3k to 3.0k CU here [E]. The limits below cover that with margin. They were [I] until measured on
mainnet; since 4 Dec the receipts of the launch give mainnet's figure for each instruction it sent,
with one position, and none exceeded its limit (`docs/launch-facts.md`, section 3). The client should set `SetComputeUnitLimit` on every transaction (priority fees are paid on
the limit requested, so do not inflate it further).

| Instruction | CU measured (z) | CU at opt-level 3 | Recommended limit |
|---|---|---|---|
| `init_pool` | 45,900 (46,487 with the collateral fields) | 32,239 | 80,000 |
| `open_margin_account` | 40,526 (`docs/g0-local.md`); 38,403 for an allowlisted owner in `tests/collateral.rs` | 30,164 | 70,000 |
| `link_phoenix` | 31,835 | 24,889 | 60,000 |
| `rebalance_hedge` (replaces `move_to_hedge`, `hedge_order`, `move_from_hedge`): see "Hedging" | | | |
| `sweep`, `restore_delegate`, `liquidate` (replace `revoke_delegate`): see "Recovery" | | | |

Ranges are the same instruction in different states (open positions or not). (`fund_trade`,
`defund`, `move_to_hedge`, `move_from_hedge`, `hedge_order` and `revoke_delegate`, measured in
earlier slices, are removed.)

Collateral side, measured the same way (`tests/collateral.rs`, binary of 485,960 B at opt-level
"z"; no opt-level 3 figure). Token CPIs go to the SPL Token and Token-2022 (11.0.0) programs LiteSVM
0.16 ships, with the real mainnet mint accounts; mainnet's Token-2022 build may cost a little more
[I].

| Instruction | CU measured (z) | Recommended limit |
|---|---|---|
| `set_pool_switches` | 8,253 to 8,261 | 20,000 |
| `allow_owner` | 15,205 | 30,000 |
| `revoke_owner` | 9,916 | 20,000 |
| `list_asset` (before the valuation slice; see below) | 27,587 to 29,087 | 50,000 |
| `set_asset_config` | 22,764 to 22,770 | 40,000 |
| `set_weight_table` | 27,073 to 27,775 | 50,000 |
| `set_event_windows` | 23,439 (4 windows) | 40,000 |
| `set_corporate_action_window` | 22,682 to 22,685 | 40,000 |
| `prune_event_windows` | 16,742 | 30,000 |
| `init_calendar` | 30,872 (2025-12 to 2026-11 dates) | 60,000 |
| `replace_calendar` | 29,674 (26 dates) | 60,000 |
| `append_calendar` | 28,840 | 60,000 |
| `deposit_collateral`, first (creates the escrow) | 52,916 to 53,210 (SPL Token); 56,037 to 60,776 (Token-2022) | 100,000 |
| `deposit_collateral`, escrow exists | 41,234 to 43,247 | 80,000 |
| `withdraw_collateral`, no debt | 38,616 to 41,796 | 80,000 |
| `migrate_margin_account` | 12,083 | 30,000 |

Valuation, measured the same way (`tests/valuation.rs`, binary of 537,808 B at opt-level "z", the
real mainnet `PerpAssetMap` (1.62 MB) and real mints). `view_collateral` is a read: simulate it with
a compute-unit limit; eight positions stay under the default 200,000.

| Instruction | CU measured (z) | Recommended limit |
|---|---|---|
| `view_collateral`, 1 position | 43,512 to 55,984 (by session: the clock's boundary search; 47,368 at the fetch instant) | 80,000 |
| `view_collateral`, 4 positions | 100,331 | 150,000 |
| `view_collateral`, 8 positions | 170,533 | 250,000 |
| `refresh_asset` | 18,906 to 19,142 | 40,000 |
| `set_valuation_guards` | 23,775 | 40,000 |
| `list_asset` (now reads the Clock and the multiplier) | 29,341 to 35,343 | 60,000 |

Lender pool, measured the same way (`tests/pool.rs`, binary of 581,664 B at opt-level "z"). Any
accrual over two seconds or more goes through the 256-bit division of `lending::mul_div` (about 11k
CU): `lend` and `redeem` cost that much more whenever time has passed since the last accrual, which
is the usual case on a live pool. An accrual within the same second does no arithmetic.

| Instruction | CU measured (z) | Recommended limit |
|---|---|---|
| `lend`, first (creates the position), nothing to accrue | 31,707 to 34,489 | 80,000 |
| `lend`, position exists, nothing to accrue | 27,063 to 30,063 | 80,000 |
| `lend`, accruing one day | 41,025 | 80,000 |
| `redeem`, nothing to accrue | 30,061 | 80,000 |
| `redeem`, accruing one day | 41,007 | 80,000 |
| `accrue`, one day elapsed | 22,202 | 40,000 |
| `accrue`, same second or clock behind | 11,252 | 40,000 |
| `set_lending_params`, accruing one year | 23,549 | 40,000 |
| `set_lending_params`, nothing to accrue | 12,594 | 40,000 |
| `propose_admin` | 11,033 | 20,000 |
| `accept_admin` | 10,987 | 20,000 |
| `migrate_margin_account`, version 2 to 3 | 13,363 | 30,000 |
| `init_pool` (now writes the lending parameters and reads the Clock) | 48,654 | 80,000 |

Health and borrowing, measured the same way (`tests/health.rs::compute_units_for_one_four_and_eight_positions`,
re-measured on the 639,688 B binary of the hedging slice, opt-level "z": 1k to 12k CU above the
health slice's figures, from the hedge's additions to the health engine (the unfrozen initial
credit, the withdrawable collateral, the focus capture); the short in the hedge account now comes
from `rebalance_hedge` with a 5% floor), on the fixture exchange's map (3 perps, 1.6 MB like
mainnet's), with a short open in the hedge account; positions beyond the first are synthetic legacy
mints listed on the fixture's perps. Mainnet differs in three ways that raise the cost [I]: Hawkeye's
view on mainnet state (our read-only mainnet measurements of 1 to 2 Dec 2026 put `view_bbo` at 171k to 251k CU; `ViewMargin` on mainnet is not
measured), Phoenix's withdraw (42k on mainnet against about 24k here), and the larger GTI and ATB.
The recommended limits keep roughly 1.5x to 2x headroom over the fixture and stay under the
1.4M-CU transaction maximum; revise them once measured on mainnet. Measured on mainnet since, with
one position [E]: `borrow` 148,924 (4 Dec, `borrow-5PnpVtnH…`), `repay` from the trading account
110,991 (7 Dec, `repay-3GiTsh7d…`); four and eight positions have not been measured there.

| Instruction | 1 position | 4 positions | 8 positions | Recommended limit (1 / 4 / 8) |
|---|---|---|---|---|
| `view_health` | 76,003 | 130,677 | 201,543 | 200,000 / 300,000 / 450,000 |
| `view_health` with a session override | 66,320 | 120,991 | 191,853 | as above |
| `borrow` | 139,444 | 191,193 | 258,693 | 300,000 / 400,000 / 550,000 |
| `withdraw_from_trade` | 153,907 | 205,656 | 273,156 | 300,000 / 400,000 / 550,000 |
| `withdraw_collateral`, debt owed | 104,869 | 156,615 | 224,111 | 250,000 / 350,000 / 500,000 |
| `repay` from the wallet | 39,010 | 39,010 | 39,010 | 80,000 |
| `repay` from the trading account | 94,965 | 94,965 | 94,965 | 200,000 |
| Hawkeye `ViewMargin` alone, top level, one short | 10,224 | | | |

Hawkeye's `ViewMargin` inside these instructions: 4,765 to 4,870 CU on a hedge account with no
position, 10,224 with one short (top level) [E, fixture]. `view_health` with eight positions fills
the 1,024-byte return-data maximum exactly.
