# Operator tool and deploy runbooks: receipt

> **Addendum, 2026-12-03 (afternoon): transactions above the packet limit go through Vigil's
> lookup table.** Defect [E]: the tool built legacy transactions only, and two were above Solana's
> 1,232-byte packet limit: `rebalance-hedge` **1,243 bytes** (34 accounts, three times in the
> launch) and `liquidate` with the trim **1,422** (38). LiteSVM does not enforce the limit, so the
> tests passed while an endpoint would refuse both at simulation and at send. The test harness now
> refuses a transaction above 1,232 bytes in `simulate` and `send_and_confirm`, as an endpoint does;
> on the code before the fix four tests failed on it (`minimal_launch`'s launch, `recovery`,
> `refusals::amounts_above_the_ceiling_are_refused_declared_or_simulated`, `scenarios`' launch).
>
> Fix [D]: the legacy transaction is built as before and kept when it fits (byte for byte the same,
> tested); above the limit the tool reads the table at `VIGIL_LOOKUP_TABLE` (optional key), requires
> the lookup table program as owner, refuses a deactivated table and one extended in the current
> slot, compiles a v0 message with it and checks its size again; any failure is a refusal before
> simulating that gives the size, the limit, the account count and what to do. The table is created
> by `scripts/g0-mainnet`'s `lut` (37 addresses for one owner and one mint), which already covers
> every account of both instructions except the signer, the programs invoked at the top level and,
> for `liquidate`, the liquidator's own token accounts. `Cluster`, signing, simulation and send take a
> `VersionedTransaction`; the plan prints `transaction size`, receipts record `version`, `wireBytes`,
> `accounts` and `lookupTable`; `check-config` reads the table. The guarded launch creates it after
> the deposit (`GUARDED-LAUNCH.md` 5.4) and closes it at 7.8.
>
> Sizes after the fix [E, LiteSVM, one position; legacy = as before]: `rebalance-hedge` 318 bytes v0
> (1,243 legacy; 3 static, 31 through the table), `liquidate` + trim 466 v0 (1,422; 6 static, 32);
> every other command of the launch legacy and unchanged: `init-pool` 582, `set-lending` 289,
> `init-calendar` 385, `list-asset` 434, `set-weights` 443, `allow` 349, `lend` 490, `open-account`
> 515, `link-phoenix` 515, `deposit` 523, `borrow` 1,118, `trade` 540, `set-hedge-floor` 418,
> `accrue` 251, `repay` 1,085 (from the trading account) and 1,019 (wallet), `withdraw-cash` 1,150,
> `withdraw` 655, `redeem` 498, `revoke` 284; `sweep` A 1,079, B 1,147, C 1,079; `restore-delegate`
> 1,110. Each further position adds 66 bytes (an asset and a mint) to the commands that name the
> positions [I]: with two positions everything but the two above still fits; with three, `borrow`
> (1,250), `withdraw-cash` (1,282), `sweep` B (1,279) and `restore-delegate` (1,242) are above the
> limit too, and go through the table only if it holds those positions (`lut --lut <table>` adds
> them). The launch's end
> state is unchanged to the atom (`MINIMAL` and `RECOVERY` lines identical before and after).

> **Addendum, 2026-12-03: the guarded launch at its minimal amounts.** The owner fixed the amounts:
> a pool capped at 25 USDC by the program and about $25 of one stock token. `GUARDED-LAUNCH.md` now
> runs: caps 25 lent / 11 debt (pool and account) / ceiling 50% unchanged; TSLAx listed with an
> escrow cap just above the deposit (0.06 at $423.01); lend 25; deposit about $25 (0.05910026 TSLAx
> at $423.01); borrow 10; a native 2-lot order; a 25% carry floor (15 TSLA lots, margin 0.623094
> USDC), a top-up if a move requires it, the release; the wind-down. Wallet beyond the deploy: 0.03
> SOL, 28 USDC, about $25 of TSLAx; `VIGIL_MAX_USDC_PER_COMMAND=26`. The `plan` command's amounts are
> constants (`plan.rs`, `LAUNCH_*`) that the new test also uses. What ran on mainnet on 4 Dec was
> smaller still [E]: caps of 12 USDC lent and 5.5 USDC of debt, 12 USDC lent, 0.02619886 TSLAx
> deposited, 4 USDC borrowed, a 50% floor (`docs/launch-facts.md`, sections 2 and 3).
>
> Proof [E]: `tools/vigil-cli/tests/minimal_launch.rs` runs the sequence through the tool's commands
> on LiteSVM (TSLAx on the fixture's SOL perp at $150: 0.16666667 TSLAx, 5 lots, margin 736,500):
> each cap refuses one atom more and accepts the boundary (lend 6078, escrow 6042, debt 6084, dry
> runs); the lots and the margin equal the program's `floor_lots` and `required_margin`; a +2.67%
> move tops up 247,257; back at $150 the 244,640 excess stays (1 USDC band, 6096); the release
> returns 928,506 and the debt falls by exactly that; at the end the vault holds 195 atoms (reserve
> 193, rounding 2), the wallet's USDC reconciles to the atom (28,000,000 − 27,922,453 = 195 + 77,352
> left on Phoenix) and its lamports to the lamport (27 fees + the rent of the 12 accounts that stay).
> A second test computes mainnet's TSLA, NVDA and SPY figures with the program's functions.
>
> Findings: nothing in the program refused these amounts. A 20% floor would give TSLA a 0.498475
> USDC margin, under Phoenix's 0.50 withdrawal fee if it applies (unproven), hence 25%; SPYx needs
> 39% for the same. While a hedge lives no margin can be returned at this scale (the 1 USDC band is
> larger than the margin); only the release returns it, in full. The 50% borrowing ceiling cannot
> bind under 11 USDC debt caps (it needs a cap above 12.5). Rent locked for good: 0.020645120 SOL.
> `DEPLOY.md`'s deploy table was then still for the 695,416-byte binary while the binary was
> 697,592 bytes; it was recomputed on 2026-12-03 for the 713,016-byte binary of commit `95c39e0`
> (3.623000120 SOL of ProgramData rent at 5,080). From the repository root: `cargo fmt --all -- --check` exit 0; `cargo build-sbf`
> exit 0, the same `vigil.so` (697,592 B, sha256 `1448b626...6080`); `cargo test --workspace` exit
> 0, 296 passed, 0 failed, 0 ignored over 37 binaries (3 new: the two tests of `minimal_launch.rs`
> and `plan::tests::the_plan_carries_the_launch_amounts`); `cargo clippy --workspace --all-targets`
> exit 0, no warning. The Python tests under `risk/` were not run.

Run finished 2026-12-02 (UTC afternoon). Builds the operator command line `vigil`
(`tools/vigil-cli`), the shared instruction builders it uses with the tests (`tools/vigil-ix`), the
deploy runbook (`scripts/mainnet/DEPLOY.md`), the guarded-launch runbook
(`scripts/mainnet/GUARDED-LAUNCH.md`) and the receipt format (`docs/receipts/README.md`). **Nothing
was signed or sent to any real cluster; no keypair file was read except throwaway keys generated by
the tests.** The program (`programs/vigil`), `crates/phoenix-cpi` and `risk/` were not changed.

**Since then [E].** The program was deployed on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`), and
from 4 to 7 Dec the tool simulated, then sent, the launch's set-up, position and exit on mainnet:
24 of the 34 receipts in `docs/receipts/` are its own, each with the simulation before signing and
the state before and after. Every transaction was signed with the dedicated wallet's key and
started by its owner, by hand. After the exit it also sent the allow, revoke and withdrawals around
the three browser-wallet sessions of 7 and 8 Dec. Source: `docs/launch-facts.md`, sections 3 and 9.

Labels: **[E]** executed in this run, **[R]** read on a primary source, **[I]** inferred.

## What exists now

### `tools/vigil-ix` (library)

The instruction builders of `tests/src/client.rs`, moved without change of account order, flags or
data, taking a `Network` (USDC, PhUSD, global vault, perp asset map, withdraw queue, GTI and ATB
lists) instead of the LiteSVM world. `tests/src/client.rs` keeps its API and wraps them
(`World::network()`); `TraderIndexKeys` and `MarketKeys` are defined there and re-exported by
`tests/src/harness.rs`. Every existing test passes unchanged (`tests/idl.rs` still checks every
builder against the IDL).

### `tools/vigil-cli` (library and binary `vigil`)

| Group | Commands |
|---|---|
| admin | `init-pool`, `set-lending` (rate curve, reserve, the three caps, ceiling, sweep slippage), `init-calendar` (from `tests/fixtures/calendar/nyse-2026-12_2027-12.json`), `list-asset <token> --cap [--perp]` and `set-weights <token>` (from `risk/out/risk-params.json`, hedge margins and liquidation bonus included, the pool's risk-params version and hash from the file), `set-guards`, `set-asset-config`, `allow`, `revoke`, `set-switches`, `propose-admin`, `accept-admin` |
| lender | `lend`, `redeem <shares or all>` |
| borrower | `open-account`, `link-phoenix`, `deposit`, `withdraw <amount or all>`, `borrow`, `repay <amount or all> --from wallet or trade`, `withdraw-cash <amount or all>`, `set-hedge-floor`, `restore-delegate` |
| keeper | `accrue`, `refresh-asset`, `rebalance-hedge --owner`, `sweep --owner` (A, B per market, C; loops until swept or a step fails), `liquidate --owner --repay <amount or cap> [--no-trim]` (the trim `rebalance_hedge` in the same transaction) |
| trade | `trade <SYMBOL> --side --lots --limit-usd or --limit-ticks [--reduce-only]`: an IOC straight on Phoenix, built with the SDK's `create_place_market_order_ix`, signed by the wallet as position authority |
| read | `status [--owner]` (program, pool, lender position, margin account, both Phoenix accounts, `view_health` decoded), `clock [--owner]` (buying power now and under the five session overrides), `markets` (each calibrated token's perp: mark, index, P_init, fresh writes, mark age, regime, flags by `vigil::valuation::price_state`), `check-config`, `program-check` |
| offline | `plan <bootstrap, onboard, hedge, wind-down>` (ordered commands, effect, rent, fees, compute-unit limit), `program-hash <so>` |

The pipeline (`src/pipeline.rs`) every state-changing command goes through: build with `vigil_ix`
→ summary (what, each instruction's accounts with flags and labels, amounts in USDC and token units,
the signer, the compute-unit limit) → the cluster's genesis hash against `SOLANA_CLUSTER` → the
program's ProgramData hash against `VIGIL_PROGRAM_SHA256` → declared USDC amounts against
`VIGIL_MAX_USDC_PER_COMMAND` → unsigned simulation (`sigVerify: false`): compute units, logs and the
error's IDL name on failure, balance changes of the signer and of the pool's vault (and the token
accounts moved) → refused if it failed or if a watched USDC balance moves by more than the ceiling
→ stop without `--send` → the signer resolved only now (keypair file read, refused unless its key is
`VIGIL_SIGNER_PUBKEY`) → fresh blockhash, sign, send, confirm, read the changed accounts back,
receipt under `docs/receipts/`. `SetComputeUnitLimit` is set on every transaction from the
interface document's recommended limits (`src/cu.rs`).

Configuration: `tools/vigil-cli/.env` (dotenv; unknown keys refused) overridden by the
environment; `tools/vigil-cli/.env.example` lists every key with no value (a test checks it).
Structured JSON logs on stderr (UTC ISO 8601, level, module, message), human output on stdout. The
RPC URL, the keypair path and keys are never printed, logged or put in a receipt; the HTTP client's
errors are stripped of the URL; the User-Agent is `solana-rpc-client/1.0`.

## Results

From the repository root, in this order [E, final run of 2026-12-02]:

| Command | Exit | Summary |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | no diff |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | 0 | nothing to rebuild; `target/deploy/vigil.so` 695,416 bytes, sha256 `20cd39ecb815f019005a31bcb1d317279541ba383710c5afc8919e82d02007ce` (trimmed: `698fe32f8a59740ee04884c46fe8b67747936a3292ae94982bdfa9db3671617c`) |
| `cargo test --workspace` | 0 | 288 passed, 0 failed, 0 ignored, over 35 test binaries |
| `cargo clippy --workspace --all-targets` | 0 | 0 warnings |
| `pnpm run test` | 0 | `Tests  457 passed (457)`, 14 files |

The new tests inside those 288: `vigil-cli` unit tests 24, `vigil-ix` 3, `tests/scenarios.rs` 1,
`tests/recovery.rs` 1, `tests/refusals.rs` 7, `tests/reads.rs` 1, `tests/rpc_canned.rs` 3. The
`vigil-tests` suite ran unchanged after the builders moved (run once right after the move, exit 0,
then in every run above).

```bash
cargo test -p vigil-cli -- --nocapture
```

prints `LAUNCH | vault left 44 atoms (reserve 42 atoms + rounding) | wallet USDC 119252405 of
120,000,000 | hedge cash 681249` and `RECOVERY | cap 8645646941 | ...`;
`VIGIL_CLI_PRINT=1` adds the tool's human output of every command of the launch.

## What was exercised

On LiteSVM, mainnet Phoenix binaries on the SDK fixture exchange, signed by keys generated in the
tests [E]:

- `tests/scenarios.rs`: the guarded launch through the tool's command functions, 24 sent commands
  with their receipts: bootstrap (pool, calendar from the committed file, caps, TSLAx listed from the
  calibration on the fixture's SOL perp, its weights and hedge parameters with the file's hash,
  allowlist, lend 100), onboarding (open, Phoenix registration outside the tool, link, deposit 0.5
  TSLAx, borrow 5, a native buy on Phoenix), a 10% carry-floor hedge (5 lots short) and its release,
  a day of interest and `accrue`, the wind-down (close the position reduce-only, repay 1 from the
  trading account, repay all from the wallet, withdraw-cash all, withdraw all, redeem all, revoke).
  The same scenario run with `vigil_tests::client` builders on a second world ends in the **same
  state, field by field** (ledger, lending parameters, risk version and hash, asset, margin account,
  lender shares, vault, both Phoenix accounts, wallet balances). Each receipt is checked: schema,
  command, signer, compute units within the limit, before and after state, no URL, no path.
- `tests/recovery.rs`: the account of `tests/recovery.rs::scenario_account` after the gap to $100.
  A dry run of `sweep` with a signer that panics if used: one step simulated, nothing sent. Then
  `sweep --send` loops A, B (SOL), C and stops swept; a further `sweep` is refused in simulation
  (6110 `WriteOffNotAllowed`) and sends nothing. `liquidate --repay cap` reads the cap from the
  program's own refusal in a simulation (8,645.646941 USDC, the published scenario's 8,645.65) and
  sends the liquidation and the trim in one transaction (short 2,500 → 1,224 lots, as in the published scenario). A
  second desk running the same steps with the builders ends in the same state.
- `tests/refusals.rs`: wrong cluster and wrong binary refused before simulating; a program id other
  than `declare_id!` refused by the configuration; an amount above the ceiling refused declared
  (50.000001 against 50) and simulated (a rebalance moving the hedge margin out of the vault against
  a 1 USDC ceiling); a failed simulation refused with `6077 LendingPaused` and its logs; a keypair of
  another key refused in memory and from a file; no signer configured refused at the send; a dry run
  with a panicking signer completes, signs nothing, writes no receipt, and the same run with send
  reaches the signer (panics); the binary exits 2 listing every missing key (and the keypair path only
  with `--send`), and runs `plan` and `program-hash` with no configuration. Every refusal has its
  positive control.
- `tests/reads.rs`: `status` (its health equals the desk's `view_health`), `clock` (six rows, the
  weekend's buying power lower), `markets` (TSLAx on SOL, 5/5 fresh, external, no flag; AAPLx not on
  the fixture), `check-config`, `program-check` (hash of the loaded binary, upgrade authority); no
  transaction sent.
- `tests/rpc_canned.rs`: the JSON-RPC cluster against a local HTTP server with canned answers: the
  simulation request (`sigVerify: false`, base64, watched accounts, an unsigned transaction), a 429
  retried, the failure decoded (`InstructionError(1, Custom(6084))`), the send, confirm and read-back
  path, an endpoint answering another signature refused.

On mainnet, read only, public endpoint `https://api.mainnet-beta.solana.com`, no keypair [E,
2026-12-02 about 15:20 UTC]:

- `vigil check-config`: genesis hash `5eykt4Us...N9d` = mainnet-beta; USDC
  `EPjFWdd5...Dt1v` an initialized 6-decimal SPL Token mint; Phoenix's perp asset map with 115 perps;
  GTI and ATB one account each; program `BG3x...TyY` not deployed; no pool. Exit 0.
- `vigil markets`: the 14 calibrated tokens on their perps, all `5/5` fresh, mark age 1 slot,
  external regime, no flag (10:20 ET, `OPEN`): AAPL 351.04, ANT 112.65, CRCL 49.714, GOOGL 292.07,
  META 641.16, MU 733.20, NVDA 150.36, QQQ 664.80, SPCX 137.71, SPY 738.31, TSLA 423.01 (entry 42,
  one lot 0.001 share, tick $0.01). Exit 0.
- `getMinimumBalanceForRentExemption` for 0, 5,360, 695,461 and 36 bytes (by `curl`, generic
  User-Agent): 650,240, 27,879,040, 3,533,592,120, 833,120 lamports.

## Decisions

1. The shared builders live in `tools/vigil-ix` (no folder had been planned for that crate).
2. One configuration, one signer: in the guarded launch the wallet is admin, lender, borrower and
   keeper. Every transaction has exactly one signature, the fee payer's.
3. The cluster is recognised by its genesis hash. `SOLANA_CLUSTER` accepts `mainnet-beta`, or
   `localnet:<genesis hash>` for a local validator with mainnet accounts cloned; the Phoenix
   addresses are always mainnet's, and `VIGIL_USDC_MINT` must be Circle's USDC.
4. The program check hashes the ProgramData bytes after its 45-byte metadata **with trailing zero
   bytes removed**, and `program-hash` the local `.so` the same way (`698fe32f...617c` for the
   695,416-byte build); `shasum` of the untrimmed file (`20cd39ec...07ce`) is what a first deploy's
   `solana program dump` must reproduce.
5. The ceiling (at most 10,000 USDC, `VIGIL_MAX_USDC_PER_COMMAND`) applies to the USDC amounts a
   command declares, to a collateral move's value at Phoenix's median oracle, to an order's notional
   at its limit, and to the simulated change of the signer's and the pool's USDC accounts.
6. `SetComputeUnitLimit` comes **first** in every transaction: with it after `view_health`, LiteSVM
   returned no return data [E]. An error's instruction index is therefore the command's plus one;
   the tool maps it back to name the error.
7. Policy values the calibration does not carry: slippage cap 100 bps and rebalance fee 0 (the
   tests' values, flags of `set-weights`); issuer ids 1 xStocks, 2 Backpack, 3 Ondo (the program
   stores the number, nothing reads it).
8. `repay all` asks for the debt (accrued at the cluster's clock by `view_health`) plus 0.01 USDC;
   the program caps it at the debt. From the trading account, `all` is capped at its cash.
9. `sweep` in a dry run simulates the next step only; with `--send` it runs at most 16 steps and
   stops if a step B leaves the market unchanged.
10. `liquidate --repay cap` simulates first to read the program's `liquidation cap N` log line, and
    simulates the liquidation alone to know the positions it leaves (the trim's account list).
11. The LiteSVM cluster of the tests refreshes the oracle writes after every sent transaction (the
    fixture's own oracle is never fresh, `tests/src/desk.rs`), and the launch scenario sets Phoenix's
    deposit cooldown to mainnet's 0.
12. `plan` prices rent at 5,080 lamports per byte by default (mainnet's answer); `--rent-per-byte
    6960` gives the figures of our first estimates.

## Defects and gaps found (program and documents; nothing changed there)

1. **Hedge margin under 1 USDC is never returned.** `rebalance_hedge` returns margin "from 1 USDC
   up" (interface, Hedging step 6). With tiny funds the release leaves it in the hedge account: on
   LiteSVM a 5-lot hedge's 0.681249 USDC stayed there after the hedge closed, while the owner repaid
   its debt [E]. The owner cannot withdraw from the hedge account. The runbook sizes the hedge above
   1 USDC of margin; the program has no way to sweep that dust. Fixed the same evening: a release to
   zero now returns everything Phoenix lets go (`docs/hedge.md`, addendum of 2 Dec, evening).
2. **The insurance reserve can never leave the vault.** No instruction withdraws `reserve_scaled`;
   after a full wind-down the vault keeps the reserve and the shares' rounding (44 atoms in the
   scenario) [E].
3. **No Vigil account can be closed** except an allowlist entry: pool, USDC vault, PhUSD transit,
   calendar, assets, margin accounts, trade and hedge PhUSD accounts, escrows, lender positions.
   Their rent (about 0.021 SOL for the launch at today's rate) is locked for good, and closing the
   program makes whatever they hold unreachable.
4. **Rent rate in our first estimates.** Our decisions of 2 Dec used `(bytes + 128) × 6,960`;
   mainnet answered `(bytes + 128) × 5,080` on 2026-12-02 [E]. The program's ProgramData rent is
   3.534 SOL, not 4.841; every SOL figure of our first estimates is 37% high. The 27,879,040 of `scripts/g0-mainnet/RUNBOOK.md`
   for a trader account already reflected the live rate.
5. **The interface document does not say that a read's return data is lost when an instruction
   follows it** (`view_health`, `view_collateral`: put `SetComputeUnitLimit` before them) [E on
   LiteSVM].
6. **The CLI's deploy pre-check omits the Program account's rent** (Agave v4.4.2 `check_payer`) [R]:
   not a Vigil defect, written into `DEPLOY.md`.

## What is not proven

As written on 2 Dec, with what happened since:

- Nothing was sent to mainnet. `vigil`'s JSON-RPC send and confirm path ran only against a canned
  local server; its simulation against a real endpoint did not run (no deployed program, no signer).
  **Since 4 Dec:** the tool simulated and sent the transactions of 24 receipts on mainnet
  (`docs/launch-facts.md`, section 3).
- The compute-unit limits are the interface document's, from LiteSVM; mainnet costs more (Hawkeye,
  Phoenix's order and withdrawal) and the limits are inferred until a mainnet simulation. **Since
  4 Dec:** each receipt records the units the transaction used against the limit it set, one
  position only (for example `rebalance-hedge` 405,415 and 420,202 of 750,000).
- Phoenix's 0.50 USDC withdrawal fee (where and when it is charged) and Phoenix's minimum order size.
- A really activated Phoenix account accepted by `link_phoenix`; the question of the first mainnet check
  (`scripts/g0-mainnet`), whether Phoenix's onboarding activates PDA authorities, is still open.
  **Since then:** the two trader accounts were registered on mainnet for program-derived addresses
  on 2 Dec (`g0-mainnet-trade-2wfNdnb2…`, `g0-mainnet-hedge-2Qk29Yu6…`), `link_phoenix` accepted
  them on 4 Dec (`link-phoenix-EaQoxn6V…`), and both traded on the TSLA perp (`trade-SQKbiBDq…`,
  `rebalance-hedge-nrLqsmF5…`).
- The deploy's costs: source read through a summarising fetch tool at Agave v4.4.2, fees inferred.
  **Since 4 Dec:** the deploy receipt `deploy-4fAngP3K…` records them: 3,623,000,120 lamports locked
  in the program data, 833,120 for the program account and 3,755,089 of fees over all attempts.
- `markets` on mainnet ran in `OPEN` only: the internal regime and the band were not observed.
- Not exposed as commands: `append_calendar`, `replace_calendar`, `set_event_windows`,
  `set_corporate_action_window`, `prune_event_windows`, `migrate_margin_account`,
  `view_collateral` (the builders exist in `vigil_ix`).
- `cargo build-sbf` found nothing to rebuild (the program's sources did not change); the binary
  checked is the one built at 15:38 UTC+1, 695,416 bytes.
