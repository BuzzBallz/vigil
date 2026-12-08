# The guarded launch rehearsed on a snapshot of mainnet's state

Receipt of 2026-12-03, about 16:30 Paris. The guarded launch of `scripts/mainnet/GUARDED-LAUNCH.md`
(sections 4 to 7) ran through the operator tool's own command functions on **LiteSVM loaded with a
read-only copy of mainnet's accounts**, taken at one slot during the US cash session. **Nothing
was deployed, signed or sent to any cluster. Nothing here ran on mainnet: it ran on a copy of
mainnet's state, on a test runtime.** The program binary is the one approved for deploy,
`target/deploy/vigil.so`, 713,016 bytes, SHA-256 `82aa7a9d…de98e13`, unchanged by this work.
Labels: [E] executed here, [R] read on a primary source, [I] inferred, [A] assumption, [D]
decision.

**Since then [E].** That binary was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`, the
bytes equal to the local build), and the launch ran there at size (b) below: 12 USDC lent,
0.02619886 TSLAx deposited, 4 USDC borrowed, a 50% floor. On mainnet the hedge was opened on 4 Dec
and released on 7 Dec, not in the same instant as here, and the exit added a staged liquidation by
the bot and one sell to repay. Every step has a receipt; the figures of record are in
`docs/launch-facts.md` (sections 3 and 4), not in the tables of this page.

Code: `tools/vigil-cli/src/snapshot.rs` and `src/bin/vigil_snapshot.rs` (the snapshot),
`tools/vigil-cli/tests/support/mainnet.rs` (the world and the tool's cluster over it),
`tools/vigil-cli/tests/mainnet_rehearsal.rs` (6 tests). Snapshot:
`tests/fixtures/mainnet-state/20261203T152838Z/`.

```bash
cargo test -p vigil-cli --test mainnet_rehearsal -- --nocapture --test-threads 1
```

## Answer

- **Size (a), the agreed launch** (25 USDC lent, $25 of TSLAx, 10 borrowed, 25% floor): **every
  step accepted** on mainnet's state; the wallet's USDC, TSLAx and SOL reconcile to the atom and
  the lamport [E].
- **Size (b), a wallet of about 25 USDC in all** (12 lent, $11 of TSLAx, 4 borrowed, 50% floor):
  **every step accepted**, same reconciliation [E].
- `liquidate` (trim requested), `sweep` (A, B, C) and `view_health` through the tool's reads ran
  on the same state after the borrow [E].
- **No defect of the program was found** [E]. One defect of the tool was found and fixed
  (`liquidate` with the trim, below). Two defects of the rehearsal's own setup were found and fixed
  (a sysvar and the way program binaries were stored).
- **Phoenix has been upgraded since the dumps every other test runs on**: mainnet's Eternal and
  Flight binaries are not the 2026-12-01 dumps of `tests/fixtures/phoenix-mainnet` [E]. The launch
  passes on mainnet's current build; the rest of the suite still ran on the old one when this
  rehearsal was written.
- **Follow-up the same day [E]: the pinned dumps were refreshed to the builds of this snapshot and
  the whole suite re-run on them.** 345 tests pass. Of everything the contract fixtures record
  (instruction bytes, account lists, account snapshots, compute units), only eight compute-unit
  figures moved: six fell (by 470 to 4,742 units) and two rose (by 1 and 7). The sections below
  describe the state before that refresh where they mention the 2026-12-01 dumps.

## The snapshot

Taken by `vigil-snapshot` on 2026-12-03 at 15:28:45 UTC (10:28 New York, Thursday, `OPEN`) [E].

| Item              | Value                                                                                          |
| ----------------- | ---------------------------------------------------------------------------------------------- |
| State slot        | **477,021,309**: the 43 accounts of the launch in one `getMultipleAccounts` call at that slot  |
| Block time        | 1,796,311,719 (15:28:39 UTC); the Clock sysvar of the same call holds the same time, epoch 1104 |
| Accounts listed   | 43: 25 exist on mainnet, 18 do not (Vigil's PDAs, the program, the owner's token accounts)     |
| Programs hashed   | 9: the 5 Phoenix programs, SPL Token, Token-2022, Associated Token Account, Address Lookup Table |
| Feature gates     | 285 queried (the runtime's known list), 255 active on mainnet                                  |
| RPC calls         | 16, all read-only, each with its context slot in `manifest.json`                               |
| On disk           | 1,324,589 bytes: 19 gzipped accounts (136 KB), 6 gzipped program binaries (1.19 MB), manifest  |

The account list is not written by hand [D]: it is the union of every account named by the
launch's instructions, built with the builders the tool sends (`vigil_ix`) for the owner, TSLAx
and its perp (`snapshot::launch_accounts`), plus the Clock, Rent and LastRestartSlot sysvars. The
accounts that exist:

| Account                        | Address                                        | Bytes     |
| ------------------------------ | ---------------------------------------------- | --------- |
| Phoenix global config          | `2zskx2iyCvb6Stg7RBZkt1f6MrF4dpYtMG3yMvKwqtUZ` | 2,560     |
| Phoenix perp asset map         | `2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC` | 1,622,064 |
| Phoenix withdraw queue         | `3c3NTwpg7yW91FxijkHBXwVH1xUifun3Z8TC5eW5Si3K` | 213,136   |
| Phoenix GTI header             | `HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK` | 28,704    |
| Phoenix ATB header             | `2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok` | 85,632    |
| Phoenix TSLA orderbook         | `9ZKCwuQDRYkxoMhwk8aiKfYmUYfymdtnYhprf995JmD2` | 1,185,216 |
| Phoenix TSLA spline collection | `2QmJ5bTxadZm9o9vGt5PTU6ho9u3yz5d5xCM5VsSuQeH` | 9,464     |
| Phoenix global vault           | `csZXgw2G58hbiWc9ndxaxrQVYVvqdXgQzYLuznEzHJu` | 165       |
| Ember state                    | `6ur7v6AXNpnHeEb6xuk7PyezvZ1i5GrgYyWZkNCpzbRz` | 136       |
| Ember vault                    | `FKcEb4TdPDTRuMnQDpSEPQBcrm15S73xiUD6Qf8ZLUkq` | 165       |
| USDC mint                      | `EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v` | 82        |
| PhUSD mint                     | `PhUsd11YkbjSaWjFncfAAmatntsjx3MgDR9B6g1ks3A`  | 82        |
| TSLAx mint (Token-2022)        | `XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB`  | 678       |
| owner's Phoenix trading acct   | `DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH` | 5,360     |
| owner's Phoenix hedge acct     | `8jyybo8g6tpW7d7KYwGCyxWFHuSsPc9rsfjGd3R3kr2f` | 5,360     |
| owner (wallet)                 | `XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM`  | 0         |
| Clock, Rent, LastRestartSlot   | sysvars                                        | 40, 17, 8 |
| 6 program accounts             | Phoenix, Ember, Hawkeye, SPL Token, Token-2022, System | (loaded from binaries) |

Hawkeye has no state account: `ViewMargin` reads Phoenix's global config, the GTI and ATB, the
perp asset map and the trader account [R, `crates/phoenix-cpi/src/hawkeye.rs`]. The oracles are not
separate accounts: their five writes live in the TSLA entry of the perp asset map [R,
`crates/phoenix-cpi/src/perp_asset_map.rs`].

### The programs: what mainnet ran, against what the tests load

Hashes are SHA-256 of the ELF with its trailing zeros removed [E,
`the_world_runs_the_program_builds_mainnet_ran_at_the_snapshot`]:

| Program            | Mainnet at the snapshot | Pinned dump 2026-12-01 | LiteSVM 0.16 bundled | Loaded by the world |
| ------------------ | ----------------------- | ---------------------- | -------------------- | ------------------- |
| Phoenix Eternal    | `caa760d8…` 3,418,769 B | `3f47ff96…` **differs** | none                 | mainnet's           |
| Phoenix Ember      | `d3d674dd…`             | same                   | none                 | the dump (same)     |
| Phoenix Hawkeye    | `2c03c2d5…`             | same                   | none                 | the dump (same)     |
| Phoenix Flight     | `e41dd88d…` 270,777 B   | `3036a326…` **differs** | none                 | mainnet's           |
| Phoenix Flicker    | `dd2642ff…`             | same                   | none                 | the dump (same)     |
| SPL Token          | `435df1e7…` 108,585 B   |                        | `ff345023…` differs  | mainnet's           |
| Token-2022         | `5e888b29…` 611,041 B   |                        | `abb3182e…` differs  | mainnet's           |
| Associated Token   | `e93ab1ff…`             |                        | same                 | mainnet's (same)    |
| Address Lookup Tbl | `35a9a482…`             |                        | same                 | mainnet's (same)    |

The world loads mainnet's binary whenever it differs, and the test asserts, program by program,
that the ELF the world executes hashes to mainnet's, with a negative control (the pinned Eternal
dump is not it) [E].

### The world

`support::mainnet::MainnetWorld::load` [E]:

- LiteSVM 0.16 with **mainnet's 255 active feature gates** at their activation slots (not
  LiteSVM's own list), its builtins, then the programs above, then Vigil's binary at
  `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY` with the owner as upgrade authority.
- Every snapshot account set byte for byte, the Clock last: slot 477,021,309, mainnet's time; Rent
  is mainnet's (5,080 lamports a byte, threshold 1.0); LastRestartSlot is mainnet's (246,464,040).
- Signature verification off: transactions are "signed" by the owner's real address through
  `AddressOnlySigner`, which holds no key (a digest of the message stands in for the signature).
  No key file was read.
- The cluster answers a localnet genesis hash (`SOLANA_CLUSTER=localnet:…`, the tool's own mode for
  a cluster with mainnet's accounts), so no receipt can be taken for mainnet's [D]. Every
  transaction is held to the 1,232-byte packet limit before it is simulated or sent.
- The owner's USDC and TSLAx accounts were created by the real Associated Token Account program,
  paid by the owner, then their amounts written (he holds neither token today); then the wallet's
  SOL set to the runbook's **0.03 SOL** [D].
- **Nothing advanced the clock** [D]: no step needed time to pass (Phoenix's deposit cooldown on
  mainnet is 0 slots [E, the global config]); every step ran at the snapshot's slot, so every
  oracle write was as fresh as on mainnet at that instant. **No byte of any snapshot account was
  rewritten** by the world: no price, no market parameter, no trader account, no oracle slot.
- Vigil's lookup table of 5.4 was put in as bytes (the 37 addresses `lut` computes, authority the
  owner, extended one slot before), and its rent and two fees, 6,959,440 lamports, were taken from
  the wallet as `lut --send` would [D].

## What ran

### Per step, both sizes

Compute units consumed against the limit the tool set, wire size and version, from the tool's own
simulation and send [E]. Every row of (a) and (b) was **accepted**, except the dry run of 6.3,
whose refusal is the expected answer (nothing to rebalance).

| §   | Command (a)                          | CU (a) / limit    | Bytes, version | Command (b)       | CU (b) / limit    | Balance changes (a)                                              |
| --- | ------------------------------------ | ----------------- | -------------- | ----------------- | ----------------- | ---------------------------------------------------------------- |
| 4.1 | `init-pool`                          | 47,562 / 80,000   | 582 legacy     | same              | 47,562 / 80,000   | SOL −6,029,880                                                   |
| 4.2 | `set-lending` 25 / 11 / 11           | 13,195 / 40,000   | 289 legacy     | 12 / 5.5 / 5.5    | 13,195 / 40,000   | SOL −5,000                                                       |
| 4.3 | `init-calendar`                      | 39,914 / 60,000   | 385 legacy     | same              | 39,914 / 60,000   | SOL −2,235,120                                                   |
| 4.4 | `list-asset TSLAx --cap 0.059`       | 38,317 / 60,000   | 434 legacy     | `--cap 0.026`     | 38,317 / 60,000   | SOL −3,367,960                                                   |
| 4.4 | `set-weights TSLAx`                  | 33,503 / 50,000   | 443 legacy     | same              | 33,503 / 50,000   | SOL −5,000                                                       |
| 4.5 | `allow <WALLET>`                     | 16,382 / 30,000   | 349 legacy     | same              | 16,382 / 30,000   | SOL −1,026,080                                                   |
| 4.6 | `lend 25`                            | 33,228 / 80,000   | 490 legacy     | `lend 12`         | 33,228 / 80,000   | SOL −1,107,360; wallet USDC −25,000,000; vault +25,000,000        |
| 5.1 | `open-account`                       | 48,655 / 70,000   | 515 legacy     | same              | 48,655 / 70,000   | SOL −4,902,120                                                   |
| 5.2 | `link-phoenix`                       | 45,470 / 60,000   | 515 legacy     | same              | 45,470 / 60,000   | SOL −5,000                                                       |
| 5.3 | `deposit TSLAx 0.05871302`           | 70,048 / 100,000  | 523 legacy     | `0.02583373`      | 70,048 / 100,000  | SOL −1,544,240; TSLAx −5,871,302 raw into the escrow             |
| 5.4 | lookup table (bytes, as `lut`)       | not a tool command |               | same              |                   | SOL −6,959,440                                                   |
| 5.5 | `borrow 10`                          | 138,006 / 300,000 | 1,118 legacy   | `borrow 4`        | 137,961 / 300,000 | SOL −5,000; vault −10,000,000                                    |
| 5.6 | `trade TSLA buy 2 --limit-usd 430.06` | 84,947 / 330,000 | 540 legacy     | same              | 84,947 / 330,000  | SOL −5,000                                                       |
| 6.1 | `set-hedge-floor TSLAx 2500`         | 53,557 / 100,000  | 418 legacy     | `5000`            | 53,561 / 100,000  | SOL −5,000                                                       |
| 6.2 | `rebalance-hedge` (open)             | 331,458 / 750,000 | **318 v0**     | same              | 331,463 / 750,000 | SOL −1,493,440; vault −627,204                                   |
| 6.3 | `rebalance-hedge` dry run            | 117,827 / 750,000 | 318 v0         | same              | 117,825 / 750,000 | refused 6096 `NothingToRebalance`, as expected                   |
| 6.4 | `set-hedge-floor TSLAx 0`            | 29,143 / 100,000  | 418 legacy     | same              | 29,143 / 100,000  | SOL −5,000                                                       |
| 6.4 | `rebalance-hedge` (release)          | 363,735 / 750,000 | **318 v0**     | same              | 363,790 / 750,000 | SOL −5,000; vault +620,333                                       |
| 7.1 | `trade TSLA sell 2 --limit-usd 421.54 --reduce-only` | 83,991 / 330,000 | 540 legacy | same     | 83,991 / 330,000  | SOL −5,000                                                       |
| 7.2 | `repay 9 --from trade`               | 91,800 / 200,000  | 1,085 legacy   | `repay 3`         | 91,800 / 200,000  | SOL −5,000; vault +9,000,000                                     |
| 7.2 | `repay all`                          | 37,031 / 80,000   | 1,019 legacy   | same              | 37,031 / 80,000   | SOL −5,000; wallet USDC −1,006,871; vault +1,006,871             |
| 7.3 | `withdraw-cash all`                  | 149,322 / 300,000 | 1,150 legacy   | same              | 149,326 / 300,000 | SOL −5,000; wallet USDC +999,083                                 |
| 7.4 | `withdraw TSLAx all`                 | 48,510 / 80,000   | 655 legacy     | same              | 48,510 / 80,000   | SOL −5,000; TSLAx +5,871,302 raw                                 |
| 7.6 | `redeem all`                         | 28,797 / 80,000   | 498 legacy     | same              | 28,797 / 80,000   | SOL −5,000; wallet USDC +25,000,000; vault −25,000,000           |
| 7.7 | `revoke <WALLET>`                    | 11,092 / 20,000   | 284 legacy     | same              | 11,092 / 20,000   | SOL +1,016,080                                                   |

The highest share of a limit is 6.4's release, 363,735 of 750,000 (48%) [E]. The three
`rebalance-hedge` went as v0 through the table, every other transaction stayed legacy; the
largest legacy one is `withdraw-cash`, 1,150 bytes [E].

### What the launch did, in figures

| Figure                                   | (a)                          | (b)                        |
| ---------------------------------------- | ---------------------------- | -------------------------- |
| TSLA mark = Phoenix's median oracle      | $425.80                      | $425.80                    |
| TSLAx multiplier (ScaledUiAmount)        | 1.0                          | 1.0                        |
| Deposit (`ceil($ · 10^8 / mark)`)        | 5,871,302 raw, $25.000003    | 2,583,373 raw              |
| Escrow cap (rounded up to 0.001)         | 0.059 TSLAx                  | 0.026 TSLAx                |
| Hedge                                    | **15 lots** (0.015 share)    | **13 lots**                |
| Margin lent and booked as debt           | 627,204 atoms                | 543,577 atoms              |
| Margin returned at the release           | 620,333 (debt fell by it)    | 537,622                    |
| Hedge account cash after the release     | 0                            | 0                          |
| The hedge's cost (spread and taker fees) | 6,871 atoms                  | 5,955 atoms                |
| Native round trip, 2 lots                | 917 atoms                    | 917 atoms                  |
| Debt at the repayment                    | 10,006,871                   | 4,005,955                  |
| Repaid from the wallet                   | 1,006,871                    | 1,005,955                  |
| Wallet USDC at the end                   | 27,992,212 of 28,000,000     | 13,993,128 of 14,000,000   |
| What stayed on Phoenix (Ember's intake)  | 7,788 atoms                  | 6,872 atoms                |
| Vault after `redeem all`                 | 0                            | 0                          |
| TSLAx back                               | every raw unit               | every raw unit             |
| Transactions of the tool                 | 23                           | 23                         |
| Lowest wallet SOL during the run         | 1,264,360 lamports           | 1,264,360 lamports         |

Reconciliation, asserted by the test [E]: the USDC the wallet does not get back equals the vault's
remainder plus Ember's net intake, to the atom; the lamports spent, 27,719,560, are exactly 23 fees
(115,000), the table's rent and fees (6,959,440) and the rent of the ten Vigil accounts no
instruction closes (20,645,120, each at mainnet's 5,080 lamports a byte: the runbook's 7.9 to the
lamport).

### Liquidate, sweep, view_health

Each in its own test, on its own copy of the world, after the launch's borrow (size a) [E]:

- **`liquidate --repay cap`, trim requested**, after the hedge was opened (15 lots) and TSLAx's
  weights were lowered **through the tool's `set-weights`** from a calibration file with a new
  version (every row 25% initial / 30% maintenance, hedged 30% / 34%; no price changed). Health
  before: `C_maint` 7.755480 against a debt of 10.627204, unhealthy. One liquidation at the cap:
  4.604550 USDC repaid, 1,099,122 raw TSLAx to the liquidator, debt to 6.022654, 310,259 CU of
  740,000, 929 bytes legacy. The trim was left out: after this liquidation the program had nothing
  to rebalance (the 15-lot short stays within the floor of the remaining $20.3). The second round
  was refused, `LiquidationAccountHealthy` (6115): the account was healthy again. **A trim that has
  work to do was not exercised on mainnet's state**: at these amounts no liquidation can seize
  enough collateral for the short to exceed what remains [I: the debt is 10.6 of $25].
- **`sweep`**, after the borrow and the native buy, weights lowered the same way (a full hedge
  cannot cure the account at 34% hedged maintenance): step A 102,336 CU of 300,000 (1,079 bytes),
  step B 212,140 of 400,000 (1,147 bytes; it closed the 2-lot long on the real book), step C
  112,007 of 300,000 (1,079 bytes; 9.999083 USDC to the vault). State `Swept`, 917 atoms of debt
  left for a liquidation or the write-off.
- **`view_health`** through `status` and `clock`: seven simulations, 65,643 to 75,223 CU, 614 or
  615 bytes legacy. After the borrow: `C_init` 21.505002, `C_maint` 22.867502, debt 10.000000,
  healthy, `OPEN`. Buying power 11.505002 under `OPEN`, `EXTENDED` and `NIGHT`, 9.470002 under
  `WEEKEND`, 1.520001 under `EVENT`.

## Differences from the fixture rehearsal (`minimal_launch.rs`)

| Point                    | Fixture rehearsal (SOL perp at $150)      | Mainnet's state (TSLA at $425.80)                     |
| ------------------------ | ----------------------------------------- | ----------------------------------------------------- |
| Phoenix binaries         | pinned 2026-12-01 dumps                   | Eternal and Flight newer (mainnet's), the rest same   |
| Token programs           | LiteSVM's bundled SPL Token, Token-2022   | mainnet's builds                                      |
| Feature gates            | LiteSVM's own list                        | mainnet's 255 active gates                            |
| Rent                     | 6,960 lamports a byte                     | 5,080 (mainnet's Rent sysvar)                         |
| Deposit                  | 0.16666667 TSLAx                          | 0.05871302 TSLAx (multiplier 1)                       |
| Hedge                    | 5 lots of $1.50, margin 736,500           | 15 lots of $0.4258, margin 627,204                    |
| Top-up (6.3)             | +2.67% forged, 247,257 out                | **not exercised**: no price is moved on a snapshot    |
| Hedge cost               | 55,251 (a $1 spread on $150)              | 6,871                                                 |
| Native round trip        | 22,101                                    | 917                                                   |
| Interest                 | one day: debt 10,057,188, vault keeps 195 | **none**: the clock did not move; vault keeps 0       |
| Wallet USDC lost         | 77,547                                    | 7,788                                                 |
| Phoenix's withdrawal fee | 0 on the fixture                          | **500,000 configured, not charged** on any withdrawal |
| Transactions             | 25 sent (with `accrue`) + 2 registrations | 23 (no `accrue`; the two registrations of 2 Dec already done)     |

**Phoenix's 0.50 USDC withdrawal fee** [E on LiteSVM]: mainnet's withdraw queue holds 500,000
quote lots, yet the margin return of 6.4 (620,333), the repayment from the trading account (9
USDC), `withdraw-cash` (999,083) and the sweep's step C (9,999,083) each moved the whole amount.
On this binary and state the fee is not charged on the paths Vigil uses [I: Ember's withdraw path,
not the withdraw queue]. A real validator may still differ.

## Defects

### Of the program: none found

Every instruction of the launch, `liquidate`, `sweep` and `view_health` did what the fixture
rehearsal says they do, on mainnet's state, with mainnet's Phoenix and token programs and feature
gates [E]. `programs/**` and `crates/**` were not changed.

### Of the tool: `liquidate` with the trim refused every partial liquidation of a hedged account (fixed)

- **What** [E]: `vigil liquidate --owner <OWNER> TSLAx --repay cap` adds a `rebalance_hedge` after
  the liquidation whenever the hedge account is short. After a partial liquidation that leaves the
  short within the floor, the program answers that rebalance with `NothingToRebalance` (6096), by
  design, and the whole transaction failed in simulation: the liquidation was refused with it. Only
  `--no-trim` would have got it through. It never showed on the fixture scenario, whose liquidation
  takes most of the collateral and leaves a real trim.
- **Change** (`tools/vigil-cli/src/commands/keeper.rs`): when a trim is asked for, the tool now
  simulates the transaction with it; if the trim, and only the trim, fails with 6096, it is left
  out and the summary says `trim left out: after this liquidation the program has nothing to
  rebalance (6096 NothingToRebalance)`; any other outcome keeps it. The test that fails without
  the change is `after_the_hedge_liquidate_with_the_trim_requested_runs_on_mainnet_state`; the
  positive control, a trim that has work to do and is kept, is `tools/vigil-cli/tests/recovery.rs`
  (unchanged, green).
- **Runbook**: section 8 says so.

### Of the rehearsal's setup (fixed)

1. **The LastRestartSlot sysvar.** The first run refused `link-phoenix` inside Phoenix's
   delegation CPI with `ExchangeStateDisallowsAction` (Phoenix error 0x2001). Cause: Phoenix's
   global config acknowledges mainnet's last restart slot, 246,464,040 (offset 1,096), and treats
   the exchange as inactive while the cluster's `LastRestartSlot` sysvar differs [R,
   `rise-public` `accounts/src/global_config.rs::is_exchange_active`]; LiteSVM's is 0. The snapshot
   now reads the sysvar and the world sets it [E]. Every later failure (borrow, trade, hedge)
   followed from that one. A real validator carries the real sysvar; this was the harness's gap.
2. **Program binaries were stored with their trailing zeros trimmed**, which cut a valid ELF (SPL
   Token failed to load, "Offset or value is out of bounds"). They are now stored as the ProgramData
   holds them; trimming is used only to compare hashes [E].

### Not defects, but for the owner

- **The pinned Phoenix dumps are stale** [E]: Eternal (`caa760d8…` on mainnet, `3f47ff96…` pinned)
  and Flight were upgraded after 2026-12-01 19:42. The 337 other tests run on the old binaries. The
  launch passes on the new one; nothing else has been re-run on it. Refreshing the fixtures changes
  what every other test means: proposed, not done [D].
- The tool names a Phoenix error returned through Vigil's CPI as `custom error 8193 of <Vigil>`:
  the code is Phoenix's, the instruction Vigil's. Proposal: name the innermost failing program from
  the logs. Not changed.

## What this does not prove

As written on 3 Dec. The launch of 4 to 7 Dec has since run on mainnet itself, with receipts
(`docs/launch-facts.md`, section 3): transactions were simulated on a real RPC before signing and
landed, v0 transactions through the lookup table among them, the table was created, deactivated and closed, the
program was deployed, the owner's key signed, interest accrued over three days, and the hedge was
held across the weekend while TSLA moved. Not run on mainnet either: the top-up, a trim with work to
do, `sweep`, the write-off and `restore_delegate`.

- **It is LiteSVM, not a validator.** No real RPC answered: `simulateTransaction`,
  `sendTransaction` and `getTransaction` with a v0 transaction were not exercised; the packet limit
  and the lookup table's rules are the harness's and LiteSVM's. No leader, no landing, no
  priority, no blockhash expiry, no fee market.
- **A frozen instant.** One slot, one order book, one set of oracle writes. Nothing tested a moved
  price, a stale oracle, a session boundary, interest over time, or the top-up of 6.3.
- **The lookup table** was put in as bytes; `lut`'s create, extend, deactivate and close did not
  run.
- **The deploy** is not rehearsed: Vigil was loaded at its id with the owner as upgrade authority.
- **The signatures** were not checked: the owner's key never signed anything.
- **Feature gates** are mainnet's as far as LiteSVM 0.16's runtime knows them (285); gates newer
  than that runtime, and the runtime itself, may differ from a validator's.
- **Programs read a few slots after the state** (477,021,312 to 477,021,331): an upgrade in those
  slots would not show [I: improbable].
- **The trim of `liquidate`** with work to do, the write-off after a sweep, and `restore_delegate`
  were not run on mainnet's state.
- **What the owner holds on the day**: the rehearsal gave the wallet exactly the runbook's 0.03
  SOL, 28 or 14 USDC and the TSLAx; acquiring them is outside it.

## Taking a snapshot again

```bash
export PATH="$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
cargo run -p vigil-cli --bin vigil-snapshot
```

Read-only (`getSlot`, `getMultipleAccounts`, `getAccountInfo`, `getBlockTime`) on the public
endpoint, about 16 calls; `--rpc-url` takes another endpoint, which is never printed or written;
`--out`, `--owner` and `--token` change the defaults. Take it in the cash session (15:30 to 22:00
Paris). It writes `tests/fixtures/mainnet-state/<UTC>/`; point `SNAPSHOT` in
`tools/vigil-cli/tests/support/mainnet.rs` at it and run the tests above. The tests run offline
from the committed snapshot.
