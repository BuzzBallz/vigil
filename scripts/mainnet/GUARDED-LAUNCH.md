# Guarded launch: the operator steps after the deploy

This runbook is for the person who signs. It follows `DEPLOY.md` and uses the operator tool
`vigil` (`tools/vigil-cli`). Follow it in order; every command is in its own block. Nothing here
has been run against mainnet: every step was run on LiteSVM with the mainnet Phoenix binaries
(`tools/vigil-cli/tests/scenarios.rs`), and only `check-config` and `markets` were run, read-only,
against mainnet [E, 2026-12-02].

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
the same line without `--send`.

Exit codes: 0 done; 1 refused or failed (the last line, `REFUSED OR FAILED: ...`, says which
check); 2 the configuration is incomplete or invalid (every problem listed).

**Commands that move real funds** are every `--send`: each pays a 5,000-lamport fee and some create
accounts (rent). Those that move USDC or tokens are marked **MOVES USDC** or **MOVES TOKENS**.

---

## 1. Before you start

- `DEPLOY.md` is done: `program show` gives the wallet as upgrade authority, the dump's hash
  equals the build's.
- Gate G0, mainnet half, step 1 is done: the two Phoenix trader accounts of **this wallet as owner**
  are registered and activated (`scripts/g0-mainnet/RUNBOOK.md`, its receipts in `docs/receipts/`).
  Without them `link-phoenix` is refused. **Whether Phoenix's onboarding activates accounts whose
  authorities are our PDAs is the open question of gate G0** (spec 12.1); this runbook cannot go past
  section 5 until it is answered yes.
- The wallet holds, beyond the deploy: about 0.1 SOL (rent of the program's accounts and fees:
  `vigil plan bootstrap`, `plan onboard`, `plan hedge`), **120 USDC** and **0.2 TSLAx** (about
  $85 at the 2026-12-02 price; acquiring it is outside this runbook). That is the whole amount
  exposed (spec 11).
- The geography rule of spec 11 applies to the wallet's owner.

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
VIGIL_MAX_USDC_PER_COMMAND=110
APP_LOG_LEVEL=info
```

- `VIGIL_PROGRAM_ID` must equal `declare_id!`; the tool refuses anything else.
- `SOLANA_RPC_URL`: if your provider's URL carries an API key, `.env` holds a secret (it is ignored
  by git); the tool never prints, logs or stores the URL.
- `VIGIL_MAX_USDC_PER_COMMAND=110` lets the 100 USDC `lend` and the final `redeem` through; lower it
  to `25` after the `lend` of section 4 and raise it again only for the `redeem` of section 7 [D].
- The keypair path is read only by a command run with `--send`.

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
run on 2026-12-02 at 10:20 ET: TSLA mark 423.01, index 423.01]. Do not go on with a token whose
row shows `STALE` or `DEVIATION`.

Print the whole plan once (offline):

```bash
./target/debug/vigil plan bootstrap
```

---

## 3. When to run it

Run sections 4 to 7 on a weekday in the cash session (`OPEN`, 15:30 to 22:00 Paris): the price is
external, the oracles live, and Hawkeye can value the hedge account. Outside it Phoenix may price
internally (band, last known index); the tool shows it (`markets`, `status`) and the program's
rules apply, but nothing of that regime has run on mainnet with this program.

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
signer (fee payer, only signature): <WALLET>
pool                              : <POOL>
compute-unit limit                : 80000 (interface document: InitPool)
instruction 0                     : init_pool (13 accounts)
     0 ws <WALLET> signer (fee payer)
     ...
cluster                           : mainnet-beta (genesis 5eykt4...): as configured
program binary                    : sha256 <HASH> as configured; upgrade authority <WALLET>
simulation (unsigned, signatures not verified)
  outcome                         : success, about 49000 compute units
  signer SOL                      : ... (-0.006...)
  events                          : PoolInitialized
DRY RUN: every check passed; nothing was signed, nothing was sent. Add --send to sign and send.
```

It refuses before simulating if the wallet is not the upgrade authority. Receipt:
`init-pool-<sig>.json`; `state.after.pool.state` shows `guarded: true`, `maxTotalLent: "200000000"`,
both debt caps `"0"`.

Not proven on mainnet: nothing of Vigil has run there; the compute units are LiteSVM's (49,049).

### 4.2 The calendar

```bash
./target/debug/vigil init-calendar --send
```

Writes `tests/fixtures/calendar/nyse-2026-12_2027-12.json`: coverage 2026-12-01 to 2027-12-31, 11
closures, 2 early closes. Receipt `init-calendar-<sig>.json`. After 2027-12-31 the calendar no
longer covers now and borrowing freezes (`CLOCK_UNAVAILABLE`); extending it is `append_calendar`,
which this tool does not expose yet.

### 4.3 Open borrowing within small caps

```bash
./target/debug/vigil set-lending --max-total-debt 50 --max-debt-per-account 20 --send
```

The dry run prints every parameter as `old -> new`; only the two caps change (lending cap stays
200 USDC, rate curve 2% + 10% to the 80% kink + 60%, ceiling 50% utilisation). Receipt
`set-lending-<sig>.json`.

### 4.4 List TSLAx on the TSLA perp, then write its weights

```bash
./target/debug/vigil list-asset TSLAx --cap 0.5 --send
```

The dry run names the mint (`XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB`, Token-2022, 8 decimals,
checked against the calibration), the perp (`TSLA`, entry 42, its orderbook and spline collection
`["spline", orderbook]` under Phoenix), and the deposit cap (0.5 TSLAx). It refuses a token the
calibration does not list (`NVDAon`). Receipt `list-asset-<sig>.json`.

```bash
./target/debug/vigil set-weights TSLAx --send
```

Writes the calibration's weight table and hedge margins for TSLAx with the file's version (2) and
hash (`9f3b8e79...7549`), so the pool's `riskParamsHash` becomes the file's. The slippage cap (100
bps) and the rebalance fee (0) are policy, not in the file: `--max-slippage-bps`,
`--rebalance-fee-bps`. Receipt `set-weights-<sig>.json`.

Not proven on mainnet: the perp link is verified by the program at the first valuation (deposit,
health), not at listing.

### 4.5 Allowlist the one owner

```bash
./target/debug/vigil allow <WALLET> --send
```

The wallet is lender and borrower: one entry covers `lend`, `open-account`, `deposit`, `borrow`
while the pool is guarded. Receipt `allow-<sig>.json`.

### 4.6 Lend 100 USDC

**MOVES USDC**: 100 USDC from the wallet into the pool.

```bash
./target/debug/vigil lend 100 --send
```

Dry run, expected:

```text
what                              : lend 100.000000 USDC into the pool against shares
pool cap                          : max total lent 200.000000 USDC
ceiling                           : 110.000000 USDC per command: amounts within it
  signer USDC                     : 120.000000 -> 20.000000 USDC (-100.000000)
  pool USDC vault                 : 0.000000 -> 100.000000 USDC (+100.000000)
  events                          : Lent
```

Receipt `lend-<sig>.json`: `state.after.pool.state.ledger.cash` is `"100000000"`. Now lower
`VIGIL_MAX_USDC_PER_COMMAND` to `25`.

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
that gate G0 registered. Receipt `open-account-<sig>.json`.

### 5.2 Link the two Phoenix accounts

```bash
./target/debug/vigil link-phoenix --send
```

Refused before simulating if either trader account does not exist. The program checks both
(capabilities `0x3c`, `max_positions` 32 to 128, the swap-disable bit, no stranger as delegate)
and makes the wallet position authority of the trading account. Receipt `link-phoenix-<sig>.json`;
`state.after` shows `linked: true` and the trading account's `positionAuthority` = the wallet.

Not proven on mainnet: the capability mask was only tested on forged bytes and on the fixture's
accounts (spec 8.1); a really activated account is the first test of it.

### 5.3 Deposit 0.2 TSLAx

**MOVES TOKENS**: 0.2 TSLAx from the wallet into the escrow.

```bash
./target/debug/vigil deposit TSLAx 0.2 --send
```

The dry run shows the value at Phoenix's median oracle (about $85, checked against the ceiling), the
escrow created now, and the token accounts' changes. Receipt `deposit-<sig>.json`.

Not proven on mainnet: LiteSVM ships Token-2022 11.0.0, mainnet's build may differ (spec 8.2).

### 5.4 Buying power, then borrow 5 USDC

```bash
./target/debug/vigil clock
```

A table: buying power (`C_init + E - D`) now and under `OPEN`, `EXTENDED`, `NIGHT`, `WEEKEND` and
`EVENT`, read by simulating `view_health` (nothing sent). Expected: lower under `WEEKEND` and
`EVENT` than `OPEN`.

**MOVES USDC**: 5 USDC from the pool into the Phoenix trading account.

```bash
./target/debug/vigil borrow 5 --send
```

The dry run prints the health headroom before, and the pool vault `-5.000000`. Refused in
simulation above the per-account cap (6084), above the 50% utilisation ceiling (6088) or below the
initial level after (6089). Receipt `borrow-<sig>.json`.

### 5.5 Trade natively

The wallet places an immediate-or-cancel order straight on Phoenix as position authority of its
trading account; Vigil is not in the path. One TSLA lot is 0.001 share (about $0.42); the limit is
in USD per share, a multiple of the $0.01 tick. Buy 2 lots with the limit about 1% above the ask
(`markets` shows the mark).

**MOVES FUNDS on Phoenix**: opens a position with the trading account's borrowed cash (fees and
price risk on it).

```bash
./target/debug/vigil trade TSLA --side buy --lots 2 --limit-usd <MARK x 1.01, two decimals> --send
```

The dry run shows the notional at the limit and Phoenix's own simulation. If Phoenix refuses the
size as too small, the simulation fails with its error and nothing is sent: raise `--lots`.
Receipt `trade-<sig>.json`.

Not proven: the 330,000 compute-unit limit for a mainnet market order is twice what wave 2
measured (164k); this order through this tool has never run on mainnet.

---

## 6. One carry-floor hedge and its release

The owner asks for a minimum hedged share of the position (the carry floor); anyone's
`rebalance-hedge` then shorts the TSLA perp to it, with margin lent by the pool into the hedge
account and booked as the owner's debt. Size it so the margin is **above 1 USDC**: the release
returns margin only from 1 USDC up, so a smaller margin stays in the hedge account and its debt
with the owner [E: on LiteSVM a 5-lot hedge's 0.68 USDC stayed]. With 0.2 TSLAx at $423, a 25%
floor is about 50 lots ($21) and its margin at TSLAx's `OPEN` initial hedge margin (9.82%) about
2.1 USDC [I].

```bash
./target/debug/vigil set-hedge-floor TSLAx 2500 --send
```

Raising the floor is refused unless the pool can lend the whole margin now (6083, 6081, 6084, 6085).
Receipt `set-hedge-floor-<sig>.json`.

**MOVES USDC**: the hedge margin, from the pool to Phoenix.

```bash
./target/debug/vigil rebalance-hedge --owner <WALLET> TSLAx --send
```

Dry run, expected (LiteSVM, 10% floor on 0.5 TSLAx; your figures scale):

```text
short now                         : 0 base lots
carry floor                       : 1000 bps
compute-unit limit                : 750000 (interface document: RebalanceHedge)
  outcome                         : success, 274627 compute units
  pool USDC vault                 : 95.000000 -> 94.263500 USDC (-0.736500)
  events                          : HedgeRebalanced
```

Receipt `rebalance-hedge-<sig>.json`: its `HedgeRebalanced` event (base64 in
`transaction.events`) holds the lots, the fill, the margin added. A second call is refused in
simulation with `NothingToRebalance` (6096), nothing sent.

```bash
./target/debug/vigil status
```

The health view shows the hedged notional on the TSLAx position.

Release:

```bash
./target/debug/vigil set-hedge-floor TSLAx 0 --send
```

**MOVES USDC**: the margin back from Phoenix to the pool.

```bash
./target/debug/vigil rebalance-hedge --owner <WALLET> TSLAx --send
```

The program buys reduce-only to 0 and returns the margin; the debt falls by what arrived.

Not proven on mainnet: Hawkeye's `ViewMargin` was measured read-only (spec 8.6) but never inside
`rebalance_hedge`; the 750,000 limit is inferred; Phoenix's 0.50 USDC withdrawal fee on the margin
return was not observed on the fixture (spec 8.5); a hedge across a session boundary (the
spec's boundary hedges, X02 and X03) is not this step.

---

## 7. Wind down and recover every lamport and token that can be recovered

Raise `VIGIL_MAX_USDC_PER_COMMAND` to `110` only before 7.6.

### 7.1 Close the wallet's own position

**MOVES FUNDS on Phoenix**: closes the position (fees, realised profit or loss).

```bash
./target/debug/vigil trade TSLA --side sell --lots 2 --limit-usd <MARK x 0.99, two decimals> --reduce-only --send
```

### 7.2 Repay

**MOVES USDC** (from the trading account to the pool).

```bash
./target/debug/vigil repay 1 --from trade --send
```

**MOVES USDC** (from the wallet to the pool): the rest, interest included, capped at the debt by
the program (the tool asks for the debt plus 0.01 USDC; the excess never leaves the wallet).

```bash
./target/debug/vigil repay all --send
```

### 7.3 The trading account's cash back to the wallet

**MOVES USDC**.

```bash
./target/debug/vigil withdraw-cash all --send
```

Refused with `all` while the trading account holds a position.

### 7.4 The collateral back

**MOVES TOKENS**.

```bash
./target/debug/vigil withdraw TSLAx all --send
```

With no debt, the health accounts are not read.

### 7.5 Check

```bash
./target/debug/vigil status
```

Expected: debt 0, no position, trading account cash 0, hedge short 0.

### 7.6 Redeem the lender's shares

**MOVES USDC**: the pool to the wallet.

```bash
./target/debug/vigil redeem all --send
```

### 7.7 Close the allowlist entry

```bash
./target/debug/vigil revoke <WALLET> --send
```

Its rent comes back to the wallet.

### 7.8 What cannot be recovered

[E on LiteSVM, `tests/scenarios.rs`; amounts of that run]

- **The insurance reserve and rounding dust stay in the pool's vault**: the reserve (10% of the
  interest) and the shares' rounding: 44 atoms in that run (42 of reserve after one day of
  interest on about 5.7 USDC of debt, 2 of rounding). No instruction withdraws the reserve.
- **Hedge margin under 1 USDC stays in the hedge account** (0.681249 USDC on LiteSVM's 5-lot hedge);
  its debt was repaid by the owner.
- **Rent locked for good**: the program has no instruction that closes the pool, its vault and
  transit, the calendar, an asset, a margin account, its PhUSD accounts, an escrow or a lender
  position (about 0.021 SOL at 5,080 lamports per byte, from the `vigil plan` totals less the
  allowlist entry), nor can the two Phoenix trader accounts be closed (0.056 SOL, G0 runbook).
- The program's ProgramData rent comes back only by closing the program (`DEPLOY.md` section 8),
  which also makes the vault and escrows unreachable forever: close only after this section.

---

## 8. Keeper commands not used in this launch

`sweep --owner <OWNER>` (steps A, B per market, C, looping until swept or until a step fails; a dry
run simulates the next step only) and `liquidate --owner <OWNER> <TOKEN> --repay cap` (the
program's cap, read from its own refusal in a simulation, with the hedge trim in the same
transaction) ran on LiteSVM on the scenario of `tests/recovery.rs` and ended in the same state as
the tests' builders (`tools/vigil-cli/tests/recovery.rs`; cap 8,645.646941 USDC). They need an
account that is unhealthy, which this launch does not create. `accrue`, `refresh-asset`,
`set-guards`, `set-asset-config`, `set-switches`, `propose-admin`, `accept-admin` and
`restore-delegate` exist and follow the same pipeline.

---

## 9. When something fails

| Message                                                                         | Meaning                                                                 | What to do                                                                                                  |
| ------------------------------------------------------------------------------- | ----------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `configuration refused: ...` (exit 2)                                           | a value is missing or wrong                                             | fix `.env` as listed                                                                                        |
| `wrong cluster: ...`                                                            | the endpoint is not mainnet-beta                                        | fix `SOLANA_RPC_URL`                                                                                        |
| `program refused: the binary at ... hashes to X, but VIGIL_PROGRAM_SHA256 is Y` | another binary is deployed, or the hash in `.env` is old                | stop; `DEPLOY.md` section 6                                                                                 |
| `refused: ... above the ceiling`                                                | an amount, declared or simulated, is above `VIGIL_MAX_USDC_PER_COMMAND` | check the amount; raise the ceiling only if the amount is intended                                          |
| `simulation failed: instruction 1: Vigil error 60xx Name: message`              | the program refuses; the logs follow                                    | read the error in `docs/contracts/program-interface.md`; nothing was sent                                   |
| `simulation failed: ... exceeded CUs`                                           | the recommended limit is too low on mainnet                             | do not retry; the limit is in `tools/vigil-cli/src/cu.rs` and the interface document: a code change, tested |
| `keypair refused: the file holds the key of X`                                  | `VIGIL_KEYPAIR_PATH` is another wallet                                  | fix the path; nothing was signed                                                                            |
| `send: transaction ... expired without landing`                                 | it never landed                                                         | nothing spent; `status`, then run again                                                                     |
| `send: ... not confirmed after 120 s`                                           | unknown                                                                 | `status` and an explorer before anything else                                                               |
| `receipt NOT WRITTEN`                                                           | the transaction landed; the file could not be written                   | save the printed JSON under `docs/receipts/`                                                                |

After any failure, `./target/debug/vigil status` is read-only and says where things are.

---

## 10. What remains unproven, step by step

| Step       | Unproven on mainnet                                                                              |
| ---------- | ------------------------------------------------------------------------------------------------ |
| 4.1 to 4.5 | every instruction (only LiteSVM); the compute units                                              |
| 4.6, 7.6   | the lender's round trip with real USDC (plan item X05)                                           |
| 5.2        | a really activated Phoenix account accepted by `link_phoenix` (capability mask)                  |
| 5.3, 7.4   | mainnet's Token-2022 build on the xStocks mint                                                   |
| 5.4        | `borrow` through Ember and Phoenix on mainnet state; Phoenix's withdrawal fee                    |
| 5.5, 7.1   | the order's compute units; Phoenix's minimum size                                                |
| 6          | Hawkeye inside the program, the 750k limit, the margin return's fee; a boundary hedge (X02, X03) |
| 7.2, 7.3   | Phoenix's 0.50 USDC withdrawal fee: where and when it is charged (spec 8.5)                      |
| 8          | sweep and liquidation (X04)                                                                      |
