# Guarded launch: the operator steps after the deploy

This runbook is for the person who signs. It follows `DEPLOY.md` and uses the operator tool
`vigil` (`tools/vigil-cli`). Follow it in order; every command is in its own block. Nothing here
has been run against mainnet: the whole sequence below ran, **at these amounts**, on LiteSVM with
the mainnet Phoenix binaries (`tools/vigil-cli/tests/minimal_launch.rs`, section 11), and only
`check-config` and `markets` were run, read-only, against mainnet [E, 2026-12-02]. The lookup table
of 5.4 is the exception: on LiteSVM its bytes were put into the world, its creation by `lut` was not
run there.

**Sized on 2026-12-03 to the smallest amounts that still exercise every step** [D, the owner's
figures]: the pool is capped at **25 USDC** by the program, **25 USDC** is lent, about **$25 of one
stock token** (TSLAx) is the collateral, **10 USDC** is borrowed, a **25% carry floor** opens a hedge
of about $6, and everything is wound down. What the owner cannot get back is listed in section 7.9:
about 0.021 SOL of rent, 0.00014 SOL of fees, at most a few hundred USDC atoms of reserve and rounding, and Phoenix's
trading frictions (cents).

**Since then [E].** The two paragraphs above were written before the launch. It ran on mainnet from
4 to 7 Dec 2026 at a smaller size than planned: the program capped lending at 12 USDC and debt at
5.5 USDC (`set-lending-5MvQeQmd…`), 12 USDC was lent, 0.02619886 TSLAx was escrowed, 4 USDC was
borrowed, and the carry floor was 50%. Both hedge transactions were sent by hand
(`rebalance-hedge-nrLqsmF5…` on 4 Dec, `rebalance-hedge-3BsRvoXL…` on 7 Dec); no top-up was sent
(section 6.3 did not run). The exit on 7 Dec had its own runbook, `scripts/mainnet/MONDAY.md`, and
went beyond section 7: it added one liquidation, staged by lowering the weights for four and a half minutes, and a
sale of collateral to repay. One wallet played every role. Every receipt is in `docs/receipts/`,
and the figures of record are in `docs/launch-facts.md`.

Labels: **[E]** executed while this was written, **[I]** inferred, **[D]** decision.

**How the tool protects you.** Every state-changing command prints what it will do (the
instruction, every account with its role, amounts in USDC and token units, who signs, the
compute-unit limit), then checks that the endpoint is mainnet-beta (genesis hash), that the
program at `VIGIL_PROGRAM_ID` is the binary you verified (`VIGIL_PROGRAM_SHA256`), that the
amounts are within `VIGIL_MAX_USDC_PER_COMMAND`, then **simulates** the transaction and prints its
compute units, the balance changes of your wallet and of the pool, and the program's logs and
error name if it fails. It refuses if any of these fails. Without `--send` it stops there and
nothing is signed: the keypair file is not even read. With `--send` it repeats every check, reads
the keypair, refuses a key other than `VIGIL_SIGNER_PUBKEY`, signs, sends, waits for confirmation,
reads the changed accounts back and writes a receipt under `docs/receipts/`
(`<command>-<signature prefix>.json`, format in `docs/receipts/README.md`).

**The rule of this runbook [D]: run every command once without `--send`, read the output, then
run the same command with `--send`.** Only the `--send` blocks are written below; the dry run is
the same line without `--send`. A dry run costs nothing.

Exit codes: 0 done; 1 refused or failed (the last line, `REFUSED OR FAILED: ...`, says which
check); 2 the configuration is incomplete or invalid (every problem listed).

**Commands that move real funds** are every `--send`: each pays a 5,000-lamport fee and some create
accounts (rent). Those that move USDC or tokens are marked **MOVES USDC** or **MOVES TOKENS**.

Every rent figure below is `(bytes + 128) × 5,080` lamports, mainnet's rate on 2026-12-02 [E]; the
dry run's `signer SOL` line shows the live figure. The "dry run, expected" blocks are the tool's
output on LiteSVM at the fixture's prices (TSLAx valued on the fixture's SOL perp at $150, so the
token amounts there differ from mainnet's; the USDC amounts are the same).

---

## 1. Before you start

- `DEPLOY.md` is done: `program show` gives the wallet as upgrade authority, the dump's hash
  equals the build's.
- The mainnet half of G0 (the project's first check, that a program-derived address can own and
  fund a Phoenix trader account), step 1, is done: the two Phoenix trader accounts of **this wallet as owner**
  are registered and activated (`scripts/g0-mainnet/RUNBOOK.md`, its receipts in `docs/receipts/`;
  their rent, 2 × 0.027879040 SOL, is already spent). Without them `link-phoenix` is refused.
  **Whether Phoenix's onboarding activates accounts whose authorities are our PDAs is the open
  question of that check**; this runbook cannot go past section 5.1 until it is answered
  yes.
- The geography rule applies to the wallet's owner: the union of the exclusions of Phoenix and of
  the token issuers.

**What the wallet must hold before section 4, beyond the deploy** [E on LiteSVM for the amounts,
I for mainnet's frictions]:

| Asset | Hold          | Why                                                                                                                                                                                                                                                                                                          |
| ----- | ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| SOL   | **0.03**      | 0.020645120 rent of Vigil's accounts that stay (7.9), 0.001021080 of allowlist rent (back at 7.7), 0.006949440 of lookup-table rent (back at 7.8), 28 fees × 5,000 = 0.000140000; peak need 0.028755640, the rest (0.001244360) is margin [I: the table added 0.006969440 on 2026-12-03]                     |
| USDC  | **28**        | 25 lent (back at 7.6) + the debt the trading account does not repay (1.057188 on LiteSVM: interest, the hedge's cost, the trade's cost) + 1.00 in case Phoenix charges its 0.50 USDC withdrawal fee on the two withdrawals before `repay all` (unproven, 10)                                                 |
| TSLAx | **about $25** | `ceil(25 × 10^8 / (mark × multiplier))` raw units: **0.05910026 TSLAx (5,910,026 raw) at the 2026-12-02 mark of $423.01** and multiplier 1 (the fixture's copy of the mainnet mint has 1; the deposit's dry run prints the value, it must read at least 25.000000 USD). Acquiring it is outside this runbook |

That is the whole amount exposed (the launch cap). Everything except section 7.9 comes back.

Set the path in every new terminal, at the repository root:

```bash
export PATH="$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
```

Build the tool and run its tests (offline, about a minute after the first build):

```bash
cargo build -p vigil-cli
```

```bash
cargo test -p vigil-cli
```

---

## 2. Configure

```bash
cp tools/vigil-cli/.env.example tools/vigil-cli/.env
```

Edit `tools/vigil-cli/.env`:

```text
SOLANA_RPC_URL=https://api.mainnet-beta.solana.com
SOLANA_CLUSTER=mainnet-beta
VIGIL_PROGRAM_ID=BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY
VIGIL_PROGRAM_SHA256=<the program-hash of DEPLOY.md section 3>
VIGIL_USDC_MINT=EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v
VIGIL_SIGNER_PUBKEY=<the wallet's public key>
VIGIL_KEYPAIR_PATH=~/.config/solana/vigil/g0-wallet-keypair.json
VIGIL_MAX_USDC_PER_COMMAND=26
VIGIL_LOOKUP_TABLE=
APP_LOG_LEVEL=info
```

- `VIGIL_PROGRAM_ID` must equal `declare_id!`; the tool refuses anything else.
- `SOLANA_RPC_URL`: if your provider's URL carries an API key, `.env` holds a secret (it is ignored
  by git); the tool never prints, logs or stores the URL.
- **`VIGIL_MAX_USDC_PER_COMMAND=26`** [D]: just above the largest single amount of the launch. The
  ceiling applies to declared USDC amounts, to a collateral move's value at Phoenix's oracle, to an
  order's notional at its limit and to the simulated change of the wallet's and the pool's USDC
  accounts. The largest are `lend 25` (25.000000), `redeem all` (25.001742 on LiteSVM after a day of
  interest), the deposit and the withdrawal of the collateral (about 25 USD; the withdrawal is valued
  at the day's price, so a TSLA rise above 4% since the deposit makes `withdraw` refuse: raise the
  ceiling to 27 for that command only). Nothing else moves more than 10.
- The keypair path is read only by a command run with `--send`.
- **`VIGIL_LOOKUP_TABLE` stays empty until 5.4**, which creates Vigil's address lookup table and
  gives its address. Until then `check-config` says `lookup table : not configured`, and every
  command before section 6 is unaffected: the tool reads the table only for a transaction that is
  above Solana's 1,232-byte packet limit as a legacy transaction [D].

Check the configuration against the chain (read only):

```bash
./target/debug/vigil check-config
```

Expected [E, read-only run on 2026-12-02, before the deploy]:

```text
=== check-config ===
cluster                           : mainnet-beta (genesis 5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d): as configured
USDC mint                         : EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v: SPL Token, initialized, 6 decimals
Phoenix perp asset map            : 2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC: 115 perps
Phoenix trader index              : GTI 1 account(s), ATB 1 account(s) (from the headers' num_arenas)
program                           : not usable yet (program refused: no account at BG3x...: not deployed)
pool                              : not created yet
```

After the deploy, `program` must read `deployed, sha256 <your hash>`. Then:

```bash
./target/debug/vigil program-check
```

```bash
./target/debug/vigil markets
```

Expected: the TSLA perp at map entry 42, `5/5` fresh oracle writes, mark age a few slots,
`external` during US hours and `internal` on the weekend, flags `none` in `OPEN` [E, read-only
run on 2026-12-02 at 10:20 ET: TSLA mark 423.01, index 423.01, one lot 0.001 share, tick $0.01].
Do not go on with a token whose row shows `STALE` or `DEVIATION`. **Write down the mark: the
deposit (5.3) and the escrow cap (4.4) are computed from it.**

Print the whole plan once (offline; rent at 5,080 lamports per byte):

```bash
./target/debug/vigil plan bootstrap
```

`plan onboard`, `plan hedge` and `plan wind-down` print the rest. Their amounts are the ones below
(`tools/vigil-cli/src/commands/plan.rs`, `LAUNCH_*`, the same constants the LiteSVM test runs).

---

## 3. When to run it

Run sections 4 to 7 on a weekday in the cash session (`OPEN`, 15:30 to 22:00 Paris), outside a
TSLA earnings window: the price is external, the oracles live, and Hawkeye can value the hedge
account. Outside it Phoenix may price internally (band, last known index); the tool shows it
(`markets`, `status`) and the program's rules apply, but nothing of that regime has run on mainnet
with this program. Sections 5.5 to 7.3 take a few minutes; every hour the debt is open leaves
about 8 atoms of reserve in the pool (7.9).

---

## 4. Bootstrap the pool

### 4.1 Create the pool

```bash
./target/debug/vigil init-pool --send
```

Dry run, expected (LiteSVM run, addresses shortened):

```text
=== init-pool ===
mode                              : DRY RUN (nothing is signed, nothing is sent)
what                              : create the USDC pool, its USDC vault and PhUSD transit (guarded, launch lending parameters: 200 USDC lending cap, no borrowing until the caps are raised)
compute-unit limit                : 80000 (interface document: InitPool)
instruction 0                     : init_pool (13 accounts)
program binary                    : sha256 <HASH> as configured; upgrade authority <WALLET>
simulation (unsigned, signatures not verified)
  outcome                         : success, 49049 compute units
  events                          : PoolInitialized
DRY RUN: every check passed; nothing was signed, nothing was sent. Add --send to sign and send.
```

- Costs for good: 0.006024880 SOL of rent (pool 472 B, USDC vault 165 B, PhUSD transit 165 B) and
  the fee. Locks: nothing else.
- Refused before simulating if the wallet is not the upgrade authority.
- Receipt `init-pool-<sig>.json`; `state.after.pool.state` shows `guarded: true`,
  `maxTotalLent: "200000000"`, both debt caps `"0"`.

### 4.2 Lower the caps to the launch's

```bash
./target/debug/vigil set-lending --max-total-lent 25 --max-total-debt 11 --max-debt-per-account 11 --send
```

Dry run, expected [E, LiteSVM]:

```text
max total lent (USDC)             : 200.000000 -> 25.000000
max total debt (USDC)             : 0.000000 -> 11.000000
max debt per account (USDC)       : 0.000000 -> 11.000000
borrowing ceiling (utilisation)   : 5000 bps
  outcome                         : success, 13115 compute units
  events                          : LendingParamsSet
```

The figures [D]:

- **Lending 25 USDC**: the owner's cap. `lend` is refused (6078 `LendCapExceeded`) when
  `ceil(A) + amount > 25 USDC`: 25.000000 passes, 25.000001 is refused, and after the lend one atom
  more is refused [E, LiteSVM dry runs].
- **Debt 11 USDC, pool and account alike**: the borrow (10), the hedge's margin at the 25% floor
  (0.623094 on mainnet at $423.01; 0.736500 on LiteSVM) and room for one top-up (0.376906 on mainnet:
  enough for a TSLA rise of about 5% while hedged; on LiteSVM a +2.67% move took 0.247257 and left
  0.016243). Interest may take the debt above a cap; a cap never blocks a repayment. With one
  account, the two caps are the same number; the account cap answers first (6084
  `AccountDebtCapExceeded`: after the borrow of 10, borrowing 1.000000 passes and 1.000001 is
  refused [E, LiteSVM dry runs]).
- **The borrowing ceiling stays at 50%**: 10 borrowed of 25 is 40%. At these caps the ceiling cannot
  bind (11 of 25 is 44%); it would need a debt cap above 12.5. The hedge's margin is not bound by
  it.
- Costs for good: the fee. Receipt `set-lending-<sig>.json`.

### 4.3 The calendar

```bash
./target/debug/vigil init-calendar --send
```

Writes `tests/fixtures/calendar/nyse-2026-12_2027-12.json`: coverage 2026-12-01 to 2027-12-31, 11
closures, 2 early closes. Costs for good: 0.002230120 SOL of rent (311 B) and the fee. Receipt
`init-calendar-<sig>.json`. After 2027-12-31 the calendar no longer covers now and borrowing freezes
(`CLOCK_UNAVAILABLE`); extending it is `append_calendar`, which this tool does not expose yet.

### 4.4 List TSLAx on the TSLA perp with an escrow cap just above the deposit, then write its weights

The cap is in token units: the deposit of 5.3 rounded **up** to 0.001 token. At $423.01 the deposit
is 0.05910026 TSLAx, so the cap is **0.06** (about $0.38 above the deposit). If the price on the day
makes the deposit cross a multiple of 0.001, take the next one.

```bash
./target/debug/vigil list-asset TSLAx --cap 0.06 --send
```

The dry run names the mint (`XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB`, Token-2022, 8 decimals,
checked against the calibration), the perp (`TSLA`, entry 42, its orderbook and spline collection
`["spline", orderbook]` under Phoenix), and `deposit cap : 0.06000000 TSLAx`. It refuses a token the
calibration does not list (`NVDAon`). Costs for good: 0.003362960 SOL of rent (asset 534 B) and the
fee. Receipt `list-asset-<sig>.json`. A deposit one raw unit above the cap is refused (6042
`CapExceeded`); exactly up to the cap passes [E, LiteSVM dry runs].

```bash
./target/debug/vigil set-weights TSLAx --send
```

Writes the calibration's weight table and hedge parameters for TSLAx with the file's version (2) and
hash (`9f3b8e79...7549`), so the pool's `riskParamsHash` becomes the file's. The slippage cap (100
bps) and the rebalance fee (0) are policy, not in the file: `--max-slippage-bps`,
`--rebalance-fee-bps`. Costs for good: the fee. Receipt `set-weights-<sig>.json`.

What `risk/out/risk-params.json` writes for the launch's tokens (tier 0, below $10,000, initial /
maintenance, bps of value; hedge margin bps of the hedged notional) [E, read from the file]:

| Token | OPEN        | WEEKEND     | EVENT       | Hedge margin OPEN | Hedge margin WEEKEND | `liq_bonus_bps` |
| ----- | ----------- | ----------- | ----------- | ----------------- | -------------------- | --------------- |
| TSLAx | 8602 / 9147 | 7788 / 8929 | 4608 / 6812 | 982 / 694         | 1829 / 1352          | 164             |
| NVDAx | 8276 / 8984 | 5781 / 8470 | 2114 / 5399 | 1386 / 939        | 2696 / 1564          | 84              |
| SPYx  | 9060 / 9442 | 8499 / 9199 | 8494 / 9194 | 506 / 411         | 1175 / 984           | 115             |

EXTENDED and NIGHT carry OPEN's weights; the hedged weight in OPEN is 9363 / 9539 (TSLAx).

**For NVDAx or SPYx instead of TSLAx** [I, at the 2026-12-02 marks NVDA 150.36 and SPY 738.31,
lots of 0.001 share assumed: check `markets`]: replace `TSLAx` in every command and the perp is the
calibration's (`NVDA`, `SPY`).

- NVDAx: deposit 0.16626763 (16,626,763 raw), cap 0.167; `C_init` $20.69 at OPEN, so borrowing 10 is
  fine, **but its EVENT row (21.14%) gives $5.29: inside an NVDA earnings window the borrow is
  refused (6089) above about 5 USDC**, so check `clock`. The 25% floor is 42 lots ($6.32), margin
  0.875276 USDC; the 11 USDC caps still fit (room 0.12 for a top-up: take 11.5 if you want the
  same room as TSLAx).
- SPYx: deposit 0.03386112 (3,386,112 raw), cap 0.034; `C_init` $22.65. The 25% floor is 9 lots
  ($6.64), margin 0.336227 USDC, **below Phoenix's 0.50 withdrawal fee**: to keep the margin above
  it, as for TSLAx, the floor must be **3900** bps (14 lots, $10.34, margin 0.523019).

### 4.5 Allowlist the one owner

```bash
./target/debug/vigil allow <WALLET> --send
```

The wallet is lender and borrower: one entry covers `lend`, `open-account`, `deposit`, `borrow`
while the pool is guarded. Locks 0.001021080 SOL of rent (73 B), back at 7.7. Receipt
`allow-<sig>.json`.

### 4.6 Lend 25 USDC

**MOVES USDC**: 25 USDC from the wallet into the pool.

```bash
./target/debug/vigil lend 25 --send
```

Dry run, expected [E, LiteSVM, wallet holding 28]:

```text
what                              : lend 25.000000 USDC into the pool against shares
pool cap                          : max total lent 25.000000 USDC
ceiling                           : 26.000000 USDC per command: amounts within it
  outcome                         : success, 30145 compute units
  signer USDC                     : 28.000000 -> 3.000000 USDC (-25.000000)
  pool USDC vault                 : 0.000000 -> 25.000000 USDC (+25.000000)
  events                          : Lent
```

- Costs for good: 0.001102360 SOL of rent (lender position 89 B) and the fee. Locks 25 USDC until
  7.6.
- Receipt `lend-<sig>.json`: `state.after.pool.state.ledger.cash` is `"25000000"`, the position
  holds 25,000,000,000 shares (`floor(25,000,000 · 1,000 / 1)`).

```bash
./target/debug/vigil status
```

---

## 5. Onboard the borrower (the same wallet)

### 5.1 Open the margin account

```bash
./target/debug/vigil open-account --send
```

Creates the margin account and its trade PhUSD account; the dry run prints the two authority PDAs
that were registered on 2 Dec (`scripts/g0-mainnet`). Costs for good: 0.004897120 SOL of rent (margin account 543 B, trade PhUSD
165 B) and the fee. Receipt `open-account-<sig>.json`.

### 5.2 Link the two Phoenix accounts

```bash
./target/debug/vigil link-phoenix --send
```

Refused before simulating if either trader account does not exist. The program checks both
(capabilities `0x3c`, `max_positions` 32 to 128, the swap-disable bit, no stranger as delegate)
and makes the wallet position authority of the trading account. Costs for good: the fee. Receipt
`link-phoenix-<sig>.json`; `state.after` shows `linked: true` and the trading account's
`positionAuthority` = the wallet.

Not proven on mainnet: the capability mask was only tested on forged bytes and on the fixture's
accounts (decisions of 2 Dec); a really activated account is the first test of it.

### 5.3 Deposit about $25 of TSLAx

**MOVES TOKENS**: from the wallet into the escrow. Recompute on the day:
`raw = ceil(25 × 10^8 / (mark × multiplier))`, written with 8 decimals; at $423.01:

```bash
./target/debug/vigil deposit TSLAx 0.05910026 --send
```

Dry run, expected (LiteSVM: 0.16666667 TSLAx at the fixture's $150):

```text
what                              : deposit 0.16666667 TSLAx into the escrow
value at Phoenix's median oracle  : 25.000000 USD
escrow                            : <ESCROW> (created now)
  outcome                         : success, 64155 compute units
  signer token account            : ... (-0.16666667)
  escrow                          : 0.00000000 -> 0.16666667 raw/10^d (+0.16666667)
  events                          : CollateralDeposited
```

The value line must read at least `25.000000 USD`; if it is lower, the multiplier is not 1: divide by
it. Costs for good: 0.001539240 SOL of rent (Token-2022 escrow 175 B) and the fee. Locks the tokens
until 7.4. Receipt `deposit-<sig>.json`.

Not proven on mainnet: LiteSVM ships Token-2022 11.0.0, mainnet's build may differ.

### 5.4 Vigil's address lookup table

**Why** [E on LiteSVM, I on mainnet]: `rebalance-hedge` (section 6) is **1,243 bytes as a legacy
transaction** (34 accounts), 11 above Solana's packet limit of 1,232 bytes. An endpoint refuses it
at simulation and at send; LiteSVM does not enforce the limit, which is how the earlier rehearsals
passed with it. Through a lookup table that holds the owner's and the pool's accounts, each of them
costs one byte instead of 32: the hedge becomes a v0 transaction of **318 bytes**, 3 accounts static
(the wallet, the Vigil program, the compute budget) and 31 through the table. The account count is
the same on mainnet (one GTI and one ATB account, `check-config` of 2026-12-02), hence the same
sizes [I]. Every other command of this runbook fits as legacy (the largest, `withdraw-cash`, is
1,150 bytes) and stays the legacy transaction it was: the tool switches to v0 only above the limit
[D].

The table is created by the TypeScript tool of the unwind (`scripts/g0-mainnet`, command `lut`,
`RUNBOOK-UNWIND.md` section 3), which reads the margin account and its positions: run it **after
the deposit** (5.3), when the margin account holds TSLAx. Its own `.env` is the registration's
(`SOLANA_RPC_URL`, `VIGIL_PROGRAM_ID`, `VIGIL_OWNER_PUBKEY` = the wallet, `APP_LOG_LEVEL`); the
keypair is given on the command line, with `--send` only.

Dry run (prints the 37 addresses and why each is there, the rent at the live rate, the two
transactions, and simulates the first):

```bash
pnpm --filter @vigil/g0-mainnet run lut
```

|                     | Amount                                                                                                                         |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| Spent for good      | 2 fees of 5,000 lamports: 0.00001 SOL                                                                                          |
| Locked, recoverable | the table's rent: 1,240 bytes, 0.006949440 SOL at 5,080 lamports a byte; back at 7.8 (deactivate, wait about 513 slots, close) |
| At risk             | nothing: the table holds addresses, no funds; only the wallet (its authority) can extend, deactivate or close it               |

**MOVES SOL** (rent and fees only).

```bash
pnpm --filter @vigil/g0-mainnet run lut --send --keypair ~/.config/solana/vigil/g0-wallet-keypair.json
```

Write the table's address (line `table`) into `tools/vigil-cli/.env`:

```text
VIGIL_LOOKUP_TABLE=<the table's address>
```

Then, one slot later at least (the program makes an extension's addresses usable from the next
slot; the tool refuses a table extended in the current slot):

```bash
./target/debug/vigil check-config
```

Expected: `lookup table : <TABLE>: active, 37 addresses, authority <WALLET>, 6949440 lamports`.

What was verified [E, 2026-12-03, `tools/vigil-cli/tests/lookup_table.rs` and
`minimal_launch.rs`]: the 37 addresses `lut` computes (its own functions, run under node) equal,
address by address and in order, the list the Rust tests build from the same derivations; with
exactly those addresses for this owner and TSLAx, the three `rebalance-hedge` of section 6 go
through the table and the launch ends in the same state, to the atom, as before; the hedge PhUSD
account is in the table before it exists (5.4 comes before the first hedge creates it), and the
first hedge creates it through the table: an address need not exist to be listed. **Not verified**:
the `lut` command itself on any cluster (only against canned answers; its `CreateLookupTable` was
simulated on mainnet up to the rent transfer, `RUNBOOK-UNWIND.md` section 8).

### 5.5 Buying power, then borrow 10 USDC

```bash
./target/debug/vigil clock
```

A table: buying power (`C_init + E - D`) now and under `OPEN`, `EXTENDED`, `NIGHT`, `WEEKEND` and
`EVENT`, read by simulating `view_health` (nothing sent). Expected for $25 of TSLAx [I, from the weights]: `C_init`
21.505000 under `OPEN` (86.02%), 19.47 under `WEEKEND`, 11.52 under `EVENT`: all above 10.

**MOVES USDC**: 10 USDC from the pool into the Phoenix trading account.

```bash
./target/debug/vigil borrow 10 --send
```

Dry run, expected [E, LiteSVM]:

```text
what                              : borrow 10.000000 USDC from the pool into the Phoenix trading account
health now                        : C_init 21.505000 + E 0 - D 0.000000 = 21505000 USD of headroom
  outcome                         : success, 133267 compute units
  pool USDC vault                 : 25.000000 -> 15.000000 USDC (-10.000000)
  events                          : Borrowed
```

- Utilisation after: 10 / 25 = 40%, under the 50% ceiling. Refused in simulation above the
  per-account cap (6084), the pool's (6085), the ceiling (6088) or below the initial level after
  (6089).
- Costs for good: the fee. Locks: 10 USDC of debt, held as cash in the trading account. Receipt
  `borrow-<sig>.json`.

### 5.6 Trade natively

The wallet places an immediate-or-cancel order straight on Phoenix as position authority of its
trading account; Vigil is not in the path. One TSLA lot is 0.001 share (about $0.42); the limit is
in USD per share, a multiple of the $0.01 tick. Buy 2 lots (about $0.85) with the limit about 1%
above the ask (`markets` shows the mark).

**MOVES FUNDS on Phoenix**: opens a position with the trading account's borrowed cash (fees and
price risk on it).

```bash
./target/debug/vigil trade TSLA --side buy --lots 2 --limit-usd <MARK x 1.01, two decimals> --send
```

The dry run shows the notional at the limit (about 0.85 USD) and Phoenix's own simulation. If
Phoenix refuses the size as too small, the simulation fails with its error and nothing is sent:
raise `--lots` one at a time (the trading account holds 10 USDC). Costs for good: the fee, half the
spread and Phoenix's taker fee (3.5 bps, about 0.0003 USDC). Receipt `trade-<sig>.json`.

Not proven: Phoenix's minimum order size on mainnet; the 330,000 compute-unit limit for a mainnet
market order is twice what our read-only mainnet measurements of 1 to 2 Dec 2026 found (164k).

---

## 6. One carry-floor hedge, a top-up if the price requires it, and its release

The owner asks for a minimum hedged share of the position (the carry floor); anyone's
`rebalance-hedge` then shorts the TSLA perp to it, with margin lent by the pool into the hedge
account and booked as the owner's debt.

**Why 25% [D]**: it gives a hedge of a few dollars whose margin is above Phoenix's 0.50 USDC
withdrawal fee. With $25 at $423.01: `ceil(25 × 0.25 / 0.42301)` = **15 lots** ($6.35), margin
`ceil(15 × 0.42301 × 9.82%)` = **0.623094 USDC** (TSLAx's `OPEN` initial hedge margin) [E, the
program's own `floor_lots` and `required_margin` in `tests/minimal_launch.rs`]. A 20% floor would
be 12 lots and 0.498475 USDC: the program accepts it and releases it whole, but if Phoenix charges
its fee on the margin's withdrawal (unproven, section 10) less than nothing would come back.

### 6.1 Set the floor

```bash
./target/debug/vigil set-hedge-floor TSLAx 2500 --send
```

Raising the floor is refused unless the pool can lend the whole margin now (6083, 6081, 6084, 6085):
10 + 0.62 is within the 11 USDC caps. Costs for good: the fee. Receipt `set-hedge-floor-<sig>.json`.

### 6.2 Open the hedge

**MOVES USDC**: the hedge margin, from the pool to Phoenix.

```bash
./target/debug/vigil rebalance-hedge --owner <WALLET> TSLAx --send
```

Dry run, expected [E, LiteSVM: 5 lots of the fixture's $1.50 lot, margin 0.736500]:

```text
short now                         : 0 base lots
carry floor                       : 2500 bps
health now                        : healthy true initial ok true debt 10.000000 USDC
compute-unit limit                : 750000 (interface document: RebalanceHedge)
transaction size                  : 318 of 1232 bytes, v0 with lookup table <TABLE> (34 accounts: 3 static, 31 through the table; 1243 bytes as legacy)
  outcome                         : success, about 281000 compute units
  pool USDC vault                 : 15.000000 -> 14.263500 USDC (-0.736500)
  events                          : HedgeRebalanced
```

Without `VIGIL_LOOKUP_TABLE` (5.4) the dry run stops before simulating: `refused before simulating:
the transaction is 1243 bytes, above Solana's limit of 1232 bytes (34 accounts); no lookup table is
configured ...` (section 9). On mainnet: 15 lots short, `pool USDC vault` −0.623094. Costs for good: 0.001488440 SOL of rent
(the hedge PhUSD account, 165 B, created by this first call) and the fee. Locks 0.623094 USDC of
margin in the hedge account, as debt. Receipt `rebalance-hedge-<sig>.json`: its `HedgeRebalanced`
event (base64 in `transaction.events`) holds the lots, the fill, the margin added. A second call is
refused in simulation with `NothingToRebalance` (6096), nothing sent.

```bash
./target/debug/vigil status
```

The health view shows the hedged notional on the TSLAx position.

### 6.3 Top it up, only if a move requires it

The margin is topped up when it falls below TSLAx's `OPEN` maintenance hedge margin (6.94% of the
hedged notional): with 15 lots, after a TSLA rise of about 2.7% [I]. Run the same command; the dry
run says whether there is anything to do (`NothingToRebalance` 6096 when not, nothing sent):

```bash
./target/debug/vigil rebalance-hedge --owner <WALLET> TSLAx --send
```

**MOVES USDC** when it goes through: the margin back to 9.82% of the notional at the new price,
lent by the pool as debt, no size change [E, LiteSVM: +2.67%, top-up 0.247257 USDC, lots unchanged].
The 11 USDC caps leave room for a top-up after a rise up to about 5%; beyond that the top-up is
partial (`MARGIN_LIMITED`). Costs for good: the fee.

While the hedge lives, **no margin is returned below a 1 USDC excess**: the band above the initial
margin is `max(initial − maintenance, 1 USDC)` = 1 USDC here, more than the whole margin. After the
price came back on LiteSVM the hedge account held 0.981140 USDC for an initial margin of 0.736500;
`rebalance-hedge` answered `NothingToRebalance` [E]. The release returns it all.

### 6.4 Release

```bash
./target/debug/vigil set-hedge-floor TSLAx 0 --send
```

**MOVES USDC**: the margin back from Phoenix to the pool.

```bash
./target/debug/vigil rebalance-hedge --owner <WALLET> TSLAx --send
```

The program buys reduce-only to 0 and, the hedge ending at zero with no other short, returns
everything Phoenix will release, **with no minimum**, at most the debt; the debt falls by exactly
what arrived. Dry run, expected [E, LiteSVM]:

```text
short now                         : 5 base lots
carry floor                       : 0 bps
  outcome                         : success, about 312000 compute units
  pool USDC vault                 : ... (+0.928506)
  events                          : HedgeRebalanced
```

Check with `status`: hedge short 0, hedge-account cash 0, debt = 10 + interest + the hedge's cost.
On LiteSVM 0.736500 + 0.247257 went out, 0.928506 came back, 0.055251 was the hedge's cost (5 lots
sold at $149.50 and bought back at $150.50, plus Phoenix's fee), and the hedge account held
nothing after [E]. Costs for good: the fees and the hedge's trading cost (on mainnet [I]: half the
spread twice on 0.015 share and 2 × 3.5 bps on $6.35, about 0.005 USDC, plus the short's profit or
loss over its life).

Not proven on mainnet: Hawkeye's `ViewMargin` was measured read-only but never inside
`rebalance_hedge`; the 750,000 limit is inferred; Phoenix's 0.50 USDC withdrawal fee on the margin
return was not observed on the fixture; a hedge across a session boundary (the design's
weekday and weekend boundary hedges) is not this step; the hedge as a v0 transaction through the lookup
table (5.4) has run only on LiteSVM.

---

## 7. Wind down and recover every lamport and token that can be recovered

The ceiling stays at 26 throughout.

### 7.1 Close the wallet's own position

**MOVES FUNDS on Phoenix**: closes the position (fees, realised profit or loss).

```bash
./target/debug/vigil trade TSLA --side sell --lots 2 --limit-usd <MARK x 0.99, two decimals> --reduce-only --send
```

Costs for good: the fee and the trade's cost (on LiteSVM 0.022101 USDC for 2 lots of the fixture,
$3 of notional and a $1 spread; on mainnet [I] about 0.001 USDC plus the price move).

### 7.2 Repay

**MOVES USDC** (from the trading account to the pool): 9 of the 10 USDC it holds.

```bash
./target/debug/vigil repay 9 --from trade --send
```

**MOVES USDC** (from the wallet to the pool): the rest, interest included, capped at the debt by
the program (the tool asks for the debt plus 0.01 USDC; the excess never leaves the wallet).

```bash
./target/debug/vigil repay all --send
```

On LiteSVM, after a day of interest: debt 10.057188, 9 from the trading account, 1.057188 from the
wallet [E]. On mainnet, a few hours after the borrow, expect about 1.05.

### 7.3 The trading account's cash back to the wallet

**MOVES USDC**.

```bash
./target/debug/vigil withdraw-cash all --send
```

Refused with `all` while the trading account holds a position. On LiteSVM 0.977899 USDC [E].

### 7.4 The collateral back

**MOVES TOKENS**.

```bash
./target/debug/vigil withdraw TSLAx all --send
```

With no debt, the health accounts are not read. Every raw unit comes back [E].

### 7.5 Check

```bash
./target/debug/vigil status
```

Expected: debt 0, no position, trading account cash 0, hedge short 0, hedge cash 0.

### 7.6 Redeem the lender's shares

**MOVES USDC**: the pool to the wallet: 25 USDC plus the lenders' share of the interest.

```bash
./target/debug/vigil redeem all --send
```

On LiteSVM 25.001742 USDC came back and 0.000195 stayed in the vault [E].

### 7.7 Close the allowlist entry

```bash
./target/debug/vigil revoke <WALLET> --send
```

Its rent, 0.001021080 SOL, comes back to the wallet.

### 7.8 Close the lookup table

No command after 6.4 needs the table. If the account will be hedged again after the launch (a
demonstration, judging), keep it and close it with the rest after 15 Dec (`RUNBOOK-UNWIND.md`
section 9). Otherwise, two steps at least 513 slots apart (about 3.5 minutes at 400 ms a slot [I]):
the program closes a table only once its deactivation slot has left the slot-hash history (512
entries) [R, `RUNBOOK-UNWIND.md` section 9]. Remove `VIGIL_LOOKUP_TABLE` from `tools/vigil-cli/.env`
first: the tool refuses a deactivated table.

```bash
pnpm --filter @vigil/g0-mainnet run lut --deactivate --lut <TABLE> --send --keypair ~/.config/solana/vigil/g0-wallet-keypair.json
```

```bash
pnpm --filter @vigil/g0-mainnet run lut --close --lut <TABLE> --send --keypair ~/.config/solana/vigil/g0-wallet-keypair.json
```

Run each once without `--send` first; `--close` reads the slot hashes and says how many slots remain
instead of failing. Comes back: the table's 0.006949440 SOL to the wallet. Spent for good: 2 fees
(0.00001 SOL). Gone for good: the table's address (a table can never be re-created there) [R].

### 7.9 What cannot be recovered

[E on LiteSVM, `tests/minimal_launch.rs`, which asserts each line below to the atom and the
lamport; mainnet figures at 5,080 lamports per byte]

**Rent locked for good** (no instruction closes these accounts): **0.020645120 SOL**.

| Account         | Bytes | Lamports       |
| --------------- | ----- | -------------- |
| pool            | 472   | 3,048,000      |
| USDC vault      | 165   | 1,488,440      |
| PhUSD transit   | 165   | 1,488,440      |
| calendar        | 311   | 2,230,120      |
| TSLAx asset     | 534   | 3,362,960      |
| lender position | 89    | 1,102,360      |
| margin account  | 543   | 3,408,680      |
| trade PhUSD     | 165   | 1,488,440      |
| TSLAx escrow    | 175   | 1,539,240      |
| hedge PhUSD     | 165   | 1,488,440      |
| **Total**       |       | **20,645,120** |

Already spent before this runbook: the two Phoenix trader accounts, 2 × 27,879,040 lamports (`scripts/g0-mainnet`),
and the deploy's own costs (`DEPLOY.md`).

**Fees**: 27 transactions, 28 with a top-up, at 5,000 lamports: 0.000135 to 0.000140 SOL (23 of the
tool, 24 with the top-up, and 4 of `lut`: create, extend, deactivate, close). Dry runs cost nothing.

**USDC that stays in the pool's vault**: the insurance reserve (10% of the interest; no instruction
withdraws it) and the shares' rounding: 195 atoms on LiteSVM after one day of debt at about 10.8
USDC (reserve 193, rounding 2). On mainnet, about 8 atoms of reserve per hour the debt is open
(about 80 atoms of interest an hour: 7% a year at 40% utilisation on about 10 USDC; 1,937 atoms over
LiteSVM's day) plus 0 to 2 of rounding [I].

**Trading frictions, gone to Phoenix's makers and fees**: 0.077352 USDC on LiteSVM (the hedge
0.055251, the native trade 0.022101; the fixture's book has a $1 spread on a $150 price) [E]. On
mainnet [I]: Phoenix's 3.5 bps taker fee on about $14 traded (0.005 USDC), the spread, funding while
the positions are open, and the price moves of the short and of the native long.

**Phoenix's 0.50 USDC withdrawal fee, if it is charged** (unproven): at most 0.50 on each of the
three withdrawals from Phoenix (7.2 from the trading account, 6.4's margin return, 7.3), 1.50 USDC.
Mainnet's withdraw queue holds the fee (500,000 quote lots), but none of the three withdrawals was
charged it in the rehearsal on a snapshot of mainnet's state with mainnet's Phoenix build [E on
LiteSVM, `docs/mainnet-state-rehearsal.md`]; whether a real validator does the same is not proven.

Reconciliation on LiteSVM [E]: the wallet ended with 27.922453 of its 28 USDC; the 0.077547 missing
is exactly the vault's 0.000195 plus the 0.077352 that stayed on Phoenix. Its lamports fell by
exactly 27 fees plus the rent of the accounts above and of the two trader accounts. The lookup
table is put into the LiteSVM world as bytes, not by its transactions, so its rent and its 4 fees are
not in that reconciliation: on mainnet they are 0.006949440 SOL back at 7.8 and 0.00002 SOL spent. Every TSLAx raw
unit came back; the PhUSD transit, the trade and hedge PhUSD accounts and the escrow end empty.

The program's ProgramData rent comes back only by closing the program (`DEPLOY.md` section 8),
which also makes the vault and escrows unreachable forever: close only after this section.

---

## 8. Keeper commands not used in this launch

`sweep --owner <OWNER>` (steps A, B per market, C, looping until swept or until a step fails; a dry
run simulates the next step only) and `liquidate --owner <OWNER> <TOKEN> --repay cap` (the
program's cap, read from its own refusal in a simulation, with the hedge trim in the same
transaction) ran on LiteSVM on the scenario of `tests/recovery.rs` and ended in the same state as
the tests' builders (`tools/vigil-cli/tests/recovery.rs`; cap 8,645.646941 USDC). The trim is left
out when the program would have nothing to rebalance after the liquidation (a partial liquidation
that leaves the short within the floor): the tool simulates the transaction with it first, and the
dry run says `trim left out` [E, 2026-12-03, on a snapshot of mainnet's state,
`docs/mainnet-state-rehearsal.md`; before this the trim made such a liquidation fail with
`NothingToRebalance` (6096)]. `liquidate` with
the trim is 1,422 bytes as legacy and needs a lookup table for the owner and the asset (466 bytes as
v0 through it); `sweep` steps A, B and C (1,079, 1,147, 1,079 bytes) and `restore-delegate` (1,110)
fit as legacy with one position [E, LiteSVM]. They need an
account that is unhealthy, which this launch does not create. `accrue`, `refresh-asset`,
`set-guards`, `set-asset-config`, `set-switches`, `propose-admin`, `accept-admin` and
`restore-delegate` exist and follow the same pipeline.

---

## 9. When something fails

| Message                                                                                                                                                | Meaning                                                                                                                              | What to do                                                                                                  |
| ------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------- |
| `configuration refused: ...` (exit 2)                                                                                                                  | a value is missing or wrong                                                                                                          | fix `.env` as listed                                                                                        |
| `wrong cluster: ...`                                                                                                                                   | the endpoint is not mainnet-beta                                                                                                     | fix `SOLANA_RPC_URL`                                                                                        |
| `program refused: the binary at ... hashes to X, but VIGIL_PROGRAM_SHA256 is Y`                                                                        | another binary is deployed, or the hash in `.env` is old                                                                             | stop; `DEPLOY.md` section 6                                                                                 |
| `refused: ... above the ceiling`                                                                                                                       | an amount, declared or simulated, is above `VIGIL_MAX_USDC_PER_COMMAND`                                                              | check the amount; raise the ceiling only if the amount is intended                                          |
| `simulation failed: instruction 1: Vigil error 60xx Name: message`                                                                                     | the program refuses; the logs follow                                                                                                 | read the error in `docs/contracts/program-interface.md`; nothing was sent                                   |
| `simulation failed: ... exceeded CUs`                                                                                                                  | the recommended limit is too low on mainnet                                                                                          | do not retry; the limit is in `tools/vigil-cli/src/cu.rs` and the interface document: a code change, tested |
| `keypair refused: the file holds the key of X`                                                                                                         | `VIGIL_KEYPAIR_PATH` is another wallet                                                                                               | fix the path; nothing was signed                                                                            |
| `send: transaction ... expired without landing`                                                                                                        | it never landed                                                                                                                      | nothing spent; `status`, then run again                                                                     |
| `send: ... not confirmed after 120 s`                                                                                                                  | unknown                                                                                                                              | `status` and an explorer before anything else                                                               |
| `receipt NOT WRITTEN`                                                                                                                                  | the transaction landed; the file could not be written                                                                                | save the printed JSON under `docs/receipts/`                                                                |
| `refused before simulating: the transaction is N bytes, above Solana's limit of 1232 bytes (A accounts); no lookup table is configured ...`            | the transaction is above the packet limit as legacy (`rebalance-hedge`; `liquidate` with the trim) and `VIGIL_LOOKUP_TABLE` is empty | 5.4; nothing was simulated or signed                                                                        |
| `refused before simulating: ... no account exists there`, `... not a lookup table`, `... cannot be decoded`                                            | `VIGIL_LOOKUP_TABLE` is not the table's address on this cluster                                                                      | set the address `lut` printed; `check-config` reads it                                                      |
| `refused before simulating: ... was deactivated in slot S`                                                                                             | the table was deactivated (7.8)                                                                                                      | create a new one (5.4) and set its address                                                                  |
| `refused before simulating: ... was extended in slot S and the cluster is at slot C`                                                                   | the table was created or extended a moment ago: its addresses are usable from the next slot                                          | run the same command again a few seconds later                                                              |
| `refused before simulating: the transaction is N bytes ... even as v0 with the lookup table T ...: the table lacks accounts of this transaction (...)` | the table is another owner's or another asset's, or a position was added since it was made                                           | `lut --lut <TABLE>` adds what is missing (dry run first), then run again a slot later                       |
| `refused: the transaction changed between the simulation (...) and signing (...)`                                                                      | the table changed between the dry part and the signature                                                                             | nothing was signed; run again                                                                               |

After any failure, `./target/debug/vigil status` is read-only and says where things are.

---

## 10. What remains unproven, step by step

| Step        | Unproven on mainnet                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 4.1 to 4.5  | every instruction (only LiteSVM); the compute units                                                                                                                                                                                                                                                                                                                                                                                                                       |
| 4.6, 7.6    | the lender's round trip with real USDC                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| 5.2         | a really activated Phoenix account accepted by `link_phoenix` (capability mask)                                                                                                                                                                                                                                                                                                                                                                                           |
| 5.3, 7.4    | mainnet's Token-2022 build on the xStocks mint; the mint's multiplier on the day                                                                                                                                                                                                                                                                                                                                                                                          |
| 5.5         | `borrow` through Ember and Phoenix on mainnet state; Phoenix's withdrawal fee                                                                                                                                                                                                                                                                                                                                                                                             |
| 5.4, 7.8    | the `lut` command on any cluster: create and extend (only `CreateLookupTable` was simulated on mainnet, up to the rent transfer), deactivate, close                                                                                                                                                                                                                                                                                                                       |
| 5.6, 7.1    | the order's compute units; Phoenix's minimum size (2 lots, about $0.85)                                                                                                                                                                                                                                                                                                                                                                                                   |
| 6           | Hawkeye inside the program, the 750k limit, the margin return's fee; a boundary hedge (weekday or weekend); the hedge's lots on TSLA (proven only by the program's functions at $423.01, the fills only on the fixture's SOL perp)                                                                                                                                                                                                                                        |
| 7.2, 7.3    | Phoenix's 0.50 USDC withdrawal fee: where and when it is charged                                                                                                                                                                                                                                                                                                                                                                                                          |
| 6, 8 (size) | the v0 path end to end: no v0 transaction of this tool has been simulated or sent by a real endpoint. The 1,232-byte limit was enforced by the test harness as an endpoint enforces it [I], and LiteSVM resolved the table with the runtime's rules (`tools/vigil-cli/tests/lookup_table.rs`); `simulateTransaction` and `sendTransaction` with a base64 v0 transaction, and `getTransaction` with `maxSupportedTransactionVersion: 0`, are the documented RPC shapes [I] |
| 8           | sweep and liquidation                                                                                                                                                                                                                                                                                                                                                                                                                                                     |

---

### 10.1 What the rehearsal on a snapshot of mainnet's state adds

`docs/mainnet-state-rehearsal.md` [E, 2026-12-03]: sections 4 to 7 ran through the tool, as the
wallet's address, on LiteSVM loaded with a read-only snapshot of mainnet taken at slot 477,021,309
(15:28 UTC, `OPEN`): the real TSLA perp entry, order book and spline collection, the real TSLAx
Token-2022 mint (multiplier 1), the two trader accounts registered on 2 Dec, Ember, the USDC and PhUSD mints, the
programs mainnet ran then (Phoenix Eternal and Flight are **newer than the pinned 2026-12-01
dumps**; SPL Token and Token-2022 are mainnet's builds, not LiteSVM's) and mainnet's feature gates.
Every step was accepted at both sizes it tried (the one above, and 12 USDC lent, $11 of TSLAx, 4
borrowed, a 50% floor); `liquidate`, `sweep` and `view_health` ran too. It moves 5.2, 5.3, 5.5, 5.6,
6 and 7 from "only on the fixture exchange" to "on mainnet's state, on LiteSVM"; it does not make
any of them proven on mainnet: no validator, no RPC, no fees or landing, a frozen instant.

## 11. The proof on LiteSVM

`cargo test -p vigil-cli --test minimal_launch -- --nocapture` runs this sequence through the
tool's own command functions (the same code as the binary's commands, a LiteSVM cluster in place of
the RPC), signed by a key generated by the test, with the amounts of `plan.rs`'s `LAUNCH_*`
constants and a wallet of 28 USDC under a 26 USDC ceiling, and Vigil's lookup table for the wallet
and TSLAx (the 37 addresses of `lut`, put into the world after the deposit as 5.4 creates it).
TSLAx is valued and hedged on the fixture's SOL perp ($150, one lot 0.01 SOL = $1.50), so the token
amount is 0.16666667 TSLAx for $25, the escrow cap 0.167, the hedge 5 lots; the order buys and
sells 2 fixture lots. It asserts
[E, 2026-12-03]:

| Step      | Asserted                                                                                                                                                                                                                                                                                  |
| --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| caps      | `max_total_lent` 25, both debt caps 11, ceiling 5,000 bps                                                                                                                                                                                                                                 |
| lend      | 25.000001 refused (6078) before, 25 sent, 0.000001 refused after; 25,000,000,000 shares                                                                                                                                                                                                   |
| deposit   | 16,666,667 raw escrowed, value 25.000000; up to the cap passes, one raw unit above refused (6042)                                                                                                                                                                                         |
| borrow    | debt and trading cash 10.000000; 1.000000 more passes, 1.000001 refused (6084)                                                                                                                                                                                                            |
| trade     | 2 lots long, the wallet position authority                                                                                                                                                                                                                                                |
| hedge     | 5 lots = `floor_lots(25,000,000, 2500, 1,500,000)`; margin 736,500 = `required_margin(5, 1,500,000, 982)`, out of the vault and into the debt to the atom; then 6096                                                                                                                      |
| top-up    | SOL +2.67%: 247,257 out of the vault and into the debt, lots unchanged, debt under 11                                                                                                                                                                                                     |
| band      | back at $150: 981,140 held against 736,500 initial, 6096 (under the 1 USDC band)                                                                                                                                                                                                          |
| release   | short 0, hedge cash 0, debt down by exactly the 928,506 that arrived                                                                                                                                                                                                                      |
| wind-down | debt 0, collateral and every token back, shares 0, trading cash 0, transit and PhUSD accounts and escrow empty                                                                                                                                                                            |
| vault     | 195 atoms = reserve 193 + rounding 2 = the books' cash                                                                                                                                                                                                                                    |
| USDC      | 28,000,000 − 27,922,453 = 195 + 77,352 (Ember's net intake: what stayed on Phoenix)                                                                                                                                                                                                       |
| SOL       | lamports spent = 27 × 5,000 + the rent of the 12 accounts that stay; each at LiteSVM's rate                                                                                                                                                                                               |
| size      | every transaction at most 1,232 bytes (the harness refuses more, as an endpoint); the three `rebalance-hedge` v0 through the table, 318 bytes (1,243 as legacy), 3 accounts static and 31 through the table; the 22 others legacy, byte for byte the transactions built before v0 existed |

A second test, `the_mainnet_hedge_at_25_dollars_is_fifteen_lots_and_sixty_cents_of_margin`,
computes with the program's own functions the raw deposit, the lots and the margin on mainnet's TSLA
($423.01: 5,910,026 raw, 15 lots, 623,094), NVDA and SPY (section 4.4).
