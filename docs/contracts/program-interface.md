# Vigil program interface

State of the program on 2026-12-02, for whoever writes the TypeScript client. Generated from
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

Seeds are UTF-8 bytes, keys are 32 raw bytes. `scripts/g0-mainnet/pda-vectors.json` holds test
vectors for all of them; `tests/pda_vectors.rs` and a Vitest test check both implementations.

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
deployed `--final` (no upgrade authority) can never create a pool. Discriminator `74e9c7cc739fab24`.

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

### `open_margin_account()` — any wallet, once per pool

Creates the caller's margin account and the trade authority's PhUSD token account. Discriminator
`fb3636e9b47dcb6b`.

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

Errors: 6003. Event: `MarginAccountOpened`.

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

Accounts: `Pool` (discriminator `f19a6d0411b16dbc`), `MarginAccount` (`85dcadd5b3d32bee`); fields in
the IDL.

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
| `init_pool` | 45,900 | 32,239 | 80,000 |
| `open_margin_account` | 40,526 | 30,164 | 70,000 |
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
