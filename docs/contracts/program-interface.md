# Vigil program interface

State of the program on 2026-12-02 (G0 instructions, then the collateral side: registry, calendar,
escrow, allowlist; then valuation: Phoenix's price read on chain, guards, two clocks, corporate
actions, bracketed credit, `view_collateral`; then the lender pool: `lend`, `redeem`, `accrue`,
rate curve, insurance reserve, caps, two-step admin transfer, debt shares in the margin account),
for whoever writes the TypeScript client. Generated from
`docs/contracts/vigil.idl.json` (account order, flags, PDA seeds, arguments, errors, events,
discriminators), then completed by hand where the IDL is silent: who may call, remaining accounts,
the derivations Anchor cannot express, compute units. `tests/idl.rs` rebuilds the IDL from the code
on every `cargo test --workspace` and fails if the committed file differs; it also checks every
instruction's discriminator and account flags against the Anchor-generated client builders.

- Program id: `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY` (spike keypair; replaced before a real deploy).
- Framework: Anchor 1.2.2. Instruction data = 8-byte discriminator + Borsh arguments.
- IDL: `docs/contracts/vigil.idl.json` (Anchor IDL spec 0.1.0), usable with `@coral-xyz/anchor`'s
  `Program`. Regenerate: `VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl`.

## Scaffolding status

The program has no health engine yet. Every instruction that moves pool funds or signs for a user's
Phoenix authority is **admin-only scaffolding**: `fund_trade`, `move_to_hedge`, `move_from_hedge`,
`hedge_order`, `revoke_delegate`, `defund`. Each is replaced by a health-checked, permissionless
counterpart (plan items P08, P09, P10) and removed before the guarded deploy (P14). Build the client
so these six can be dropped without touching the rest. `init_pool`, `open_margin_account` and
`link_phoenix` are meant to stay.

**Interim scaffolding in the collateral side: the condition of `withdraw_collateral`.** Until the
health engine exists (P07), a withdrawal is allowed only when
`margin_account.usdc_defunded >= margin_account.usdc_funded` (every USDC atom advanced to the
trading account has come back; error 6045 `FundingOutstanding` otherwise). The margin account has
no debt field yet, so these two counters are the whole condition. The next slice replaces it by
the health check `C_init + E >= D` after the withdrawal (spec 4.3); the instruction's accounts and
arguments are meant to stay. Known consequence: Phoenix's $0.50 withdrawal fee makes `defund`
return less than was funded, so on mainnet a margin account that was ever funded cannot withdraw
collateral under the interim rule (the fixture has no fee).

**`fund_trade` and `defund` create and repay no debt** (lender pool, 2026-12-02). They move pool
USDC out of and back into the pool's USDC account outside the pool's books: `pool.ledger.cash`
does not change, no debt share is issued. While USDC sits on Phoenix that way, `redeem` is limited
by the USDC actually in the account (see "Lender pool"). The borrowing slice replaces them by
`borrow` and `repay`, which call `lending::add_debt` and `lending::reduce_debt`.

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

Seeds are UTF-8 bytes, keys are 32 raw bytes. `scripts/g0-mainnet/pda-vectors.json` holds test
vectors for the first seven; `tests/pda_vectors.rs` and a Vitest test check both implementations.
The next four (added 2026-12-02) are frozen by `tests/collateral_pda_vectors.rs` (literal addresses
for the mainnet USDC pool under the spike's program id); there is no TypeScript vector for them yet.
The lender position seed (lender pool, 2026-12-02) is frozen from now on; it has no vector yet.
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
header included. Mainnet has one of each today (`num_arenas = 1`). Five instructions take both lists
as **remaining accounts**, after their named accounts, in this order:

```
GTI header, GTI arena 1, ..., GTI arena n, ATB header, ATB arena 1, ..., ATB arena m
```

All writable, none signer. Instructions: `fund_trade`, `move_to_hedge`, `move_from_hedge`,
`hedge_order`, `defund`. (`link_phoenix` and `revoke_delegate` call Phoenix's `DelegateTrader`,
which takes neither list.)

Vigil checks: the first remaining account is the GTI header (else 6026); the ATB list starts at the
first ATB header after it (else 6027); every account is owned by Phoenix (else 6028) and writable
(else 6029). It passes the lists to Phoenix in the order given; Phoenix checks that the arenas are
the ones its headers register, complete and in order (`InvalidAccountData` otherwise, measured with
one and two forged arenas per list). A client must therefore read `num_arenas` from both headers
before building a transaction and append that many accounts per list. Today: two accounts,
`[GTI header, ATB header]`.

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

Creates the caller's margin account (layout version 3: eight empty collateral positions,
`debt_shares = 0`) and the trade authority's PhUSD token account. While `pool.guarded`, the owner's `Allowed` account must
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

### `fund_trade(amount: u64)` — pool admin; scaffolding

Pool USDC → Ember (PhUSD, 1:1) → transit → trade authority's PhUSD → Phoenix `DepositFunds` into the
trading account. `amount` in USDC atoms. Discriminator `ffaf9699b0edbc18`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | | s | must equal `pool.admin` |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]` |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4 | `usdc_mint` | | | recorded |
| 5 | `phusd_mint` | w | | recorded |
| 6 | `usdc_vault` | w | | recorded (`["pool_usdc", pool]`) |
| 7 | `phusd_transit` | w | | recorded (`["pool_phusd", pool]`) |
| 8 | `trade_phusd` | w | | recorded in the margin account |
| 9 | `trade_trader` | w | | recorded at link |
| 10 | `ember_program` | | | fixed |
| 11 | `ember_state` | | | fixed |
| 12 | `ember_vault` | w | | fixed |
| 13 | `phoenix_program` | | | fixed |
| 14 | `phoenix_log_authority` | | | fixed |
| 15 | `phoenix_global_config` | w | | fixed |
| 16 | `phoenix_global_vault` | w | | recorded |
| 17 | `token_program` | | | SPL Token |
| 18.. | GTI list, ATB list | w | | remaining accounts |

Errors: 6000, 6001, 6002, 6003, 6004, 6007, 6020, 6022, 6026 to 6029, plus Phoenix's and Ember's
own. Event: `TradeFunded`.

### `move_to_hedge(amount: u64)` — pool admin; scaffolding

Phoenix `TransferCollateral` trading account → hedge account, signed by the trade authority.
`amount` in PhUSD atoms (= USDC atoms). Discriminator `594cf2ce91bf39ba`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | | s | must equal `pool.admin` |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | | | PDA `["margin", pool, owner]` |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4 | `trade_trader` | w | | recorded at link (source) |
| 5 | `hedge_trader` | w | | recorded at link (destination) |
| 6 | `phoenix_program` | | | fixed |
| 7 | `phoenix_log_authority` | | | fixed |
| 8 | `phoenix_global_config` | | | fixed |
| 9 | `perp_asset_map` | | | recorded |
| 10.. | GTI list, ATB list | w | | remaining accounts |

Errors: 6000, 6002, 6003, 6004, 6007, 6026 to 6029, plus Phoenix's (e.g. 20484
`MarginInsufficientCollateral`; 37123 deposit cooldown, 0 slots on mainnet). Event: `MovedToHedge`.

### `move_from_hedge(amount: u64)` — pool admin; scaffolding (new)

Phoenix `TransferCollateral` hedge account → trading account, signed by the hedge authority. The
only way back for hedge collateral: only the trading account can be withdrawn to the pool. A
transfer does not start Phoenix's deposit cooldown on either account (measured on the fixture).
Discriminator `d4f1291f6b6b9869`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | | s | must equal `pool.admin` |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | | | PDA `["margin", pool, owner]` |
| 3 | `hedge_authority` | | | PDA `["hedge", pool, owner]` |
| 4 | `hedge_trader` | w | | recorded at link (source) |
| 5 | `trade_trader` | w | | recorded at link (destination) |
| 6 | `phoenix_program` | | | fixed |
| 7 | `phoenix_log_authority` | | | fixed |
| 8 | `phoenix_global_config` | | | fixed |
| 9 | `perp_asset_map` | | | recorded |
| 10.. | GTI list, ATB list | w | | remaining accounts |

Errors: as `move_to_hedge`. Event: `MovedFromHedge`.

### `hedge_order(side: OrderSide, base_lots: u64, limit_price_ticks: u64, min_base_lots_to_fill: u64, reduce_only: bool)` — pool admin; scaffolding

An immediate-or-cancel order on the hedge account, signed by the hedge authority, always with a
limit price. `OrderSide` is a Borsh enum: `Bid` = 0, `Ask` = 1. Requires `base_lots > 0`,
`limit_price_ticks > 0`, `min_base_lots_to_fill <= base_lots` (else 6023). Discriminator
`d839a5121b66e1b6`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | | s | must equal `pool.admin` |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | | | PDA `["margin", pool, owner]` |
| 3 | `hedge_authority` | | | PDA `["hedge", pool, owner]` |
| 4 | `hedge_trader` | w | | recorded at link |
| 5 | `phoenix_program` | | | fixed |
| 6 | `phoenix_log_authority` | | | fixed |
| 7 | `phoenix_global_config` | w | | fixed |
| 8 | `perp_asset_map` | w | | recorded |
| 9 | `orderbook` | w | | owned by Phoenix (market not yet bound to an asset) |
| 10 | `spline_collection` | w | | owned by Phoenix; Phoenix checks it against the orderbook |
| 11.. | GTI list, ATB list | w | | remaining accounts |

Errors: 6002, 6003, 6004, 6007, 6023, 6026 to 6029, plus Phoenix's. Event: `HedgeOrderPlaced`.

### `revoke_delegate()` — pool admin; scaffolding

Phoenix `DelegateTrader` with the trade authority itself: the owner loses position authority over
the trading account. Discriminator `8e42627e663c5ca3`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | | s | must equal `pool.admin` |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | | | PDA `["margin", pool, owner]` |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4 | `trade_trader` | w | | recorded at link |
| 5 | `phoenix_program` | | | fixed |
| 6 | `phoenix_log_authority` | | | fixed |
| 7 | `phoenix_global_config` | | | fixed |

Errors: 6002, 6004, 6007, 6019. Event: `DelegateRevoked`.

### `defund(amount: u64)` — pool admin; scaffolding

Phoenix `WithdrawFunds` from the trading account → trade authority's PhUSD → transit → Ember → pool
USDC. Accounts for what arrives, not for `amount` (Phoenix's withdrawal fee). Refuses a withdrawal
Phoenix queues instead of paying (6021). Discriminator `40b910c86d613464`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `admin` | | s | must equal `pool.admin` |
| 1 | `pool` | w | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]` |
| 3 | `trade_authority` | | | PDA `["trade", pool, owner]` |
| 4 | `usdc_mint` | | | recorded |
| 5 | `phusd_mint` | w | | recorded |
| 6 | `usdc_vault` | w | | recorded |
| 7 | `phusd_transit` | w | | recorded |
| 8 | `trade_phusd` | w | | recorded in the margin account |
| 9 | `trade_trader` | w | | recorded at link |
| 10 | `ember_program` | | | fixed |
| 11 | `ember_state` | | | fixed |
| 12 | `ember_vault` | w | | fixed |
| 13 | `phoenix_program` | | | fixed |
| 14 | `phoenix_log_authority` | | | fixed |
| 15 | `phoenix_global_config` | w | | fixed |
| 16 | `perp_asset_map` | w | | recorded |
| 17 | `phoenix_global_vault` | w | | recorded |
| 18 | `withdraw_queue` | w | | recorded |
| 19 | `token_program` | | | SPL Token |
| 20.. | GTI list, ATB list | w | | remaining accounts |

Errors: 6000, 6001, 6002, 6003, 6004, 6007, 6020, 6021, 6022, 6026 to 6029, plus Phoenix's and
Ember's. Event: `TradeDefunded`.

## Collateral side (2026-12-02): registry, calendar, escrow, allowlist

Plan items P02 (registry), P04 (escrow), P06 (exit clock only) and the allowlist of P14. No price is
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
| `Pool` | `f19a6d0411b16dbc` | 468 (322 before the lender pool) | as above, then (lender pool, appended) `pending_admin: pubkey, lending: LendingParams, ledger: Ledger` |
| `MarginAccount` | `85dcadd5b3d32bee` | 526 (version 3); 510 (version 2); 189 (version 1) | G0 fields, then `layout_version: u8` (3), `positions: [CollateralPosition { mint, amount }; 8]` (empty slot: default mint, 0), then (version 3) `debt_shares: u128` |
| `Asset` | `eab4f1fc8be0a008` | 508 (478 before the valuation slice) | `pool, mint, token_program, decimals, class, issuer_id: u16, valuation, perp, status, cap_raw, total_escrowed_raw, params_version: u32, weights, event_windows: [TimeWindow; 8], event_window_count: u8, corporate_action: TimeWindow, bump`, then (valuation, appended) `last_multiplier: u64, corporate_action_until: i64, corporate_action_multiplier: u64, deviation_limit_bps: u16, band_margin_bps: u16, corporate_action_threshold_bps: u16` |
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
`WeightPair { initial: u16, maintenance: u16 }`. **Size tiers are brackets** (valuation slice, spec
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
| `set_weight_table` | `dfc9e8efd368d45b` | `table: WeightTable, risk_params_version: u32, risk_params_hash: [u8; 32]` | invariants below; version ≥ 1 and ≥ `pool.risk_params_version`; a higher version replaces the pool's version and hash (`RiskParamsUpdated`), the same version requires the same hash; `asset.params_version` = version | 6002, 6003, 6050 to 6056 | `WeightTableSet` (+ `RiskParamsUpdated`) |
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
creation. The position records what reached the escrow (the escrow's balance difference).
Discriminator `9c838e7492f7a278`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `owner` | w | s | payer of the escrow's rent on first deposit |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `margin_account` | w | | PDA `["margin", pool, owner]`, layout version 3 |
| 3 | `allowed` | | | PDA `["allowed", pool, owner]`; may not exist; read only while `pool.guarded` |
| 4 | `asset` | w | | PDA `["asset", pool, mint]`; may not exist (then 6030) |
| 5 | `mint` | | | the asset's mint |
| 6 | `source` | w | | the owner's token account of `mint` (checked by the token program) |
| 7 | `escrow` | w | | PDA `["escrow", margin_account, mint]`, created on first deposit |
| 8 | `token_program` | | | must equal `asset.token_program` |
| 9 | `system_program` | | | System |

Checks, in order: `amount > 0` (6000); pool deposits not paused (6033); allowlisted if guarded
(6034); margin layout version 3 (6047; a version 1 or 2 account fails earlier with Anchor 3003
`AccountDidNotDeserialize`: call `migrate_margin_account`); asset listed (6030), not delisted
(6032), deposits not paused (6031); `total_escrowed_raw + amount ≤ cap_raw` (6042); token program
(6036); mint owned by the asset's token program (6035), parses (6037), no transfer-hook program
(6038), not paused (6039); a free position slot, 8 mints at most (6043); escrow is the margin
account's token account of the mint (6041) and not frozen (6040). Token-program errors pass through
(e.g. insufficient funds). Event: `CollateralDeposited`.

### `withdraw_collateral(amount: u64)` — the margin account's owner

`transfer_checked` of `amount` raw units from the escrow back to a token account of the owner,
signed by the margin account PDA. Never blocked by the allowlist, the pool's switches or the
asset's status. **Interim condition** (see "Scaffolding status"): `usdc_defunded >= usdc_funded`.
A position that reaches 0 frees its slot; the escrow account stays open. Discriminator
`7387a86a8bd68a96`.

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

Checks, in order: `amount > 0` (6000); layout version 3 (6047); interim funding condition (6045);
a position of the mint holding at least `amount` (6044); destination (6046); escrow valid (6041),
not frozen (6040). Errors also 6003, 6030 (`asset.mint` ≠ `mint`), 6036, Anchor 2006 if signed by
another wallet. Event: `CollateralWithdrawn`.

### `migrate_margin_account()` — anyone

Reallocates a version 1 margin account (the G0 layout, 189 bytes) or a version 2 one (collateral
side, 510 bytes, recognised by its length and its layout byte, 2) to version 3 (526 bytes): the
payer tops up the rent, every existing byte is kept except the layout byte (now 3), the added
bytes are zero (version 1: empty positions; both: `debt_shares = 0`). Discriminator
`707996058631057d`.

| # | Account | w | s | Derivation / rule |
|---|---|---|---|---|
| 0 | `payer` | w | s | pays the added rent |
| 1 | `pool` | | | PDA `["pool", usdc_mint]` |
| 2 | `owner` | | | any key: the margin account's owner |
| 3 | `margin_account` | w | | PDA `["margin", pool, owner]`; owned by Vigil, 189 bytes, or 510 bytes with layout byte 2, `MarginAccount` discriminator, pool and owner fields matching |

Errors: 6048 (already version 3), 6049 (anything else; its message still says "version 1": error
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

Plan items P05 (gate G2) and the two clocks and `CORPORATE_ACTION` of P06. Rules in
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
| 1 | `margin_account` | | | PDA `["margin", pool, margin_account.owner]`, `margin_account.pool` = pool, layout version 3 (6047) |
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

Plan item P01 (gate G4, "pool invariants"). Rules in `programs/vigil/src/lending.rs` (plain
functions, unit and property tests in `lending/tests.rs`), instructions in
`instructions/lender.rs` and `instructions/pool_admin.rs`; receipt `docs/pool.md`. One new PDA:
the lender position `["lender", pool, owner]` (frozen from now on).

### Units and the books

All amounts are USDC atoms (micro-USDC, `u64` on the wire). `WAD` = 10^18.

| Field (`pool.ledger`, type `Ledger`) | Type | Meaning |
|---|---|---|
| `cash` | u64 | USDC the books hold in the pool's USDC account: lent in − redeemed − borrowed + repaid. A direct transfer to the account (a donation) is **not** counted; `fund_trade` / `defund` do not touch it |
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
max_total_debt: u64, max_debt_per_account: u64 }`.

| Bound (checked by `set_lending_params`) | Error |
|---|---|
| `1 ≤ kink_utilisation_bps ≤ 9,999` | 6074 |
| `base + slope_below + slope_above ≤ 10,000` bps per year (the rate at 100% utilisation) | 6074 |
| `reserve_factor_bps ≤ 10,000` | 6075 |
| each cap ≤ 10,000,000 USDC (`CAP_LIMIT` = 10^13 atoms) | 6076 |

Launch values (`init_pool`): base 200, below 1,000, kink 8,000, above 6,000 (2% at 0, 12% at the
kink, 72% at 100%), reserve factor 1,000, `max_total_lent` 200 USDC, `max_total_debt` 0,
`max_debt_per_account` 0 (no borrowing until the admin sets them).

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

`MarginAccount.debt_shares: u128` (layout version 3). Nothing in this slice issues debt:
`fund_trade` and `defund` are unchanged and outside the books. The next slice calls, after its own
checks (allowlist, asset freezes, health), on `Pool` (all in `crate::lending`; each accrues first;
errors are `VigilError`, converted by `?`):

| Function | Returns | Rule |
|---|---|---|
| `Pool::add_debt(&mut self, &mut MarginAccount, amount: u64, now: i64)` | debt shares issued (u128) | refused while `borrowing_paused` (6083), with `amount = 0` (6000), without the cash (`amount > ledger.cash`, 6081), above either debt cap (6084, 6085); books `cash −= amount`. The caller moves the USDC |
| `Pool::reduce_debt(&mut self, &mut MarginAccount, amount: u64, now: i64)` | atoms applied (u64, ≤ `amount`) | never refused for paying too much (capped at the debt rounded up), for a pause or a cap; 0 for `amount = 0` or no debt; books `cash += applied`. The caller must pass what actually reached the pool (Phoenix's withdrawal fee is the borrower's, spec 4.2) |
| `Pool::debt_of(&self, &MarginAccount, now: i64)` | debt in atoms, rounded up (u128) | accrues on a copy: writes nothing |
| `Pool::write_off_debt(&mut self, &mut MarginAccount, now: i64)` | `Loss { debt_scaled, absorbed_scaled, socialised_scaled }` | for the liquidation slice, after it has applied what it recovered with `reduce_debt`: removes every share of the account; the reserve absorbs first; the rest lowers the lenders' assets (the share price). No instruction exposes it yet |
| `lending::lend`, `redeem`, `accrue`, `share_value`, `borrow_rate`, `mul_div` | | the same rules on a bare `Ledger` |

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
| 6045 | `FundingOutstanding` | USDC advanced to Phoenix has not all come back: withdrawal blocked |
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

6067 is not raised by an instruction: `view_collateral` reports an uncovered instant as the
`CLOCK_UNAVAILABLE` flag (session byte 255) instead of failing. 6068 is raised by `list_asset`,
`refresh_asset` and `view_collateral`.

A failure inside Phoenix or Ember surfaces as that program's error on Vigil's instruction index
(e.g. Phoenix 20484 `MarginInsufficientCollateral`, 37123 `WithdrawDepositCooldownActive`,
`IncorrectAuthority`, `InvalidAccountData` for a wrong arena list).

## Events

Emitted with Anchor's `emit!` (program log, base64, 8-byte discriminator then Borsh fields).

| Event | Discriminator | Fields |
|---|---|---|
| `PoolInitialized` | `6476ad570cc6fee5` | pool, admin, usdc_mint, phusd_mint (pubkey) |
| `MarginAccountOpened` | `bdfa0da0fdcddbfb` | margin_account, pool, owner, trade_authority, hedge_authority (pubkey) |
| `PhoenixLinked` | `34b8d80cbc4c74e1` | margin_account, trade_trader, hedge_trader, position_authority (pubkey) |
| `TradeFunded` | `83e8236d6ffb4725` | margin_account (pubkey), usdc_amount (u64) |
| `MovedToHedge` | `f200045b40fa9013` | margin_account (pubkey), amount (u64) |
| `MovedFromHedge` | `fbd89493a4d5f036` | margin_account (pubkey), amount (u64) |
| `HedgeOrderPlaced` | `d8244fa6b05a1b6e` | margin_account, orderbook (pubkey), is_ask (bool), base_lots, limit_price_ticks (u64), reduce_only (bool) |
| `DelegateRevoked` | `0ac8851deecfc17c` | margin_account, trade_trader (pubkey) |
| `TradeDefunded` | `7c5f5ebbdea42edd` | margin_account (pubkey), requested, usdc_received (u64) |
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

Accounts: `Pool` (discriminator `f19a6d0411b16dbc`), `MarginAccount` (`85dcadd5b3d32bee`), `Asset`
(`eab4f1fc8be0a008`), `Calendar` (`9df0ba39d593972e`), `Allowed` (`de9ed0cca806d147`); fields in
the IDL, sizes in "Collateral side". `LenderPosition` (`a562f4ccd19e5813`, 89 bytes) is not in the
IDL: layout in "Lender pool".

## Compute units and the limit a client should set

Measured on LiteSVM 0.16 with the mainnet Phoenix binaries on the SDK fixture exchange, binary built
with the committed profile (`opt-level = "z"`), one Vigil instruction per transaction, no
compute-budget instruction; the figure is Vigil's whole invocation, Phoenix and Ember CPIs included
(`tests/g0_local.rs::g0_scenario`, `tests/predeploy.rs`). [E] = executed here, [I] = inferred.

Mainnet state is larger than the fixture: Phoenix's own market order costs 159k to 164k CU on
mainnet against 41k here [E, wave 2 and `docs/g0-local.md`], a withdrawal 42k [E, wave 2]; the GTI
and ATB are 6.6 and 14.5 times the fixture's size, about +0.5k CU per CPI [I]. Each extra arena pair
(one GTI and one ATB arena) costs 2.3k to 3.0k CU here [E]. The limits below cover that with margin. They are [I] until measured on
mainnet; the client should set `SetComputeUnitLimit` on every transaction (priority fees are paid on
the limit requested, so do not inflate it further).

| Instruction | CU measured (z) | CU at opt-level 3 | Recommended limit |
|---|---|---|---|
| `init_pool` | 45,900 (46,487 with the collateral fields) | 32,239 | 80,000 |
| `open_margin_account` | 40,526 (G0); 38,403 for an allowlisted owner in `tests/collateral.rs` | 30,164 | 70,000 |
| `link_phoenix` | 31,835 | 24,889 | 60,000 |
| `fund_trade` | 62,726 | 48,629 | 150,000 |
| `move_to_hedge` | 43,406 to 50,619 | 36,531 to 43,744 | 150,000 |
| `move_from_hedge` | 43,425 to 50,671 | 36,510 to 43,756 | 150,000 |
| `hedge_order` | 74,158 to 77,674 | 66,171 to 69,687 | 300,000 (mainnet near 200k [I]) |
| `revoke_delegate` | 22,770 | 17,532 | 50,000 |
| `defund` | 86,447 to 86,470 | 71,224 to 71,247 | 200,000 |

Ranges are the same instruction in different states (open positions or not). With one overflow
arena per list (forged on the fixture): `fund_trade` 65,058, `move_to_hedge` 46,321, `hedge_order`
77,134, `move_from_hedge` 53,586, `defund` 89,424; with two: 67,423, 49,239, 80,126, 56,504, 92,410
[E, z].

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
| `withdraw_collateral` | 38,616 to 41,796 | 80,000 |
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
