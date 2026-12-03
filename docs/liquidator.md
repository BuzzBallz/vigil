# The liquidator bot (K02)

Receipt of 2026-12-03. Everything here ran on the host, offline: unit tests against a fake chain
fed with the LiteSVM fixture's account bytes (`docs/contracts/fixtures/litesvm-flow.json`).
**The Vigil program is not deployed on any cluster. The bot has not run against any RPC endpoint,
has signed nothing and sent nothing.** Labels: [E] executed here, [R] read on a primary source,
[I] inferred, [A] assumption, [D] decision.

Code: `keeper/liquidator/` (part of `@vigil/keeper`, script `liquidator`). Tests:
`keeper/test/liquidator-*.test.ts` (71 tests). Program side: `liquidate` in
`docs/contracts/program-interface.md`, section "Recovery"; `docs/recovery.md`.

## What was built [E]

| File | Role | I/O |
|---|---|---|
| `plan.ts` | types and pure decisions: reading a probe, the amount, the exit, the profit, compute limits | none |
| `events.ts` | log parser (each line attributed to the program that wrote it), `Liquidated` decoder, the `liquidation cap <n>` line | none |
| `compose.ts` | instruction lists, compile, size and account-count refusals | none |
| `exit.ts` | the `Exit` interface and its one adapter, `hold` | none |
| `account.ts` | the decision for one margin account, through an injected `LiquidatorChain` | only through the interface |
| `run.ts` | one pass over every margin account, one log line per decision | only through the interface |
| `chain.ts` | `LiquidatorChain` on `@solana/kit` 8.6.0: reads, simulations (error, instruction index, custom code, logs, units, accounts after), send, confirm, read back | RPC |
| `retry.ts` | backoff 1 s, 2 s, 4 s, 8 s, at most 5 attempts, each retry at WARN | timers |
| `config.ts` | zod schema of the `LIQUIDATOR_*` variables and the two flags | environment |
| `signer.ts` | the key file, send mode only | file |
| `receipts.ts` | JSON receipts, never over an existing file | file |
| `main.ts` | configuration, loop, signals | process |

`keeper/src/**` is unchanged: `fetchMarginAccountData` and `programId` were already exported from
`keeper/src/scan.ts`, and `describeError` from `keeper/src/errors.ts` is the logging rule for
errors (name and code, never the message).

## The decision for one account, in order

1. **Skip** an account that does not decode as layout v5, or whose `debt_shares` is 0 [D: as the
   keeper]. Unlike the keeper, an unlinked account is not skipped: `liquidate` works linked or
   not [R, interface]. A skip is logged at DEBUG; nothing else is ever read as "healthy".
2. **Probe** every position with a non-zero amount (at most 8): simulate `liquidate` with
   `repay_amount` = the account's whole debt, rounded up.
   - **The debt** is `ceil(debt_shares × borrow_index / 10^18)` from the pool's ledger and the
     margin account [D]. It is the formula of the program's `Ledger::debt_of` and of the operator
     tool's `debt_now` [R]; it costs no simulation, where `view_health` would cost one more per
     account. It leaves out interest accrued since the pool's last accrual [I]: the probe can then
     be a few atoms below the true debt, and a liquidation of the whole probe leaves that interest
     owed.
   - **Reading the answer** (`plan.ts::readProbe`), only at `liquidate`'s instruction index:
     6115 healthy; 6112 outside `OPEN`, 6113 price unreliable, 6114 corporate action (a wait, not
     an error); 6117 with the program's `liquidation cap <n>` line, the cap is `n`; accepted, the
     whole debt is within the cap; 6000, even the whole debt buys less than one raw unit. A
     failure of the USDC token program **invoked by Vigil** inside `liquidate` is also "within the
     cap": the program's first token CPI is the USDC transfer, after every check including the cap
     [R, `handle_liquidate`] (this is what a liquidator with less USDC than the debt sees).
     Anything else, 6117 without its line, a truncated log, or a failure outside `liquidate`, is
     `unknown` with the instruction index and the code.
   - **Aggregation**: one position answering 6115 makes the account healthy (health is an account
     property). Otherwise the positions that answered a cap are the candidates. With none: unknown
     before a size refusal, before 6000, before a wait.
3. **Hedge first** (`LIQUIDATOR_HEDGE_FIRST`, default `true`): the bot simulates `rebalance_hedge`
   on each position in slot order; the first one accepted (not 6096) is the first remedy.
   - Send mode: it is sent, confirmed, its receipt written, the pool and the account re-read, and
     the account is evaluated again from step 2 (at most 8 hedges per account and pass).
   - Simulation mode: the log says that a hedge would be accepted **and that the liquidation plan
     reported with it is computed on the state before that hedge: two simulations cannot be
     chained**.
   - A hedge refused for any other reason is logged with its code and the liquidation goes on (the
     deadlock of `docs/recovery.md`: a hedge Phoenix or the pool refuses).
   - **Today every `rebalance_hedge` is refused by the composition, `TOO_LARGE`**: see "Limits
     measured". The hedge-first and trim paths are tested with the byte limit lifted, standing in
     for a lookup table.
4. **Amount**: `repay = min(cap, the liquidator's USDC balance, LIQUIDATOR_MAX_REPAY_USDC)`.
   Refused `ZERO_BALANCE` when the balance is 0 or the USDC account does not exist, `CAP_ZERO`
   when the cap is 0.
5. **Exit**: among the candidates, the position with the **largest executable repayment**; on a
   tie, the **first slot** [D, brief]. Slot order is the margin account's order of occupied
   slots, as the client decodes it.
6. **Exact simulation** with that `repay`, watching the liquidator's USDC account, collateral
   account and SOL. The `Liquidated` event must be the only one, from the Vigil program, and name
   this margin account, mint, liquidator and repayment (`EVENT_MISMATCH`, `NO_EVENT` otherwise);
   6000 is `BELOW_ONE_RAW_UNIT`, 6117 is `CAP_MOVED`, anything else unknown.
7. **Profit**, in USDC atoms (bigint), at the program's own valuation:
   `value = floor(seized × multiplier × price_maint / (10^12 × 10^decimals))` (the event's price
   and multiplier, `valuation::token_value` rounding down);
   `sale cost = ceil(value × LIQUIDATOR_SALE_COST_BPS / 10,000)`;
   `network fee = ceil(fee_lamports × LIQUIDATOR_SOL_PRICE_USDC / 10^9)` with
   `fee_lamports = 5,000 × signatures + ceil(LIQUIDATOR_CU_PRICE_MICROLAMPORTS × limit / 10^6)`;
   `profit = value − repay − sale cost − network fee`. Every rounding goes against the liquidator.
   Refused `UNPROFITABLE` below `LIQUIDATOR_MIN_PROFIT_USDC` (default 0; a negative minimum is
   accepted, for a proof run on a tiny account). The rent of a collateral account the transaction
   creates is not a cost: it is reported as locked and recoverable (`rentLockedLamports`, read
   from the simulation's account state).
8. **Exit adapter**: `hold`. The seized tokens stay in the liquidator's token account; the sale
   cost of step 7 is the configured one. `Exit.plan()` returns instructions to append after
   `liquidate` (none for `hold`) and the sale cost; a sale adapter would implement it. Not built.
9. **Send mode only**: a fresh blockhash, the exact simulation and the profit check again on it
   (`replaceRecentBlockhash: false`), then sign, send once with preflight, poll the signature
   until confirmed or the blockhash expires, read the transaction back, re-read the balances and
   write the receipt. A refusal at that point is reported as `STALE_PLAN:<reason>` and nothing is
   sent. Then **the trim**: the pool and the account are re-read and `rebalance_hedge` is
   simulated on the exit's asset with the positions left (an emptied slot is fine: the program
   closes the orphaned short [R, `rebalance_hedge.rs`]); 6096 means nothing to trim; accepted, it
   is sent as its own transaction with its own receipt.

Simulation mode does not simulate the trim: the liquidation did not happen, and a simulation of
`rebalance_hedge` would see the state before it. The decision line says `not_chainable`.

### Cap discovery, and how it differs from the operator tool

`tools/vigil-cli` has `liquidate --owner <OWNER> <TOKEN> --repay cap` [R,
`tools/vigil-cli/src/commands/keeper.rs`]. Both read the cap from the same line the program logs
when it refuses a repayment above the cap (`liquidation cap <n>`, 6117); both compute the debt the
same way; both create the collateral account idempotently only when it is missing and budget
40,000 CU for it.

| | `vigil-cli liquidate` | the bot |
|---|---|---|
| Who chooses | the operator: one owner, one token | every account owing debt, every position, exit chosen by step 5 |
| Probe amount | twice the debt: the program always refuses and logs the cap | the whole debt (brief): refused with the cap, or accepted when the cap is the debt |
| Trim | `rebalance_hedge` in the same transaction | a separate transaction after confirmation |
| Profit check, maximum, hedge first | no | yes |

## Limits measured [E]

All transactions are version 0 without a lookup table; sizes include the signature.

| Transaction | Bytes | Accounts | Fits 1,232 |
|---|---|---|---|
| Fixture `liquidate`, compute budget first | 857 | 22 | yes |
| Fixture `rebalance_hedge`, compute budget first (as recorded) | **1,245** | 34 | **no** |
| Fixture `liquidate` + `rebalance_hedge` + budget | 1,382 | 37 | no |

`liquidate` with synthetic accounts (each position adds an asset and a mint: 66 bytes; the
collateral account creation adds 74):

| Positions | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
|---|---|---|---|---|---|---|---|---|
| Collateral account exists | 857 | 923 | 989 | 1,055 | 1,121 | 1,187 | 1,253 | 1,319 |
| Collateral account created | 931 | 997 | 1,063 | 1,129 | 1,195 | 1,261 | 1,327 | 1,393 |

A `liquidate` transaction without a lookup table carries **at most 6 positions when the
liquidator's collateral account exists, 5 when the transaction creates it**; 7 and 8 positions
need a lookup table. Past the limit the bot refuses with `TOO_LARGE` before simulating. The
64-account lock limit is checked first (`TOO_MANY_ACCOUNTS`) but cannot be reached without a
lookup table: 64 accounts are 2,048 bytes of keys alone [I].

Compute-unit limits: `liquidate` 700,000 / 800,000 / 950,000 for 1 / up to 4 / up to 8 positions
(the interface's recommended limits), plus 40,000 when the collateral account is created (as the
operator tool); `rebalance_hedge` 750,000 / 950,000 / 1,150,000 (the shrink row, the largest).

## Modes and safety

- **Simulation (default)**: no key is read, nothing is signed or sent; `LIQUIDATOR_ADDRESS` is the
  fee payer of the simulations.
- **Send**: needs `--send` **and** `LIQUIDATOR_KEYPAIR_PATH` **and** `LIQUIDATOR_MAX_REPAY_USDC`;
  any of them missing is a startup refusal (exit 2). The key file is read once at startup into a
  non-extractable kit signer and must belong to `LIQUIDATOR_ADDRESS`; its path and content are
  never logged and never put in an error.
- `--once`: one pass, exit 0 (2 on a configuration or key refusal, 1 when the pass itself fails).
  Without it: a pass every `LIQUIDATOR_TICK_MS`, SIGINT or SIGTERM stops after the current pass.
- Every RPC read is retried 1 s, 2 s, 4 s, 8 s (5 attempts, each retry at WARN); then the account
  fails (logged, the pass goes on) or, for the pool and the account list, the pass fails and the
  loop waits for the next tick. `sendTransaction` is sent once.
- Logs: pino JSON, one line per decision with `marginAccount`, `mint`, `status`, `reason`, the
  per-position verdicts, the hedges, the plan. Errors are logged by name and code only. No
  `console.log`. The RPC URL is never logged.

## Configuration

The keeper has no `.env.example`; the variables are listed here [D].

| Variable | Required | Default | Meaning |
|---|---|---|---|
| `LIQUIDATOR_RPC_URL` | yes | | http(s) endpoint; never logged |
| `LIQUIDATOR_ADDRESS` | yes | | the liquidator's address (fee payer, signer, owner of its token accounts) |
| `LIQUIDATOR_SOL_PRICE_USDC` | yes | | USDC per SOL, to value the network fee; set by the operator, not an oracle |
| `LIQUIDATOR_KEYPAIR_PATH` | send | | Solana CLI key file (64-byte JSON array); ignored without `--send` |
| `LIQUIDATOR_MAX_REPAY_USDC` | send | none in simulation | the most one liquidation repays |
| `LIQUIDATOR_MIN_PROFIT_USDC` | no | `0` | may be negative |
| `LIQUIDATOR_SALE_COST_BPS` | no | `100` | the `hold` exit's cost of a later sale |
| `LIQUIDATOR_CU_PRICE_MICROLAMPORTS` | no | `0` | priority fee; 0 sends no `SetComputeUnitPrice` |
| `LIQUIDATOR_HEDGE_FIRST` | no | `true` | |
| `LIQUIDATOR_TICK_MS` | no | `15000` | 1,000 to 3,600,000 |
| `LIQUIDATOR_RECEIPT_DIR` | no | `docs/receipts` of this repository | |
| `LIQUIDATOR_LOG_LEVEL` | no | `info` | |

## Receipts

Written after confirmation, never over an existing file (`docs/receipts/README.md`), schema
`vigil.liquidator-receipt/1`: `liquidate-bot-<first 16 characters of the signature>.json` for a
liquidation (matched by `docs/receipts/*liquidate*.json`), `liquidator-hedge-…` and
`liquidator-trim-…` for the `rebalance_hedge` transactions around it (names that do not match
that glob) [D]. A liquidation receipt holds what was planned (exit, debt, cap and its source,
repay and what bounded it, expected seizure, profit breakdown, rent locked), the simulation before
signing, the `Liquidated` event of the landed transaction, the transaction (signature, slot, error,
units, limit, priority, fee, size, accounts, every instruction), the liquidator's USDC, collateral
and SOL before and after, and an `unproven` list. A receipt that cannot be written is logged as
JSON so it can be saved by hand. No receipt exists yet: nothing was sent.

## Running it against a real account

Not possible today: the program is not deployed, so a pass reads no pool and logs "no pool at the
program's address". Once it is, Alexandre runs these from the repository root; the agents never
run them. Type the RPC URL without leaving it in the shell history:

```bash
export PATH="/opt/homebrew/bin:$PATH"
read -rs LIQUIDATOR_RPC_URL && export LIQUIDATOR_RPC_URL
export LIQUIDATOR_ADDRESS=XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM
export LIQUIDATOR_SOL_PRICE_USDC=<today's SOL price in USDC>
```

**Simulation pass.** Spent for good: nothing (simulations are free and need no key). Locked:
nothing. At risk: nothing; the RPC provider sees the read requests.

```bash
node keeper/liquidator/main.ts --once
```

Read the decision lines: `would_liquidate` carries the plan (repay, seized, profit,
`rentLockedLamports`, size, units); `refused` its reason; `unknown` the code and the instruction
index.

**Send pass.** Set the smallest maximum that still produces a valid receipt, for example
`LIQUIDATOR_MAX_REPAY_USDC=1` with `LIQUIDATOR_MIN_PROFIT_USDC=-0.05` on a tiny account (at
a 1.5% bonus, a 1 USDC repayment earns about 0.015 USDC at the program's valuation, less than a 1%
sale cost plus the fee).

```bash
export LIQUIDATOR_MAX_REPAY_USDC=1
export LIQUIDATOR_MIN_PROFIT_USDC=-0.05
export LIQUIDATOR_KEYPAIR_PATH=<path of the dedicated wallet's key file>
node keeper/liquidator/main.ts --once --send
```

- **Spent for good**: the fee of each transaction, 5,000 lamports per signature plus the priority
  fee (0 by default); a `liquidate` is one transaction. If a `rebalance_hedge` is ever sent (not
  possible today, see "Limits measured"), its caller pays the rent of the margin account's
  `hedge_phusd` when it creates it (165 bytes, about 0.00204 SOL, not the liquidator's to recover)
  [R, interface].
- **Locked and recoverable**: the rent of the liquidator's collateral token account when the
  transaction creates it (about 0.0021 SOL for a Token-2022 account; the exact figure is the
  plan's `rentLockedLamports`), recovered by closing that account once it is empty.
- **At risk**: the repaid USDC, at most `LIQUIDATOR_MAX_REPAY_USDC`, becomes stock tokens worth
  `repay × (1 + bonus)` at the program's maintenance price. Their market price can be lower, can
  fall before they are sold, and an xStocks mint can be paused, which blocks any transfer. The bot
  sells nothing.

## Commands and their summary lines [E]

From the repository root, with `export PATH="/opt/homebrew/bin:$PATH"`:

```
pnpm run lint                          exit 0
pnpm run format:check                  exit 0, "All matched files use Prettier code style!"
pnpm run typecheck                     exit 0
pnpm run test                          exit 0: client 67, scripts 578, keeper 81 (10 before + 71), app 11
node keeper/liquidator/main.ts --once  exit 2, no environment: "invalid configuration" listing
                                       LIQUIDATOR_RPC_URL, LIQUIDATOR_ADDRESS, LIQUIDATOR_SOL_PRICE_USDC
```

## Mutation checks [E]

Each mutant was applied, the keeper's tests run, and the file restored; 8 run, 8 caught.

| Mutant | Tests failing |
|---|---|
| an unread failure read as healthy | 2 |
| a tie goes to the last slot | 1 |
| sale cost rounded down | 1 |
| four attempts instead of five | 2 |
| balance ignored in the amount | 3 |
| profit check removed | 1 |
| a token failure outside Vigil counted as "within the cap" | 1 |
| size check removed | 5 |

## Decisions where the brief was silent [D]

1. Debt from the ledger, not `view_health` (step 2).
2. A failure of Vigil's USDC transfer CPI inside `liquidate` reads as "within the cap".
3. Unlinked accounts are probed.
4. `LIQUIDATOR_SOL_PRICE_USDC` is required: the fee is in lamports and the profit in USDC.
5. `LIQUIDATOR_SALE_COST_BPS` defaults to 100.
6. The profit counts the `liquidate` transaction's fee only, not the trim's (the trim pays the
   caller a keeper fee).
7. Hedge first is tried only on an account found liquidatable, at most 8 times per account and
   pass; a hedge sent but not confirmed stops the account (`HEDGE_NOT_CONFIRMED`): it may still
   land.
8. A receipt is also written for each `rebalance_hedge` the bot sends, under names outside
   `*liquidate*`.
9. Receipt names use the first 16 characters of the signature, as the folder's other receipts.

## Defects and observations

1. **A lone `rebalance_hedge` does not fit a transaction without a lookup table** [E]: the
   fixture's recorded call with its compute budget is 1,245 bytes. So: the keeper's
   `simulateRebalances` (`keeper/src/rebalance.ts`) builds transactions an RPC should refuse to
   decode [I]; the interface's advice "put a `rebalance_hedge` in the same transaction" as
   `liquidate` gives 1,382 bytes; the operator tool's `liquidate` with its trim, and its
   `rebalance-hedge`, carry the same instruction [I, not measured on the tool]. The LiteSVM tests
   do not enforce the packet limit [I]. A lookup table (out of scope here) is needed for the hedge
   path on mainnet.
2. The brief's "without a lookup table `liquidate` and `rebalance_hedge` together exceed 1,232
   bytes" is right, but `rebalance_hedge` alone already does.
3. The interface's 6117 row says "(in the logs)"; the program logs the cap whenever
   `check_repay` refuses, on 6000 too [R, `handle_liquidate`].
4. `Liquidated` carries no bonus: the profit uses the seizure itself, which is enough.
5. The client's `decodeMarginAccount` drops empty slots, so "slot" in the bot is the index among
   occupied slots, not the on-chain slot number.

## Not built

- A sale exit (the `Exit` interface exists; `hold` is the only adapter) [D, brief].
- An address lookup table: hedge first and trim cannot be sent without one; `liquidate` with 7 or
  8 positions (6 when it creates the collateral account) cannot either [D, brief].
- Reading Phoenix's trader-list arena counts: the bot uses the client's header-only lists, as the
  keeper does.
- A decoder of the Phoenix hedge position: the trim is decided by simulating `rebalance_hedge`.

## Not proven

- Nothing ran against an RPC endpoint: `chain.ts` (kit calls, the shape of simulation accounts,
  `getTransaction`, the confirmation loop) is typechecked, not executed.
- The probe's readings are tested on logs written by hand in the runtime's format, not on a real
  simulation; the only program bytes used are the fixture's accounts, its recorded `liquidate`
  and its `Liquidated` event.
- Send mode is tested against the fake chain with a generated in-memory key: no transaction was
  ever signed for a cluster.
- The hedge-first and trim paths are tested with the byte limit lifted.
- Compute units on mainnet; the 40,000 CU for the account creation is the operator tool's budget,
  not a measurement.
- The profit is at the program's valuation; no sale was simulated or made.
