# Monday 7 Dec 2026: release the hedge, one liquidation, the exit

For the person who signs, from **15:35 Paris (14:35 UTC)**, about 45 minutes. Follow it in order.
Every `--send` line has its dry run just above it: run the dry run, read the line marked
**Check**, then run the `--send` line. A dry run is free and never reads the key.

Labels: **[E]** executed in the rehearsal of 6 Dec on a snapshot of the live launch (below),
**[I]** inferred, **[D]** decision to take.

**As run on 7 Dec 2026 [E].** 13 transactions from 14:31:46 to 14:43:24 UTC, in the order of this
page, none refused on chain; the receipts and the real figures are in `docs/launch-facts.md`. Two
things differed from what is written below. TSLA was near $360, not $415.76, so every USDC and
TSLAx figure of this page is the rehearsal's, not the day's. And step 2.2 repaid a fixed 1.2 USDC
(`LIQUIDATOR_MAX_REPAY_USDC=1.2`, and `--repay 1.2` in the cross-check) instead of the cap: the cap
moves with the price, it was 12 atoms lower one second after the probe, and repaying the probed cap
was refused in simulation (6117). `--repay cap` and the bot have kept 50 bps under the probed cap
since commit `865019f`.

**What was rehearsed** [E]: `tools/vigil-cli/tests/mainnet_monday.rs`, on the 41 mainnet accounts
of the launch read at slot 478,313,293 (Sun 6 Dec 20:16 UTC, `tests/fixtures/mainnet-state/20261206T201655Z`),
with mainnet's Phoenix, token and lookup-table programs, Vigil's deployed binary and the real
lookup table `Ai4j6…`, every transaction held to 1,232 bytes. Each `vigil` line below ran **through
the binary itself** against that world (`monday_runbook_lines_run_through_the_binary`); the bot and
the team keeper ran as `node` processes against it (the two `--ignored` tests). The clock was moved
to Monday 14:35 UTC and Phoenix's weekend markets were put in their cash-session form: the
interventions are listed in section 6. **Figures below are at Sunday's TSLA price ($415.76); on the
day the USDC and TSLAx amounts move with TSLA, the order and the outcomes do not.**

**The order [D, recommended]: release first, then the liquidation, then the exit.** Both orders end
in the same state to the atom [E: `monday_release_first…` and `monday_liquidate_first…`]. Release
first keeps the release a clean receipt under today's weights, leaves no short open while the
weights are lowered, and makes the liquidation a plain 855-byte transaction with no trim decision.

## 0. Before you start (5 minutes, nothing is sent)

```bash
cd ~/Code/hackathons/2026-12-solana-perps-vigil/vigil && git pull && export PATH="/Users/lemiere/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH" && cargo build -p vigil-cli
```

- **No keeper or bot may run in send mode during the whole session**, and nobody else may call
  `rebalance-hedge`: between 2.1 and 2.3 any `rebalance_hedge` would open a new 26-lot hedge with
  1.06 USDC of margin [E]. (The team keeper `keeper/src` is simulation-only: it cannot send [E].)
- `tools/vigil-cli/.env` stays as it is, `VIGIL_LOOKUP_TABLE=Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt`
  included: no command after the deactivation (3.2) needs the table, and none is refused for it [E].

```bash
./target/debug/vigil markets
```

**Check**: the `TSLAx` row reads `external`, `5/5` fresh, flags `none`. If it reads `STALE`, wait 30
seconds and read again (by moments on 4 Dec). Write down the mark.

```bash
./target/debug/vigil status
```

**Check**: `health : OPEN … healthy true`, debt about 4.57, hedge account cash about 0.56 with
1 perp entry, trading account cash 3.998838, lender position 12,000,000,000 shares. Rehearsal [E]:
`C_init 9.784131 C_maint 10.191481 E 0.497464 D 4.568312`.

SOL: the whole session spends **65,000 lamports** of fees and gives back 7,970,520 (section 5). The
wallet holds 8,972,514: it never runs dry.

## 1. Release the weekend hedge (X02, X03)

### 1.1 Floor to zero

```bash
./target/debug/vigil set-hedge-floor TSLAx 0
```

```bash
./target/debug/vigil set-hedge-floor TSLAx 0 --send
```

[E] 418 bytes legacy, 29,143 CU of 100,000. Fee 5,000.

### 1.2 The release

```bash
./target/debug/vigil rebalance-hedge --owner XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM TSLAx
```

**Check**: `transaction size : 318 of 1232 bytes, v0 with lookup table Ai4j6…`, `short now : 14 base
lots`, `carry floor : 0 bps`, simulation success, `pool USDC vault` up by about 0.48.

```bash
./target/debug/vigil rebalance-hedge --owner XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM TSLAx --send
```

[E] 318 bytes v0, 421,343 CU of 750,000 (mainnet's open on 4 Dec: 405,415). The program buys the 14
lots back and returns all the hedge account's cash: vault +0.480158, debt 4.565830 → 4.088155, hedge
short 0, hedge cash 0. The 0.083624 between the 0.563782 held and what came back is the short's loss
since Thursday at Sunday's price; on the day it is whatever TSLA did. Receipt
`docs/receipts/rebalance-hedge-<sig>.json`.

The same line again must now answer `NothingToRebalance` (6096) in its dry run [E]: nothing to send.

## 2. One liquidation, by the owner's own wallet (X04, K02)

**The program accepts the owner's wallet as the liquidator of its own account** [E: no constraint
in `Liquidate` ties `liquidator` to the owner; the liquidation was accepted and seized into the
owner's own TSLAx account]. No second wallet is needed. The wallet's 1.794819 USDC repays debt; it
comes back as TSLAx worth 1.64% more at the program's price, so the owner loses nothing to himself.

### 2.1 Lower TSLAx's weights (risk parameters version 3)

```bash
./target/debug/vigil set-weights TSLAx --risk-params scripts/mainnet/monday/risk-params-v3-tslax-lowered.json
```

**Check**: `calibration : version 3 … hash 2afc8df9…6890`, `OPEN 2500/3000 hedged 3000/3400`.

```bash
./target/debug/vigil set-weights TSLAx --risk-params scripts/mainnet/monday/risk-params-v3-tslax-lowered.json --send
```

[E] 443 bytes legacy, 33,503 CU of 50,000. Version 2 cannot be written back later: the program refuses
a version below the pool's, so 2.4 restores today's weights as **version 4** (same weights, its own
hash `f83edbee…0d1c`). Both files differ from `risk/out/risk-params.json` only where stated
[E: `the_monday_calibrations_derive_from_version_2`]; the tool now checks each file's hash against
its content.

```bash
./target/debug/vigil status
```

**Check**: `healthy false` [E: `C_maint 3.267731` against `D 4.088156`]. If it still reads `healthy
true`, TSLA has risen more than 25% since Sunday: stop, restore (2.4) and skip the liquidation.

### 2.2 The cross-check, then the bot sends

The operator tool's dry run first (it is the cross-check: it must show the same repayment the bot
plans):

```bash
./target/debug/vigil liquidate --owner XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM TSLAx --repay cap
```

**Check**: `repay : 1.794819 USDC`, `repay bound : the program's cap is 1.83… USDC; the liquidator's
USDC account holds 1.794819 USDC: repaying what it holds`, `hedge short : 0 base lots`, simulation
success, 855 bytes legacy, 302,029 CU of 700,000 [E].

The bot, simulation pass (nothing signed). In the same terminal:

```bash
read -rs LIQUIDATOR_RPC_URL && export LIQUIDATOR_RPC_URL
```

```bash
export LIQUIDATOR_ADDRESS=XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM LIQUIDATOR_SOL_PRICE_USDC=150 LIQUIDATOR_HEDGE_FIRST=false LIQUIDATOR_MAX_REPAY_USDC=1.8 && unset LIQUIDATOR_LOOKUP_TABLE && node keeper/liquidator/main.ts --once
```

**Check** the decision line [E]: `"status":"would_liquidate"`, `"repay":"1794819"`,
`"limitedBy":"balance"`, `"cap":"1830067"`, `"seized":"438775"`, profit about +0.0104, `"hedges":[]`,
`"sizeBytes":857`. The repay and the seizure equal the tool's dry run above [E, to the atom].

- `LIQUIDATOR_HEDGE_FIRST=false` is required: at its default the bot would first **send a
  `rebalance_hedge` that opens a hedge** on the lowered weights [E: `"hedges":[{"status":"would_be_accepted"}]`].
- `LIQUIDATOR_LOOKUP_TABLE` stays unset: `liquidate` fits without it (857 bytes), and without it the
  bot can build no `rebalance_hedge` at all, trim included (belt and braces with the fix of 6 Dec,
  section 7).

The send pass (reads the key once; **MOVES USDC**: 1.794819 from the wallet to the pool, TSLAx back):

```bash
export LIQUIDATOR_KEYPAIR_PATH=~/.config/solana/vigil/g0-wallet-keypair.json && node keeper/liquidator/main.ts --once --send
```

Expected [E, as the tool sent it]: debt 4.088155 → 2.293337, 0.00438775 TSLAx into the wallet, the
account healthy again; the bot's trim answers `nothing_to_move` (6096) [E]. Receipt
`docs/receipts/liquidate-bot-<sig>.json`. Then `unset LIQUIDATOR_KEYPAIR_PATH`.

**If the bot fails or refuses** (anything but `liquidated`): send the tool's line instead, after its
dry run again:

```bash
./target/debug/vigil liquidate --owner XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM TSLAx --repay cap --send
```

### 2.3 Restore today's weights (version 4)

```bash
./target/debug/vigil set-weights TSLAx --risk-params scripts/mainnet/monday/risk-params-v4-restored.json
```

**Check**: `version 4 … hash f83edbee…0d1c`, `OPEN 8602/9147 hedged 9363/9539`.

```bash
./target/debug/vigil set-weights TSLAx --risk-params scripts/mainnet/monday/risk-params-v4-restored.json --send
```

[E] 443 bytes legacy, 33,503 CU. The asset's weight table is byte for byte today's again; the pool's
`riskParamsVersion` reads 4. Then the dry run of
`./target/debug/vigil rebalance-hedge --owner XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM TSLAx`
must answer 6096 [E]: nothing will hedge.

## 3. The exit: sell to repay, the cash, the collateral, the lender, the table

### 3.1 Sell to repay (P16): 0.001 TSLAx, about $0.42

The smallest sale that leaves a receipt [D: proposed; `--all` would sell all the TSLAx]. Not
rehearsable offline (a live Jupiter route): only its Vigil part ran [E, around a stand-in swap: 630
bytes v0 with the table, 205,787 CU, debt down by the proceeds, the shares sold exactly what
`begin_unwind` released].

```bash
pnpm --filter @vigil/g0-mainnet run unwind --lut Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt --amount 100000
```

**Check**: `comes back at least` about 0.41 USDC, `debt left at most` about 1.88, impact and slippage
under their caps, `size` under 1,232.

```bash
pnpm --filter @vigil/g0-mainnet run unwind --lut Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt --amount 100000 --send --keypair ~/.config/solana/vigil/g0-wallet-keypair.json
```

**If the dry run or the send fails, skip 3.1** (only a fee is lost on a landed failure): the rest of
the exit is the same and ends clean [E: `monday_fallback_when_the_swap_leg_fails`]; the trading
account's cash (3.998838) covers the debt.

### 3.2 Deactivate the table (nothing below needs it)

```bash
pnpm --filter @vigil/g0-mainnet run lut --deactivate --lut Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt
```

```bash
pnpm --filter @vigil/g0-mainnet run lut --deactivate --lut Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt --send --keypair ~/.config/solana/vigil/g0-wallet-keypair.json
```

[E for the instruction on mainnet's table program: 3,301 CU, under 250 bytes.] Write down the
deactivation slot it prints. The close (3.8) is possible **513 slots later, not 512** [E: refused at
+151 "in 362 blocks", at +512 "in 1 blocks", accepted at +513]: about 3.5 minutes, normally over by
the time 3.7 is done.

### 3.3 Repay the rest from the trading account

```bash
./target/debug/vigil repay all --from trade
```

```bash
./target/debug/vigil repay all --from trade --send
```

[E] 1,085 bytes legacy, 111,010 CU of 200,000; debt → 0 (1.878826 after the sale, 2.293337 without
it). If debt remains (it should not: the trading account holds more than the debt), `repay all`
from the wallet.

### 3.4 The trading account's cash to the wallet

```bash
./target/debug/vigil withdraw-cash all
```

```bash
./target/debug/vigil withdraw-cash all --send
```

[E] 1,150 bytes legacy, 160,439 CU of 300,000; +2.120012 USDC (+1.705500 without the sale).

### 3.5 The collateral back

```bash
./target/debug/vigil withdraw TSLAx all
```

```bash
./target/debug/vigil withdraw TSLAx all --send
```

[E] 655 bytes legacy, 59,503 CU of 80,000; +0.02081111 TSLAx (0.02181111 without the sale). Escrow
empty.

### 3.6 The lender's redemption (X05)

```bash
./target/debug/vigil redeem all
```

```bash
./target/debug/vigil redeem all --send
```

[E] 498 bytes legacy, 39,762 CU of 80,000; +12.002263 USDC; 253 atoms stay in the vault (the reserve).

### 3.7 Close the allowlist entry

```bash
./target/debug/vigil revoke XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM
```

```bash
./target/debug/vigil revoke XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM --send
```

[E] 284 bytes legacy, 11,092 CU; +1,021,080 lamports of rent back (net +1,016,080).

### 3.8 Close the table (its rent back)

```bash
pnpm --filter @vigil/g0-mainnet run lut --close --lut Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt
```

**Check**: it says the table can be closed; if it says `can be closed in N slots`, wait that long.

```bash
pnpm --filter @vigil/g0-mainnet run lut --close --lut Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt --send --keypair ~/.config/solana/vigil/g0-wallet-keypair.json
```

[E for the instruction] 2,308 CU; +6,949,440 lamports (net +6,944,440). `status` still works with
the closed table configured [E]; remove the `VIGIL_LOOKUP_TABLE` line from the tool's configuration
afterwards (`check-config` reports a missing table).

### 3.9 The end state

```bash
./target/debug/vigil status
```

**Check** [E]: debt 0, no position, trading and hedge cash 0, lender position 0 shares, owner not
allowlisted. Wallet [E, Sunday's price]: 14.122275 USDC and 0.02519886 TSLAx with the sale
(13.707763 and 0.02619886 without it); SOL 16,878,034 lamports. The USDC the wallet does not get back
(0.0838 of 13.7916) is the hedge's loss over the weekend plus three days of interest.

## 4. When something is refused

| Message                                                                                              | Meaning                                                             | Do                                                                      |
| ---------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| `… custom error 12289 of BG3x…, raised inside it by Phoenix Eternal …: OracleMarkPriceUnavailable …` | Phoenix's oracle or mark is stale this second                       | wait 30 s, run the dry run again                                        |
| `Vigil error 6113 LiquidationPriceUnreliable`                                                        | the TSLA price is stale or deviates                                 | `markets`, wait, again                                                  |
| `Vigil error 6112 LiquidationOutsideOpen`                                                            | not the cash session (or Phoenix still internal)                    | `clock`; only 15:30 to 22:00 Paris                                      |
| `Vigil error 6115 LiquidationAccountHealthy`                                                         | the account is healthy (TSLA rose, or the weights are not v3)       | `status`; nothing to liquidate: go to 2.3                               |
| `Vigil error 6117 LiquidationAboveCap`                                                               | the cap moved between the dry run and the send                      | run the `--repay cap` line again (it reads the cap afresh)              |
| `repay … the liquidator's USDC account … holds …`                                                    | an amount above the wallet (the tool now refuses before simulating) | use `--repay cap`                                                       |
| `Vigil error 6098 HedgeNotFilled`                                                                    | the book had nothing within 1% for the release                      | wait a minute, again                                                    |
| `Vigil error 6096 NothingToRebalance` on 1.2                                                         | already released                                                    | `status`: hedge short 0, go on                                          |
| `the pool holds risk parameters version 3, the file is version 2`                                    | the default file was used for the restore                           | add `--risk-params scripts/mainnet/monday/risk-params-v4-restored.json` |
| `risk-params.json: hash.hex is …, but the SHA-256 of the canonical form …`                           | a calibration file was edited                                       | `git checkout scripts/mainnet/monday/`                                  |
| bot `"status":"waiting"` / `"unknown"`                                                               | stale price, or an unread failure                                   | wait and run `--once` again; else the tool's `--send` line (2.2)        |
| `Table cannot be closed until it's fully deactivated in N blocks`                                    | under 513 slots since 3.2                                           | wait N × 0.4 s                                                          |
| `send: … expired without landing`                                                                    | nothing landed                                                      | `status`, then the same line again                                      |

After any doubt, `./target/debug/vigil status` is read-only and says where things are.

## 5. Lamport budget (fees 5,000 a signature, no priority fee)

| Step                     | Lamports           | Wallet after (rehearsal) |
| ------------------------ | ------------------ | ------------------------ |
| start                    |                    | 8,972,514                |
| 1.1, 1.2                 | −10,000            | 8,962,514                |
| 2.1 lower, 2.2 liquidate | −10,000            | 8,952,514                |
| 2.3 restore              | −5,000             | 8,947,514                |
| 3.1 unwind               | −5,000             | 8,942,514                |
| 3.2 deactivate           | −5,000             | 8,937,514                |
| 3.3 to 3.6               | −20,000            | 8,917,514 (lowest)       |
| 3.7 revoke               | +1,021,080 − 5,000 | 9,933,594                |
| 3.8 close                | +6,949,440 − 5,000 | **16,878,034**           |

No step needs rent up front [E: the liquidator's TSLAx and USDC accounts and the hedge PhUSD account
exist]. 13 transactions (12 without the sale), 65,000 lamports; a landed failure costs one more fee;
`--cu-price` on the unwind would add at most about 120,000 lamports at its cap (0 by default). Dry runs are free. **The wallet
never runs dry** [E, reconciled to the lamport in the rehearsal].

## 6. What the rehearsal changed in the world (harness interventions)

1. The clock: Sun 20:16:55 UTC → Mon 14:35:00 UTC, the slot by the same time (+164,712), then
   150 slots and 60 s after each transaction.
2. Phoenix's perp map: the 59 after-hours entries (TSLA among them) given their cash-session form
   (after-hours and reopen bits cleared, band fields zeroed); every slot and time stamp of the 117
   entries kept at its Sunday age. Prices kept: TSLA mark $416.39, oracles $415.76. Without this,
   Phoenix refuses any order (`OracleMarkPriceUnavailable` on market 39: it values each spline maker
   on all its markets).
3. The TSLA book's, its spline collection's and the withdraw queue's slot stamps kept at their age
   (otherwise the makers' quotes lapse: `HedgeNotFilled`).
4. The SlotHashes sysvar written for the 512 slots before the clock.
5. The unwind's swap: a stand-in (two transfers with a counterparty whose USDC the harness wrote).
6. Signatures not verified; the endpoint is LiteSVM behind a local JSON-RPC server for the binary,
   the bot and the keeper.

## 7. What stays unproven until Monday

- The Jupiter route of 3.1 (its accounts, size with the route's tables, compute, slippage, the
  price), and the TypeScript `unwind`, `lut --deactivate` and `lut --close` commands end to end (their
  instructions ran on mainnet's programs in the world; the commands themselves only against canned
  answers).
- Monday's prices and book: every USDC and TSLAx figure above is at Sunday's internal price; the
  liquidation's cap and seizure, the release's return and the hedge's loss will differ.
- A real endpoint: v0 transactions were simulated through the binary's real HTTP path, but only by
  LiteSVM; no landing, no fee market, no blockhash expiry.
- Phoenix's mark and oracle staleness by moments during the open (4 Dec): the retry is the answer.
- Phoenix's funding over the 18 hours the harness skipped.
- The bot in send mode (only its simulation pass ran as the owner; its send path against the fake
  chain).
