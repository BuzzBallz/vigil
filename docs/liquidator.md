# The liquidator bot

Receipt of 2026-12-03. Everything here ran on the host, offline: unit tests against a fake chain
fed with the LiteSVM fixture's account bytes (`docs/contracts/fixtures/litesvm-flow.json`).
On 3 Dec 2026, when this page was written, the Vigil program was not deployed on any cluster. The
bot had not run against any RPC endpoint, had signed nothing and sent nothing. Labels: [E] executed here, [R] read on a primary source,
[I] inferred, [A] assumption, [D] decision.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`). On
7 Dec the bot sent one liquidation on mainnet, receipt `docs/receipts/liquidate-bot-2FxFC69R…`:
1.2 USDC repaid (the configured maximum), 0.00338264 TSLAx seized, one `liquidate` of 857 bytes
and 22 accounts without a lookup table, 288,477 compute units. It sent no hedge before it
(`hedgesSentBefore` is empty) and no trim after it (the folder holds no `liquidator-trim-`
receipt), and sold nothing. That liquidation was staged: the admin had lowered the collateral's
weights for four and a half minutes so that the account was below maintenance, and one wallet was
the owner, the lender, the admin and the liquidator (`docs/launch-facts.md`, sections 3 and 6).
The rest of this page is the record of 3 Dec; "Not proven", at the end, says what the mainnet run
changed.

Code: `keeper/liquidator/` (part of `@vigil/keeper`, script `liquidator`). Tests:
`keeper/test/liquidator-*.test.ts` (89 tests). Program side: `liquidate` in
`docs/contracts/program-interface.md`, section "Recovery"; `docs/recovery.md`.

## What was built [E]

| File | Role | I/O |
|---|---|---|
| `plan.ts` | types and pure decisions: reading a probe, the amount, the exit, the profit, compute limits | none |
| `events.ts` | log parser (each line attributed to the program that wrote it), `Liquidated` decoder, the `liquidation cap <n>` line | none |
| `compose.ts` | instruction lists, compile, the lookup table when the message needs one, size and account-count refusals | none |
| `lookup.ts` | the lookup table's decoder and checks (owner, active, not extended in the current slot) | none |
| `exit.ts` | the `Exit` interface and its one adapter, `hold` | none |
| `account.ts` | the decision for one margin account, through an injected `LiquidatorChain` | only through the interface |
| `run.ts` | one pass over every margin account, one log line per decision | only through the interface |
| `chain.ts` | `LiquidatorChain` on `@solana/kit` 8.6.0: reads, current slot, simulations (error, instruction index, custom code, logs, units, accounts after), send, confirm, read back | RPC |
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
   `repay_amount` = **twice the account's debt** (at most `u64::MAX`), as the operator tool does
   [D, 3 Dec]. The cap never exceeds the debt [R, `recovery.rs::cap`], so
   `check_repay` refuses the probe and the program logs the cap: the bot reads the cap from the
   program and never infers it.
   - **The debt** is `ceil(debt_shares × borrow_index / 10^18)` from the pool's ledger and the
     margin account [D]. It is the formula of the program's `Ledger::debt_of` and of the operator
     tool's `debt_now` [R]; it costs no simulation, where `view_health` would cost one more per
     account. It leaves out interest accrued since the pool's last accrual [I]; with a probe of
     twice the debt that no longer matters to the reading.
   - **Reading the answer** (`plan.ts::readProbe`), only at `liquidate`'s instruction index:
     6115 healthy; 6112 outside `OPEN`, 6113 price unreliable, 6114 corporate action (a wait, not
     an error); 6117 **with** the program's `liquidation cap <n>` line, the cap is `n`; 6000, the
     repayment buys less than one raw unit (read for completeness: `check_repay` tests the cap
     first, so a probe above the cap meets 6117, and 6000 is met at the exact simulation of step
     6). **Everything else is `unknown`**, with the instruction index and the code when there is
     one: an accepted probe (twice the debt cannot be within the cap), a failed token transfer,
     6117 without its line, a truncated log, a failure outside `liquidate`. Nothing unknown is ever
     read as healthy.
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
   - **A `rebalance_hedge` needs the lookup table** (`LIQUIDATOR_LOOKUP_TABLE`): alone it is
     1,245 bytes. Without a usable table it is refused `TOO_LARGE`, the hedge is reported
     `refused` with the composition's sentence, and the liquidation goes on.
4. **Amount**: `repay = min(cap less the margin, the liquidator's USDC balance,
   LIQUIDATOR_MAX_REPAY_USDC)`, with `cap less the margin = max(1, floor(cap × (10,000 −
   LIQUIDATOR_CAP_MARGIN_BPS) / 10,000))` (default 50 bps, 0 to 1,000 accepted, 0 repays the cap
   exactly). The margin applies only when the cap sets the amount (`limitedBy: "cap"`); a balance
   or maximum below the margined cap is repaid whole. The plan and the receipt keep `cap` as the
   program logged it and carry `capMarginBps` (the margin applied, 0 otherwise); the exact
   simulation, the event check and the profit of steps 6 and 7 all use the repayment after the
   margin. Refused `ZERO_BALANCE` when the balance is 0 or the USDC account does not exist,
   `CAP_ZERO` when the cap is 0.

   **Why the margin** [E, 7 Dec 2026, mainnet]: the cap is computed from the live price, which
   moves between the probe and the next simulation or the send. The operator tool probed a cap of
   1,229,222 atoms and its own simulation a second later met 1,229,210: refused 6117 for 12 atoms.
   In the same minute the cap was seen at 1,234,185, 1,242,318 and 1,242,757: it moves by a few
   hundredths of a percent every few seconds, both ways, so repaying the exact cap when it binds
   is a coin toss. 50 bps covers moves over the seconds between a probe and a send (12 atoms,
   0.001%, that day), not the 1.1% spread of the whole minute: a larger fall still meets 6117
   (`CAP_MOVED` for the bot, a refused simulation for the tool) and nothing is sent. The rehearsal
   test `liquidate_repay_cap_keeps_a_margin_below_a_cap_that_moves` reproduces it on the 6 Dec
   snapshot (a 3 bps price move lowers the cap by about 0.06%: the probed cap is refused 6117,
   the cap less 50 bps accepted) [E]. `vigil-cli liquidate --repay cap` takes the same margin
   (`--cap-margin-bps`, default 50).
5. **Exit**: among the candidates, the position with the **largest executable repayment**; on a
   tie, the **first slot** [D]. Slot order is the margin account's order of occupied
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
   is sent as its own transaction with its own receipt **only if the simulation's `HedgeRebalanced`
   event shows the short shrinking and no margin lent** (fix of 6 Dec). On an account still below
   its initial level, as after a liquidation repaying less than the cap, the program answers the
   same call by opening or growing a hedge with margin lent by the pool [E, 6 Dec, on mainnet's
   state: after a 1 USDC liquidation on lowered weights, 0.939036 USDC lent]; that is refused as a
   trim, reported `refused` with the lots and the margin, and left to a keeper.

Simulation mode does not simulate the trim: the liquidation did not happen, and a simulation of
`rebalance_hedge` would see the state before it. The decision line says `not_chainable`.

### Cap discovery, and how it differs from the operator tool

`tools/vigil-cli` has `liquidate --owner <OWNER> <TOKEN> --repay cap` [R,
`tools/vigil-cli/src/commands/keeper.rs`]. Both probe with twice the debt and read the cap from
the line the program logs when it refuses a repayment above the cap (`liquidation cap <n>`, 6117);
both compute the debt the same way; both create the collateral account idempotently only when it
is missing and budget 40,000 CU for it.

| | `vigil-cli liquidate` | the bot |
|---|---|---|
| Who chooses | the operator: one owner, one token | every account owing debt, every position, exit chosen by step 5 |
| Probe answered otherwise than 6117 with the cap | refused before the cap was computed (an accepted probe falls back to twice the debt) | read as healthy, a wait, 6000 or `unknown`, never as a cap |
| Trim | `rebalance_hedge` in the same transaction | a separate transaction after confirmation, through the lookup table |
| Cap margin when the cap binds | `--cap-margin-bps` (default 50) | `LIQUIDATOR_CAP_MARGIN_BPS` (default 50) |
| Profit check, maximum, hedge first | no | yes |

## Limits measured [E]

Sizes include the signature; "accounts" are the accounts the transaction locks, static plus
looked up. The rule (`compose.ts::prepare`): build the message without a table; if it fits 1,232
bytes and 64 accounts, send it as it is; otherwise compress it with the configured table (kit's
`compressTransactionMessageUsingAddressLookupTables` moves every non-signer account the table
holds) and measure again; refuse `TOO_LARGE` or `TOO_MANY_ACCOUNTS` when it still does not fit or
no usable table is configured, with a sentence that says which.

| Transaction (fixture, compute budget first) | Bytes | Accounts | Fits without a table |
|---|---|---|---|
| `liquidate` | 857 | 22 | yes |
| `rebalance_hedge` (as recorded) | **1,245** | 34 | **no** |
| `liquidate` + `rebalance_hedge` | 1,382 | 37 | no |

We measured the operator tool's on 3 Dec: `rebalance-hedge` 1,243 bytes, `liquidate`
with its trim 1,422 [E].

`liquidate` with synthetic accounts, without a table (each position adds an asset and a mint: 66
bytes; the collateral account creation adds 74):

| Positions | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
|---|---|---|---|---|---|---|---|---|
| Collateral account exists | 857 | 923 | 989 | 1,055 | 1,121 | 1,187 | 1,253 | 1,319 |
| Collateral account created | 931 | 997 | 1,063 | 1,129 | 1,195 | 1,261 | 1,327 | 1,393 |

Without a table, `liquidate` carries at most 6 positions when the liquidator's collateral account
exists and 5 when the transaction creates it.

Without and with a table holding every non-signer account of the transaction (synthetic accounts,
the real programs and constants; `liquidator-compose.test.ts`):

| Positions | `liquidate` | `liquidate`, account created | `rebalance_hedge` |
|---|---|---|---|
| 1 | 857 / 302 | 931 / 345 | 1,245 / 318 |
| 4 | 1,055 / 314 | 1,129 / 357 | 1,443 / 330 |
| 8 | 1,319 / 330 | 1,393 / 373 | 1,707 / 346 |

The "with" column is what compression gives; the bot only uses it where "without" does not fit
(`rebalance_hedge` always, `liquidate` from 7 positions, or 6 with the account creation). Locks
stay as without a table (22 to 48 here): **a table shrinks bytes, not account locks**, so
`TOO_MANY_ACCOUNTS` (over 64) is refused whatever the table (tested with an exit adapter adding
30 accounts: kit refuses to compile 67).

**Coverage.** The table the owner creates (`scripts/g0-mainnet/src/unwind/lut.ts`,
`vigilLookupTableEntries`) holds 37 addresses for one owner and one mint. A bot that watches every
account meets accounts that table was not built for. Measured on the fixture [E]: with a table
holding only the pool-wide and mint-wide accounts (the fixture's table minus the margin account,
escrow, hedge and trade authorities' accounts and the liquidator's token accounts: 25 addresses),
this account's `rebalance_hedge` still looks up 24 of its 34 accounts and is **535 bytes**. So an
account of another owner holding a mint the table covers fits [I, from that measurement]. An
account whose mints the table does not hold adds two static keys (64 bytes) per such position;
when the result still exceeds 1,232 bytes the refusal stays `TOO_LARGE` and says "the table does
not cover enough of this transaction's accounts" with the count looked up [E, tested]. The fix is
an operator's: extend the table with that account's addresses (not built here).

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
| `LIQUIDATOR_CAP_MARGIN_BPS` | no | `50` | 0 to 1,000; taken off the cap when the cap sets the repayment (step 4) |
| `LIQUIDATOR_MIN_PROFIT_USDC` | no | `0` | may be negative |
| `LIQUIDATOR_SALE_COST_BPS` | no | `100` | the `hold` exit's cost of a later sale |
| `LIQUIDATOR_CU_PRICE_MICROLAMPORTS` | no | `0` | priority fee; 0 sends no `SetComputeUnitPrice` |
| `LIQUIDATOR_HEDGE_FIRST` | no | `true` | |
| `LIQUIDATOR_LOOKUP_TABLE` | no | none | an address lookup table, used only for a transaction that does not fit without it; read and checked at the start of every pass (owner `AddressLookupTab1e1111111111111111111111111`, active, not extended in the current slot). A table that fails a check is logged at ERROR and every transaction that needs it is refused with the reason; the pass goes on |
| `LIQUIDATOR_TICK_MS` | no | `15000` | 1,000 to 3,600,000 |
| `LIQUIDATOR_RECEIPT_DIR` | no | `docs/receipts` of this repository | |
| `LIQUIDATOR_LOG_LEVEL` | no | `info` | |

## Receipts

Written after confirmation, never over an existing file (`docs/receipts/README.md`), schema
`vigil.liquidator-receipt/1`: `liquidate-bot-<first 16 characters of the signature>.json` for a
liquidation (matched by `docs/receipts/*liquidate*.json`), `liquidator-hedge-…` and
`liquidator-trim-…` for the `rebalance_hedge` transactions around it (names that do not match
that glob) [D]. A liquidation receipt holds what was planned (exit, debt, cap, repay and what
bounded it, expected seizure, profit breakdown, rent locked), the simulation before
signing, the `Liquidated` event of the landed transaction, the transaction (signature, slot, error,
units, limit, priority, fee, size, size without the table, the table and the accounts looked up,
accounts, every instruction), the liquidator's USDC, collateral
and SOL before and after, and an `unproven` list. A receipt that cannot be written is logged as
JSON so it can be saved by hand. On 3 Dec no receipt existed: nothing had been sent. Since 7 Dec
there is one, `docs/receipts/liquidate-bot-2FxFC69R…`.

## Running it against a real account

On 3 Dec this was not possible: the program was not deployed, so a pass read no pool and logged
"no pool at the program's address". It has been deployed on mainnet since 4 Dec; the run of 7 Dec
followed `scripts/mainnet/MONDAY.md`, step 2.2. The owner runs these from the repository root, by
hand. Type the RPC URL without leaving it in the shell history:

```bash
export PATH="/opt/homebrew/bin:$PATH"
read -rs LIQUIDATOR_RPC_URL && export LIQUIDATOR_RPC_URL
export LIQUIDATOR_ADDRESS=XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM
export LIQUIDATOR_SOL_PRICE_USDC=<today's SOL price in USDC>
export LIQUIDATOR_LOOKUP_TABLE=<the table created with scripts/g0-mainnet (pnpm run lut)>
```

Without `LIQUIDATOR_LOOKUP_TABLE`, every `rebalance_hedge` (hedge first, trim) is refused
`TOO_LARGE` and only `liquidate` with up to 6 positions (5 creating the account) can be built. The
table must be active and must not have been extended in the slot of the pass. It was built for
the owner's own account; see "Coverage" for other accounts.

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
  fee (0 by default); a `liquidate` is one transaction, a hedge first and a trim one each (each
  needs the table). The caller of a `rebalance_hedge` pays the rent of the margin account's
  `hedge_phusd` when it creates it (165 bytes, about 0.00204 SOL, not the liquidator's to recover)
  [R, interface]. Using a table costs nothing per transaction; the table's own rent is the
  operator's, outside this bot.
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
pnpm run test                          exit 0: client 67, scripts 578, keeper 99 (10 before + 89), app 11
node keeper/liquidator/main.ts --once  exit 2, no environment: "invalid configuration" listing
                                       LIQUIDATOR_RPC_URL, LIQUIDATOR_ADDRESS, LIQUIDATOR_SOL_PRICE_USDC
```

## Mutation checks [E]

Each mutant was applied, the keeper's tests run, and the file restored. Run again after the
twice-the-debt probe and the lookup table (3 Dec, second slice): 14 run, 14 caught.

| Mutant | Tests failing |
|---|---|
| an accepted probe read as a cap | 1 |
| probe with the debt instead of twice the debt | 30 |
| an unread failure read as healthy | 2 |
| the table used even when the message fits without it | 4 |
| no table configured, no refusal | 19 |
| a deactivated table accepted | 3 |
| a table extended in the current slot accepted | 1 |
| the table's owner not checked | 1 |
| size check removed | 14 |
| a tie goes to the last slot | 2 |
| sale cost rounded down | 1 |
| four attempts instead of five | 2 |
| balance ignored in the amount | 2 |
| profit check removed | 1 |

The first slice's mutant "a token failure outside Vigil counted as within the cap" no longer
applies: that reading was removed.

## Decisions where the design was silent [D]

1. Debt from the ledger, not `view_health` (step 2).
2. The probe is twice the debt [D]; an accepted probe and a failed transfer are
   `unknown` (they were read as "within the cap" in the first slice).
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
10. The table is read once per pass, not per transaction; a table extended in the slot of the
    pass is refused for the whole pass, even when its new addresses would not be needed.
11. A table configured but not needed is still read and checked every pass (one read and one
    `getSlot`), so that a broken table shows in the logs before a transaction needs it.

## Defects and observations

1. **A lone `rebalance_hedge` does not fit a transaction without a lookup table** [E]: the
   fixture's recorded call with its compute budget is 1,245 bytes (the operator tool's: 1,243). The keeper's `simulateRebalances` (`keeper/src/rebalance.ts`, not
   changed here) still builds that transaction without a table [I: an RPC should refuse to decode
   it]; the interface's advice "put a `rebalance_hedge` in the same transaction" as `liquidate`
   gives 1,382 bytes. The LiteSVM tests do not enforce the packet limit [I]. The bot now uses the
   configured table for it.
2. The design's "without a lookup table `liquidate` and `rebalance_hedge` together exceed 1,232
   bytes" is right, but `rebalance_hedge` alone already does.
3. The interface's 6117 row says "(in the logs)"; the program logs the cap whenever
   `check_repay` refuses, on 6000 too [R, `handle_liquidate`]. With a probe above the cap, 6000
   cannot be the probe's answer: `check_repay` tests the cap first.
4. `Liquidated` carries no bonus: the profit uses the seizure itself, which is enough.
5. The client's `decodeMarginAccount` drops empty slots, so "slot" in the bot is the index among
   occupied slots, not the on-chain slot number.
6. A table built for one owner covers most of another owner's `rebalance_hedge` (535 bytes,
   "Coverage"): the expectation that any account outside the table stays `TOO_LARGE` is too
   pessimistic for accounts of the same pool and mint [E].

## Not built

- A sale exit (the `Exit` interface exists; `hold` is the only adapter) [D].
- Creating or extending a lookup table: the bot uses the configured one and never writes it; an
  account it does not cover enough is refused `TOO_LARGE` with that reason.
- Reading Phoenix's trader-list arena counts: the bot uses the client's header-only lists, as the
  keeper does.
- A decoder of the Phoenix hedge position: the trim is decided by simulating `rebalance_hedge`.

## Not proven

As written on 3 Dec, with what the mainnet run of 7 Dec (`liquidate-bot-2FxFC69R…`) changed:

- Nothing ran against an RPC endpoint: `chain.ts` (kit calls, the shape of simulation accounts,
  `getTransaction`, the confirmation loop) is typechecked, not executed. **Since 7 Dec:** its
  liquidation path ran once against mainnet, from the probe to the receipt; the hedge-first and
  trim paths did not.
- The account-coverage figure for another owner (535 bytes) is one measurement on the fixture's
  account with a table cut by hand; other accounts are inferred from it.
- The probe's readings are tested on logs written by hand in the runtime's format, not on a real
  simulation; the only program bytes used are the fixture's accounts, its recorded `liquidate`
  and its `Liquidated` event. **Since 7 Dec:** the mainnet run read the cap from a real
  simulation, on one account with one position.
- Send mode is tested against the fake chain with a generated in-memory key: no transaction was
  ever signed for a cluster. **Since 7 Dec:** one `liquidate` was signed and sent on mainnet.
- The hedge-first and trim paths, and an 8-position `liquidate`, are tested at the real limits
  with a synthetic table built from the fixture's accounts, on the fake chain: no RPC has
  resolved a table for these transactions, and the owner's real table was not read. Still true
  after 7 Dec: the mainnet transaction used no lookup table.
- Compute units on mainnet; the 40,000 CU for the account creation is the operator tool's budget,
  not a measurement. **Since 7 Dec:** one measurement, 288,477 units for a one-position
  `liquidate` whose collateral account already existed.
- The profit is at the program's valuation; no sale was simulated or made.
