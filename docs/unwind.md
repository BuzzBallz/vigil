# Sell collateral to repay: the atomic unwind, and the hedge cash

Receipt of 2026-12-03, round 2 (about 05:00 Paris). Everything here ran on the host, on LiteSVM 0.16
against the mainnet Phoenix binaries and the SDK's fixture exchange. **Nothing was deployed, signed
or sent to a cluster, and nothing in this slice is proven on mainnet**: no real swap route has run
through it. Labels: [E] executed here, [R] read on a primary source, [I] inferred, [A] assumption,
[D] decision.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`), with
this slice in it (713,016 bytes). On 7 Dec sell to repay ran once on mainnet, receipt
`docs/receipts/unwind-5Eg4CcwN…`: 0.001 TSLAx left the escrow, was sold through a live Jupiter
route (one pool Jupiter labels `Hadron`) and repaid 0.359073 USDC of debt in the same transaction;
649 bytes, 50 accounts locked, 277,885 compute units. It was a partial sale, not a full exit: the
rest of the debt was repaid from the Phoenix trading account's cash (`repay-3GiTsh7d…`). The
complete exit of a hedged account through the sale, and `withdraw_from_hedge`, have not run on
mainnet; they are tested on LiteSVM only, as below. Source: `docs/launch-facts.md`, sections 3, 4
and 6.

Interface: `docs/contracts/program-interface.md`, section "Atomic unwind". Code:
`programs/vigil/src/instructions/collateral.rs` (`begin_unwind`, `end_unwind`),
`instructions/recovery.rs` (the write-off's top-level check), `instructions/rebalance_hedge.rs`
(`withdraw_from_hedge`). Tests: `tests/unwind.rs` (18). Builders: `tools/vigil-ix` (`begin_unwind`,
`end_unwind`, `unwind`, `withdraw_from_hedge`). Byte-exact transactions:
`docs/contracts/fixtures/`, flows `unwind` and `hedge_cash`.

## What it does

A borrower who lost the borrowed USDC owes the pool and holds only the escrowed shares.
`withdraw_collateral` checks health at the moment of the withdrawal, so with a debt at the limit
nothing could leave the escrow. The program still does not swap [D]; it defers the check:

```text
0  SetComputeUnitLimit                 first
1  begin_unwind(amount)                shares: escrow → owner's token account, no health check
2… the swap route (any venue)           shares → market, USDC → owner's USDC account
k  repay(amount, Wallet)               capped at the debt; the rest stays in the wallet
n  end_unwind()                        C_init + E ≥ D now, or the whole transaction fails
```

- **`begin_unwind(amount)`** is `withdraw_collateral` (same 14 accounts, same code through one
  shared function) without the health check, with the instructions sysvar as remaining account 0.
  Refused below the top level (6119); refused unless a later top-level instruction is this
  program's `end_unwind` for the same margin account (6120); refused when any top-level
  instruction of the transaction is this program's `sweep` (6121). The recovery state is not
  checked (a swept account may sell to repay).
- **`end_unwind()`** reuses `view_health`'s accounts (no signer, nothing writable) and makes the
  check `withdraw_collateral` makes with debt. With no debt it passes; alone it is an assertion.
- A full exit is `begin_unwind` of everything, the swap, `repay` of the whole debt, `end_unwind`.
- **`withdraw_from_hedge()`** (the owner): the cash of a flat hedge account (no position, no
  order) to the debt first, the rest to the owner's USDC account.
- Nothing is stored: no layout change, no migration, no new account type.

## The invariant: no debt is written off in a transaction that unwinds [D, E]

Round 1 kept the last raw unit of collateral in the escrow while debt was owed, so that the
write-off (which needs no collateral left) could not run between `begin_unwind` and `end_unwind`.
That protection was indirect, and we expected a walk-around. **Measured on the
round-1 tree, before any change: the walk-around succeeds** [E]. One transaction:
`begin_unwind` of all but one raw unit, `sweep` (revoke), `sweep` (cash, 1,000 USDC back),
`liquidate` of the last unit by the owner (2 atoms repaid), `sweep` (write-off), `end_unwind` with
no debt. Result: **10,999.999998 USDC written off, all borne by the lenders (reserve 0), the owner
holding all 100 TSLAx**, 481,879 CU.

The rule is replaced by the invariant itself, held at both of its ends:

1. **The write-off runs only at the top level** (`instructions/recovery.rs::write_off`, 6122
   `WriteOffNotTopLevel`). It is the only path that lowers a debt without USDC arriving: every
   other caller of `reduce_debt` (`repay`, `rebalance_hedge`'s margin return, `sweep` step C,
   `liquidate`, `withdraw_from_hedge`) passes what reached the vault, and `write_off` is the only
   caller of `Pool::write_off_debt` [E, by search of `programs/vigil/src`].
2. **`begin_unwind` refuses a transaction with a top-level `sweep` of this program**, anywhere in
   it, before or after (6121 `UnwindWithSweep`).

So a write-off is either top-level (and then no `begin_unwind` is in its transaction) or refused.
`UnwindLastPosition` and `withdraw_after_repay` are gone. Mutation checks show that each end alone
is necessary: with either removed, the attack transactions succeed (below).

Ways around that I looked for and did not find [I]: a write-off in another transaction (the unwind
transaction has already passed `end_unwind` with the debt still there); the write-off through a
CPI (refused); a top-level `sweep` placed before `begin_unwind` (refused, the scan covers the whole
transaction); the same discriminator sent to another program (not a write-off). One thing the
invariant does not cover, and nothing in this slice changes: `E` includes Phoenix's discounted
unrealized PnL of the hedge account, as it does for every health check (`borrow` and the others).
A flag in the margin account is not needed: no transaction I could build passes both ends.

## Hedge-account cash [E]

What existed before, measured (`before_withdraw_from_hedge_the_cash_came_out_only_by_borrowing_against_it`):

- On a flat hedge account **with no debt**, `rebalance_hedge` refuses (6096 `NothingToRebalance`)
  and the cash stays: 2,733.766900 USDC after the one-sale exit below.
- **With a debt**, a release returns the cash to the debt. So the owner could get it out by
  borrowing `E` (2,733.766900), `withdraw_from_trade` to the wallet, then a release repaying the
  loan: it worked to the atom. It depends on the pool being able to lend that much (allowlist,
  borrowing pause, caps, cash): with the launch pool capped at 25 USDC, as planned on 3 Dec, it is
  not a path. (The caps set on 4 Dec were lower: 12 USDC lent and 5.5 USDC of debt,
  `set-lending-5MvQeQmd…`.)

Built: **`withdraw_from_hedge()`**, the owner's.
- It requires a flat hedge account (6123 otherwise).
- It takes Hawkeye's `withdrawable_collateral` and pulls it through the existing margin-return path
  (hedge PhUSD, Ember, the pool's vault).
- It pays the debt first, capped, then sends the rest to the owner's USDC account. No health
  arithmetic: the hedge account's equity is its cash, and the debt is paid first.

The two routes compared, both built and measured for size:

| Route | Binary | Accounts | What it does |
|---|---|---|---|
| A. `withdraw_from_hedge` on `rebalance_hedge`'s accounts (**chosen**) | 713,016 B (+7,480) | 32 (30 named + 2 lists) | one instruction; debt first, rest to the wallet; any recovery state |
| A with an account struct of its own | 720,120 B (over the ceiling) | 25 | the same |
| B. Phoenix `TransferCollateral` hedge → trading account, then `withdraw_from_trade` | 718,128 B (+12,592) | 12 (10 named + 2 lists), then `withdraw_from_trade`'s 25 named + pairs + lists | two instructions; must refuse with debt (it would lower `E`); `withdraw_from_trade` is refused in recovery |

A is smaller because reusing an existing account struct costs nothing, and B needs a new one. The
price is a contract wart: `withdraw_from_hedge` names an asset, its mint and its perp market
(constrained, not read). Route B was built for the size figure only and was not tested.

## Tests and figures (`tests/unwind.rs`, 18) [E]

The desk: 100 TSLAx (multiplier 1.0) on the fixture's SOL perp, 12,000 USDC borrowed (the weekday
limit at $150, `OPEN` 80% / 85%), `E` = the hedge account's equity only. The swap stand-in: shares
to a market account, USDC back from the market's signer. Every refusal leaves the watched accounts
byte-identical and sits next to a positive control.

- **Below initial, smallest sale.**
  - At $145: `C_init` 11,600, `C_maint` 12,325, `D` 12,000, excess −400.
  - The market pays $143.55. Smallest sale: **1,451,905,631 raw units** (14.51905631 TSLAx), proceeds 2,084.210533.
  - One unit less fails at `end_unwind` (6089). After the sale: excess +0.000001.
- **Pairing.** Each of these is refused at `begin_unwind` (6120); the unchanged transaction passes:
  - no `end_unwind`;
  - an `end_unwind` placed only before it;
  - another margin account's `end_unwind`;
  - the same bytes sent to another program;
  - the clock sysvar in place of the instructions sysvar;
  - no remaining account.
- **By CPI:** `begin_unwind` refused (6119); the top-level control passes.
- **Several begins, one end**: passes. `end_unwind` alone, paid by the keeper, passes while the
  condition holds and fails (6089) once TSLAx is at $100.
- **Risk added between.** Right after `begin_unwind`:
  - `borrow`, `withdraw_collateral` and `withdraw_from_trade` each fail at their own index (6089);
  - `restore_delegate` fails with 6111.
  - After the repayment the headroom is 151.000000 USDC: a borrow of 151.000001 fails at the borrow; one of 151 passes.
- **Self-liquidation inside an unwind** (`OPEN`, the owner as liquidator):
  - `begin_unwind` of 50 TSLAx, `liquidate` of 100 USDC (0.7 TSLAx seized back to the owner) with no repayment: `end_unwind` fails (6089).
  - With the sale and repayment it passes: debt 4,722.50, excess +996.30.
- **Full exit.**
  - All 100 TSLAx sold at $143.55 = 14,355.000000. A repayment one atom short fails at `end_unwind`.
  - The whole debt repaid: debt 0, every slot empty, **the owner keeps 2,355.000000**. 108,162 CU.
- **The invariant.**
  - *Lost the loan* (11,000 to the wallet, then lost):
    - `begin_unwind` of everything plus three top-level sweeps: 6121.
    - A top-level sweep placed after `end_unwind`: 6121.
    - The same three sweeps by CPI: A and C run, the write-off refuses (6122).
    - Debt still 12,000; the honest full exit then passes (the owner keeps 2,850).
  - *The walk-around above:* 6121 with top-level sweeps, 6122 with forwarded ones.
  - *An account `Swept` before the transaction* ($100, debt 11,000):
    - `begin_unwind` of everything plus a forwarded `sweep(None)`: 6122 at the write-off.
    - The same with a top-level `sweep`: 6121.
    - The full exit with a 1,100 USDC top-up passes.
  - *A keeper's write-off* of an account with nothing left: refused by CPI (6122), accounts unchanged; at the top level it writes off 6,573.891625.
- **A swept account unwinds** and gets its delegate back in the same transaction.
  - $100, `D` 9,755.4375; `withdraw_collateral` is refused (6104).
  - Smallest sale at $99: 92.39144740 TSLAx.
  - One unit less: `restore_delegate` refuses (6089).
- **Frozen collateral, stale price.** Each run separately:
  - `C_init` 0.
  - A 10 TSLAx sale that passes unfrozen fails (6089).
  - 81 TSLAx with a repayment one atom short fails; repaid in full it passes.
  - A corporate-action window refuses `begin_unwind` (6091).
- **`withdraw_from_hedge`.**
  - Refused with the short open (6123), and to the keeper as caller (6124).
  - With a 1,000 USDC debt: withdrawn 2,733.766900, repaid 1,000.000000, to the owner 1,733.766900, debt 0, hedge cash 0. 126,218 CU, 34 distinct accounts.
  - Nothing left: 6021.
- **Phoenix's withdrawal fee forged at 500,000 quote lots**: the whole 2,733.766900 arrived and the
  hedge account was left at 0. The forged fee was not charged on this path in the fixture (as in
  `tests/health.rs`'s own fee test, which prints the charge without asserting it). What mainnet
  charges is **not proven**.

### The hedged account's complete exit, both ways

A keeper's hedge during an earnings window (`EVENT` 40% / 45%): 7,422 lots short, `D` 15,339.90
(12,000 + 3,339.90 of margin), `E` 3,281.802427, `C_init` 6,000, excess −6,058.097573. Equity at the
start: 15,000 − 12,000 = 3,000.

| Step | Path 1: one sale | Path 2: three steps |
|---|---|---|
| 1 | Sale of all 100 TSLAx at $148.50 (14,850.000000), all repaid: passes; debt 489.900000, 7,422 lots still short, hedge cash 3,336.022427, escrow 0. 148,874 CU | Smallest partial sale 68.45307993 TSLAx (one unit less fails); debt 5,174.617631, excess 0 |
| 2 | A keeper's release: short → 0, 489.900000 back to the debt; debt 0 | A keeper's rebalance: 7,422 → 292 lots, 3,095.341222 back; debt 2,079.276409; excess −55.061205 (the round trip's cost is the owner's) |
| 3 | `withdraw_from_hedge`: 2,733.766900 to the owner | Final sale of the rest: debt 0, owner 2,605.441221 |
| 4 | | Keeper closes the orphaned 292 lots (0 returned, no debt); `withdraw_from_hedge` |
| End | debt 0, no position, hedge cash 0, escrow 0; **owner 2,733.766900** | debt 0, no position, hedge cash 0, escrow 0; **owner 2,733.766899** |

Every atom that does not come back:
- **150.000000 USDC: the stand-in market's 1% under $150.** It sits with the market account, which now holds the 100 TSLAx.
- **116.233100: the hedge's round trip** (path 2: 116.233101). It went to the fixture's book (its makers' prices and Phoenix's fees on the short's opening and closing trades) [I: not broken down further].
- **1 atom more in path 2** [I]: the debt's round-up on the extra repayments, kept by the pool.

**One transaction does the whole hedged exit** [E]. Sale, `repay`, `rebalance_hedge` (the owner as caller), `withdraw_from_hedge`, `end_unwind`: it passes, 516,156 CU, owner 2,733.766900.

Accounts per transaction (distinct, fee payer included):

| Transaction | Total | Vigil part |
|---|---|---|
| Path 1 unwind | 38 | 35 (+3 stand-in) |
| Release | 34 | |
| `withdraw_from_hedge` | 34 | |
| One-transaction exit | 43 | 40 |

## Account budget [E, R]

- The per-transaction account-lock limit is **64** for legacy and v0 transactions [R]. Read on
  GitHub `master` on 3 Dec 2026:
  - `accounts-db/src/account_locks.rs`: `DEFAULT_TX_ACCOUNT_LOCKS = 64`;
  - `runtime/src/bank.rs`, `get_transaction_account_lock_limits`: v1 is raised to 96 then 128
    behind two feature gates, not checked against mainnet.
- An unwind's Vigil part locks **35**, which leaves **29**.
- A single-pool TSLAx → USDC route has 18 to 20 distinct accounts with its program, measured by us
  on the public quote service. The owner, the owner's two token accounts, both mints and
  both token programs are already counted, so about 11 to 13 are new [I]. **It fits beside the
  unwind, and `repay` keeps its list.**
- The one-transaction hedged exit's Vigil part locks 40, leaving 24 for the same route.
- Lookup tables shrink bytes, not locks. With 35+ accounts a legacy transaction does not fit 1,232
  bytes: the client needs v0 with a lookup table [I].

## Size and rent [E]

Rent at today's mainnet rate, `(bytes + 45 + 128) × 5,080` lamports:

| Binary | Bytes | Rent |
|---|---|---|
| Before the slice | 699,008 | 3.5518 SOL |
| Round 1 (last-position rule) | 704,976 | 3.5822 SOL |
| Round 2, part 1 (the invariant) | 705,536 (+6,528) | 3.5850 SOL |
| Round 2, part 2 (`withdraw_from_hedge`) | **713,016** (+14,008) | **3.6230 SOL** (+0.0712) |

Under the 720,000 ceiling. **Above the 3.55 SOL of program rent approved on 3 Dec by 0.073 SOL**:
the owner's say was needed before the deploy, and it was given on 3 Dec. SHA-256 of the final binary: `82aa7a9d…f9de98e13`.

## Mutation checks [E]

Each change built, `tests/unwind.rs` run, source restored and rebuilt (713,016 B again).

| Mutation | Caught by | The attack transaction under the mutation |
|---|---|---|
| (i) write-off allowed below the top level | 4 tests: the invariant, the walk-around, swept-before, top-level-only | **succeeds** (CPI sweeps, CPI walk-around, CPI write-off) |
| (ii) top-level `sweep` no longer refused | 3 tests: the invariant, the walk-around, swept-before | **succeeds** (top-level sweeps, top-level walk-around) |
| M1 `begin_unwind` below the top level | the CPI test | |
| M2a no `end_unwind` required | the pairing test | |
| M2b an earlier `end_unwind` counts | the pairing test | |
| M3 margin account not compared | the pairing test | |
| M3b program id not compared | 4 tests | |
| M4 `end_unwind`'s check removed | 6 tests | |

## Commands and their summary lines [E]

Repository root, with the Solana toolchain's `cargo build-sbf` on `PATH`. The CPI cases need the test-only forwarder program
(`tests/cpi-forwarder`, never deployed). **`scripts/build-programs.sh` builds both programs.** On a
fresh checkout without it, the CPI tests fail with the command in the message
(`a_missing_forwarder_is_reported_with_the_command_that_builds_it` pins that).

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| `scripts/build-programs.sh` (both `cargo build-sbf`) | exit 0; `vigil.so` 713,016 B; `vigil_cpi_forwarder.so` 17,112 B |
| `cargo test --workspace` | exit 0, 324 passed, 0 failed (305 before; `unwind` 18 new, `vigil-ix` 1 new; `recovery` unchanged and green) |
| `cargo clippy --workspace --all-targets` | exit 0, no warning |
| `pnpm run lint`, `pnpm run format:check` | exit 0 |
| `pnpm run test` | exit 1 on this commit, until `packages/client/src/generated.ts` was regenerated from the new IDL; the next commit, `da643da` (3 Dec), regenerated it |

IDL delta against `HEAD`, **additions only**:
- instructions `begin_unwind` (`36068a839b2a8a6d`), `end_unwind` (`40bd304c5e6f9756`) and `withdraw_from_hedge` (`38ab0bc2d06e828e`);
- event and type `HedgeCashWithdrawn`;
- errors 6119 to 6124.

`sweep`'s accounts did not change, but its write-off now refuses below the top level.

## Decisions that changed during the build, and observations

- **The design said "with a keeper's hedge on, a complete exit takes three steps … since the hedge's
  margin is debt"**: measured false. One sale passes, because the hedge's equity counts in `E`.
  With `withdraw_from_hedge` both paths end at the same owner balance to the atom.
- **The write-off could be reached inside an unwind** with the round-1 design and with its
  last-position rule (both measured). Closed here at both ends.
- **`repay` from the wallet carries the whole cash path** (13 of the 35 accounts it does not read).

## Not proven

As written on 3 Dec, with what the mainnet run of 7 Dec (`unwind-5Eg4CcwN…`) changed:

- **Nothing on mainnet.** No real swap route has run between the two instructions, and the route's
  compute is not measured. **Since 7 Dec:** one sale of 0.001 TSLAx ran on mainnet between the two
  instructions, through a live Jupiter route, and repaid 0.359073 USDC of debt (277,885 compute
  units, one position). A full exit through the sale has not run on mainnet.
- Phoenix's withdrawal fee on `withdraw_from_hedge` (the forged fee was not charged on this path).
  Still true: `withdraw_from_hedge` has not run on mainnet.
- Mainnet compute: Hawkeye's view and the larger trader index are not measured here. **Since
  7 Dec:** measured once, in the 277,885 units of the transaction above.
- One position only for the compute figures.
- v1 transactions and their lock limit.
- The TypeScript client is not regenerated. **Since 3 Dec:** regenerated in commit `da643da`, the
  commit after this slice.
