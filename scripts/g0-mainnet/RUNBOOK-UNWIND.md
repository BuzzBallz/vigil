# Selling collateral to repay: the first real unwind

This runbook is for the person who signs. Follow it in order. Labels: **[E]** executed while this
tooling was written (2026-12-03), **[R]** read on a primary source, **[I]** inferred, **[A]**
assumption, **[D]** decision.

**On 3 Dec 2026, when this runbook was written, the Vigil program was not deployed.** Nothing in it could run end to end then. `unwind`,
`lut` (create or extend) and `hedge-cash` check the program account first and stop with
`ProgramNotDeployedError: the Vigil program BG3x… is not deployed on this cluster` (run read-only
against mainnet on 3 Dec 2026, exit code 1 for both [E]). Everything after that check has run only
in unit tests, against canned answers and an in-memory chain [E]. Your first `--send` will be the
first real one.

**Since then [E].** The paragraph above was written on 3 Dec, before the deploy. The program was
deployed on 4 Dec (`deploy-4fAngP3K…`). Four of the five commands below have since run on mainnet,
each with its receipt in `docs/receipts/`: `lut` created the table on 4 Dec
(`lookup-table-8f4MYFFq…`, 37 addresses, 6,949,440 lamports of rent); `unwind` sold 0.001 TSLAx and
repaid 0.359073 of debt in one transaction on 7 Dec (`unwind-5Eg4CcwN…`, 649 bytes, 50 accounts,
277,885 compute units, a partial sale, not a full exit); `lut --deactivate` and `lut --close` ran the
same day (`lookup-table-deactivate-ipDkxS7a…`, `lookup-table-close-55iPjzaJ…`), and the table's
6,949,440 lamports came back. `hedge-cash` has never been run on mainnet: on 7 Dec the rest of the
debt was repaid from the trading account (`repay-3GiTsh7d…`). The figures of record are in
`docs/launch-facts.md`, sections 3 and 4.

**Commands that touch real funds.** There are exactly five, and only with `--send`:

1. `pnpm run lut --send --keypair <path>` (section 3): creates Vigil's lookup table.
2. `pnpm run unwind ... --send --keypair <path>` (section 5): the sale and the repayment.
3. `pnpm run hedge-cash ... --send --keypair <path>` (section 6): the hedge account's cash.
4. `pnpm run lut --deactivate ... --send --keypair <path>` (section 9).
5. `pnpm run lut --close ... --send --keypair <path>` (section 9): the table's rent back.

Everything else reads, quotes or simulates. No other command reads a key.

**What leaves this machine.** The RPC receives read-only calls and simulations (and, with `--send`,
the signed transaction). The public quote service (`https://lite-api.jup.ag/swap/v1`) receives the
two mints, the amount, the slippage and, for the swap instructions, **the owner's public key**: it
needs it to name the owner's token accounts [D].

---

## 1. What the unwind is, and what it costs at the launch's size

One transaction, all or nothing (`docs/unwind.md`):

```text
SetComputeUnitLimit                  first
begin_unwind(amount)                 shares: escrow -> the owner's TSLAx account, health deferred
route setup                          creates the owner's USDC account if missing (idempotent)
route swap (one hop on the quote)    exactly `amount` TSLAx -> USDC, at least the minimum
repay(minimum, Wallet)               the program caps it at the debt; the rest stays in the wallet
end_unwind()                         C_init + E >= D, or nothing happened
```

The launch's case: about $25 of TSLAx escrowed, a debt of about 10 USDC.

| Quantity, 3 Dec 2026                          | Value                                                                        |
| --------------------------------------------- | ---------------------------------------------------------------------------- |
| 0.06 TSLAx, i.e. `--amount 6000000` raw units | quoted 25.577180 USDC through one Whirlpool hop [E]                          |
| Minimum the route guarantees at 50 bps        | 25.449294 USDC (`floor(quoted × 9,950 / 10,000)`) [E]                        |
| Repaid                                        | the whole 10 USDC debt (the minimum covers it) [I]                           |
| Stays in the owner's USDC account             | at least 15.449294 USDC [I]                                                  |
| Accounts locked                               | 48 of 64 (16 left) [E, offline, the canned route]                            |
| Size                                          | 682 of 1,232 bytes (550 left) with Vigil's table; 1,547 without [E, offline] |

Amounts are **raw units**: no decimals, no UI multiplier. TSLAx has 8 decimals and a ScaledUiAmount
multiplier, so a wallet shows a different number of "shares" than raw / 10^8 [R, program interface].
The command prints both the raw figure and raw / 10^8.

---

## 2. Before you start

These are other steps, with their own runbooks; the unwind needs all of them done:

- the program deployed at `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY` (`docs/g0-predeploy.md`);
- the pool initialised, TSLAx listed with a weight table;
- the owner's margin account opened and linked (`link_phoenix`), TSLAx deposited, USDC borrowed;
- the owner's TSLAx account (the associated token account under Token-2022) still open: the shares
  come back there before the swap sells them. The command refuses if it is closed.

`.env` is the one of the registration (section 6 of `RUNBOOK.md`): `SOLANA_RPC_URL`,
`VIGIL_PROGRAM_ID`, `VIGIL_OWNER_PUBKEY`, `APP_LOG_LEVEL`. The keypair is given on the command line
with `--keypair`, only with `--send`.

---

## 3. Vigil's lookup table

An unwind's Vigil part locks 35 accounts. As plain keys they alone would take 1,120 of the 1,232
bytes; the table replaces each by a one-byte index [E: 1,547 bytes without it, 682 with it].

Since 2026-12-03 the same table also serves the operator tool's hedge (`vigil rebalance-hedge`,
1,243 bytes without it, 318 with it; `vigil liquidate` with the trim, 1,422 and 466 [E, LiteSVM]):
it is created earlier in the launch, right after the deposit (`scripts/mainnet/GUARDED-LAUNCH.md`
5.4), and its address goes into `tools/vigil-cli/.env` as `VIGIL_LOOKUP_TABLE`.

### 3.1 Dry run

```sh
pnpm run lut
```

It prints the 37 addresses the table must hold (one position) and why each is there, the rent at the
live rate, and the two transactions (create plus 20 addresses, then 17 addresses), and it simulates
the first.

### 3.2 Send

Before you run it:

|                     | Amount                                                                                                                                   |
| ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| Spent for good      | 2 fees of 5,000 lamports: 0.00001 SOL [R, base fee]                                                                                      |
| Locked, recoverable | the table's rent: 1,240 bytes, 0.00694944 SOL at 5,080 lamports a byte (rate read on 3 Dec 2026) [E]; the command prints the live figure |
| At risk             | nothing: the table holds addresses, no funds; only the owner can extend, deactivate or close it                                          |

```sh
pnpm run lut --send --keypair ~/path/to/the-dedicated-wallet.json
```

Each transaction is simulated again just before it is signed. At the end the table is read back and a
receipt `docs/receipts/lookup-table-<signature>.json` is written. **Write down the table's address**
(line `use it`): every unwind needs it.

Getting the rent back after judging: section 9.

---

## 4. Dry run of the unwind

```sh
pnpm run unwind --lut <the table> --all
```

or, for a partial sale, `--amount <raw units>` instead of `--all`.

It reads the chain, simulates `view_health` for the debt `D`, asks the quote service for a route,
builds the transaction, checks it (below), simulates it, rebuilds it with the measured compute plus
25 % and simulates it again. Read, in its output:

- `debt now (D, rounded up)`: about 10 USDC.
- `comes back at least`: the route's minimum. With `--all` it must cover the debt, or the command
  refuses (`FULL_EXIT_NOT_COVERED`).
- `repaid at least`, `debt left at most`, `stays with the owner`.
- `price impact`, `slippage`, `below Vigil's valuation`: each against its cap.
- `accounts locked` (about 48 of 64) and `size` (about 682 of 1,232 bytes).
- `network fee`: 0.000005000 SOL without `--cu-price`.

What the command refuses before anything is signed, each with a code: no debt; an amount above the
position; a route that does not sell exactly the amount `begin_unwind` releases, or not into the
pool's USDC, or not exact-in; a route instruction whose minimum it cannot read; slippage above
`--max-slippage-bps` (default 100), price impact above `--max-price-impact-bps` (default 50), a price
more than `--max-discount-bps` (default 300) below Vigil's own valuation; any extra signer, cleanup or
foreign instruction in the route; a full exit the minimum does not cover; Vigil's table missing or
incomplete; more than 64 accounts; more than 1,232 bytes.

---

## 5. Send

Before you run it, at the launch's size (`--all`, 0.06 TSLAx, debt 10 USDC):

|                     | Amount                                                                                                                                                                                                                                                                                                             |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Spent for good      | the fee: 5,000 lamports (0.000005 SOL) [R, base fee], plus `--cu-price` × limit / 10^6 if you set one; spent once the transaction lands, whether it succeeds or fails. The sale's cost: the route pays below Vigil's valuation (8 bps on the canned quote against a 25.60 USDC valuation [I, synthetic valuation]) |
| Locked, recoverable | if the owner's USDC account does not exist, the route's setup creates it: 165 bytes of rent, about 0.0015 SOL at the rate of 3 Dec [I], back when the empty account is closed                                                                                                                                      |
| At risk             | the 0.06 TSLAx leave the escrow and are sold; the USDC that comes back (at least the minimum) pays the debt, the rest goes to the owner's USDC account. If the price moves before landing, see below                                                                                                               |

```sh
pnpm run unwind --lut <the table> --all --send --keypair ~/path/to/the-dedicated-wallet.json
```

The key must be the owner's (`VIGIL_OWNER_PUBKEY`), or the command stops before sending. The
transaction is the one simulated last. After confirmation the margin account is read back and a
receipt `docs/receipts/unwind-<signature>.json` is written (the quote, the terms, the signature, the
fee, the positions and debt shares after).

**If the price moves between the quote and the landing** [I, checked against the program and the
route's data, not on mainnet]:

- the swap would deliver less than the minimum: the route instruction fails its own check (it
  carries the quoted amount and the slippage, which the command reads and compares to the quote), the
  whole transaction is undone, `begin_unwind`'s transfer included: only the fee is spent;
- the swap passes but health after it is below the initial level: `end_unwind` fails (6089), the
  same: only the fee;
- the blockhash expires before landing: nothing ran, nothing is spent;
- the swap delivers more than the minimum: the surplus stays in the owner's USDC account.

---

## 6. A hedged account, and the hedge account's cash

If `E` is not zero or the position is hedged, `unwind` also prints a three-step plan:

1. `unwind` (section 5): the sale and the repayment;
2. a keeper's `rebalance_hedge` releases the short and returns its margin to the debt (anyone may send
   it; this tooling does not);
3. `hedge-cash`: the flat hedge account's cash comes out, debt first, the rest to the owner.

`docs/unwind.md` measured both orders on LiteSVM and they end at the same owner balance to the atom
[E, fixture]. Step 3 is also how any cash left in the hedge account after judging comes back.

### 6.1 Dry run

```sh
pnpm run hedge-cash --lut <the table>
```

It reads the hedge trader account and **refuses unless it is flat**: no perp entry in its position
map and no resting order (the program's own rule, `withdraw_from_hedge`, error 6123 [R]). The refusal
lists what is open, e.g. `perp asset 2: -7422 base lots (short)`. It refuses when the account holds
no cash. Then it simulates `view_health` for the debt and the withdrawal twice. It prints what the
program's own event reports in the simulation: what Phoenix lets out, what goes to the debt (capped
at what is owed) and what goes to the owner's USDC account, and the debt after.

The transaction uses Vigil's table. The 37 addresses `lut` puts in it already cover every account of
`withdraw_from_hedge` [E, offline]: 34 accounts locked, 316 bytes. Without the table it would be
1,243 bytes, 11 over the limit [E, offline]. After a full exit the margin account holds no position,
but `withdraw_from_hedge` still names one listed asset and its perp link. `lut` therefore always
covers TSLAx, held or not, and `hedge-cash --mint` picks the asset (default TSLAx).

### 6.2 Send

|                     | Amount                                                                                                                                                                      |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Spent for good      | the fee: 5,000 lamports [R, base fee]. Phoenix's withdrawal fee, if it charges one on this path: **not proven** (a forged fee was not charged on LiteSVM, `docs/unwind.md`) |
| Locked, recoverable | if the owner's USDC account does not exist, it is created first: about 0.0015 SOL of rent [I], back when the empty account is closed                                        |
| At risk             | nothing: the cash goes to the pool (debt) and to the owner's own account. If the hedge account changes before landing, the program refuses and only the fee is spent        |

```sh
pnpm run hedge-cash --lut <the table> --send --keypair ~/path/to/the-dedicated-wallet.json
```

The hedge account and the margin account are read back. A receipt
`docs/receipts/hedge-cash-<signature>.json` is written.

---

## 7. When something fails

| Message                                                                                | Meaning and fix                                                                                      |
| -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| `ProgramNotDeployedError`                                                              | The program is not deployed: nothing to do until it is.                                              |
| `UnwindStateError: no pool at ...` / `has no margin account`                           | The pool or the margin account does not exist yet.                                                   |
| `LookupTableError: ... does not exist: create it with pnpm run lut`                    | Section 3.                                                                                           |
| `UnwindRefusal: LOOKUP_TABLE_INCOMPLETE`                                               | A new position since the table was made: `pnpm run lut --lut <the table>` adds what is missing.      |
| `UnwindRefusal: SLIPPAGE_ABOVE_CAP`, `PRICE_IMPACT_ABOVE_CAP`, `PRICE_BELOW_VALUATION` | The market is thin now. Wait, or sell less. Raise a cap only knowingly.                              |
| `UnwindRefusal: TOO_MANY_ACCOUNTS` / `FOREIGN_INSTRUCTION`                             | The route is too large or creates an intermediate account. Lower `--max-accounts`, or sell less.     |
| `UnwindRefusal: FULL_EXIT_NOT_COVERED`                                                 | The minimum does not cover the debt: sell part (`--amount`), or repay some USDC first.               |
| `SimulationError: instruction n (vigil end_unwind()) fails with custom error 6089`     | Health after the sale would be below initial: sell more.                                             |
| `NOT CONFIRMED: ... failed on chain`                                                   | The transaction landed and failed: only the fee was spent; nothing else moved.                       |
| `HedgeNotFlatError: the hedge account is not flat ...`                                 | A short or an order is still open (listed). Wait for the keeper's `rebalance_hedge`, then run again. |
| `NothingToWithdrawError`, or `custom error 6021`                                       | The hedge account has no cash Phoenix lets out. Nothing to do.                                       |
| `LookupTableError: ... can be closed in N slots (about S s)`                           | Deactivated too recently: run `--close` again after that.                                            |
| `LookupTableError: ... is still active: deactivate it first`                           | Section 9, step 1.                                                                                   |
| `NOT CONFIRMED: the blockhash expired`                                                 | Nothing ran. Run again.                                                                              |
| `receipt NOT WRITTEN`                                                                  | The transaction is confirmed; save the printed figures by hand.                                      |

---

## 8. What this does not prove

- Nothing on mainnet: the program is not deployed; no real route has run between `begin_unwind` and
  `end_unwind`; the mainnet compute of the whole transaction is not measured.
- That the route program enforces `quoted × (1 − slippage)` with the rounding assumed here (floor):
  read from its instruction data, not from its source [I].
- That the quote service's `priceImpactPct` is a fraction (0.01 = 1 %): inferred from measured
  values [I]. The valuation cap does not depend on it.
- The quote service says its API is no longer actively maintained and superseded by a newer one [R,
  its documentation, 3 Dec 2026]. A change of shape makes the command refuse, not guess.
- `hedge-cash`, `lut --deactivate` and `lut --close`: run only offline, against canned answers and a
  throwaway key [E]. `CreateLookupTable` was accepted by the mainnet program in a read-only
  simulation, up to the rent transfer [E]. `ExtendLookupTable`, `DeactivateLookupTable` and
  `CloseLookupTable` have not run on chain.
- What Phoenix lets out of a flat hedge account on mainnet (Hawkeye's `withdrawable_collateral`), and
  whether Phoenix charges a withdrawal fee on that path.

---

## 9. Getting everything back

After judging (the program's closing is planned after 15 Dec), in this order:

1. **The debt and the collateral.** `unwind --all` (section 5) leaves the escrow empty and the debt
   at zero. With no debt, plain `withdraw_collateral` also returns collateral (not part of this tooling).
2. **The hedge account's cash.** `hedge-cash` (section 6), once the hedge account is flat. The cash
   comes back to the owner's USDC account, the debt first if any is left.
3. **The lookup table's rent.** Two commands, 512 slots apart:

   ```sh
   pnpm run lut --deactivate --lut <the table>
   pnpm run lut --deactivate --lut <the table> --send --keypair ~/path/to/the-dedicated-wallet.json
   ```

   Then, at least 512 slots later (about 3.5 minutes at 400 ms a slot [I]):

   ```sh
   pnpm run lut --close --lut <the table>
   pnpm run lut --close --lut <the table> --send --keypair ~/path/to/the-dedicated-wallet.json
   ```

   The rule is the program's [R: `solana-program/address-lookup-table`, `program/src/processor.rs`,
   `get_lookup_table_status` and `process_close_lookup_table`, read on 3 Dec 2026; the program on
   mainnet is that Core BPF program, owner `BPFLoaderUpgradeab1e…`, read on chain the same day [E]].
   A table can be closed only once its deactivation slot has left the SlotHashes sysvar (512
   entries). The program refuses with "Table cannot be closed until it's fully deactivated in N
   blocks" before that. `--close` reads the sysvar first and says how many slots remain instead of
   failing. Neither command needs the Vigil program: they work after it is closed.

|                | Amount                                                                                                                                                                                  |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Comes back     | **all of the table's lamports** to the owner (the recipient is the owner's wallet): 0.00694944 SOL for 37 addresses at the rate of 3 Dec [E, offline]; `--close` prints the live figure |
| Spent for good | the fees: 2 to create the table, 1 to deactivate, 1 to close, 5,000 lamports each (0.00002 SOL in all) [R, base fee]                                                                    |
| Gone for good  | the table's address: a table can never be re-created at the same address [R]. A deactivated table can no longer be extended, and `unwind` and `hedge-cash` refuse it                    |

What stays on chain for good, outside this tooling:

- **The two Phoenix trader accounts' rent**, about 0.028 SOL each: not recoverable with any public
  tool today (`RUNBOOK.md`, section 11).
- **The program's rent** (about 3.62 SOL) comes back only when the program itself is closed by its
  upgrade authority. That is a separate step, not part of this tooling.
- **Every fee paid.**
- Rent of token accounts the owner keeps open (the USDC account, the TSLAx account): back when the
  owner closes them empty.
