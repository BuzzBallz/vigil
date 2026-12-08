# Vigil

[![CI](https://github.com/BuzzBallz/vigil/actions/workflows/ci.yml/badge.svg)](https://github.com/BuzzBallz/vigil/actions/workflows/ci.yml)

[Tour for judges](docs/HACKATHON.md) · [Launch facts and receipts](docs/launch-facts.md) · [Limits](docs/limits.md) · [Paper](paper/vigil-paper.pdf) · [Hosted site](https://vigil-demo-six.vercel.app)

Vigil lets a holder of tokenized stocks use them as margin for Phoenix perps on Solana without selling them. The program escrows the stock tokens and lends USDC from a pool into a Phoenix trading account, which a program address owns and the holder's wallet trades as delegate. The collateral's weight, the share of its value that counts toward the loan, follows the market clock. A weekend or an earnings release, when the stock market is closed, lowers the weight. When the lower weight would leave an account short, the program hedges its collateral with a short on the stock's Phoenix perp instead of selling it. At the published weights, for a borrower at the weekday limit, that happens before an earnings release; before an ordinary weekend it happens only when the owner has asked for a hedge floor, as in the launch. A hedge the program places on its own adds no borrowing power.

The program has been on Solana mainnet since 4 December 2026. A guarded launch ran one real position from 4 to 7 December: it was opened, hedged over the weekend, partly liquidated, sold to repay, and left with no position and no debt. The sizes were tiny on purpose, and one wallet played every role (see below).

A team of two built Vigil for the Solana Foundation's Perps and Prediction Markets hackathon, which ran from 1 to 8 December 2026. The first measurements are dated 1 December (`evidence/night-20261202`) and the first commit 2 December, so everything in this repository is new. `docs/HACKATHON.md` is the ten-minute tour for a judge, and the hosted site is https://vigil-demo-six.vercel.app.

![The Borrow page in demo mode: account, Phoenix position with its leverage, order ticket](docs/img/borrow-terminal.png)

The Borrow page in demo mode. The account shown is fictional, and nothing is signed or sent in this mode. The demo never places a hedge: the program's hedge is in the two `rebalance-hedge-…` receipts below.

## The problem

Phoenix perps settle in USDC. Besides USDC, Phoenix's collateral registry lists six crypto assets: SOL, cbBTC, wETH, wHYPE, JitoSOL and hSOL. Each has one fixed discount, between 20% and 35%. It lists no tokenized stock (read on 8 December 2026, `evidence/phoenix-collateral-20261208`). A holder of TSLAx or SPYx who wants to trade there has to sell the stock first, or borrow USDC against it on a lending market and move it over.

Solana's lending markets take stock tokens at one weight per asset, whatever the hour. Kamino's xStocks market lends 55% against NVDAx and Jupiter Lend 65% (read on 1 December 2026; the sources are in `docs/backtest.md`). Tokenized stocks trade around the clock, but the stocks they track trade six and a half hours a weekday. One flat weight lends too little on a weekday afternoon and too much on the eve of an earnings release.

## How it works

Vigil indexes the weight on the session (open, extended hours, night, weekend, earnings window), the size of the position and a confidence level. In the published table (`risk/out/risk-params.json`), a TSLAx position under $10,000 backs new borrowing for 86.02% of its value on a weekday, 77.88% over a weekend and 46.08% across an earnings release. On a weekday the open, extended-hours and night rows carry the same weight.

When the next session's weight would leave an account short, the position is hedged before that session starts, so the borrower is not sold out. If the stock falls while its market is closed, the short gains what the stock loses, and if it rises, the reverse. The hedged part of the position keeps about the same value either way, so the program counts it at a higher weight than the rest, and the collateral covers the loan again. The hedge is an instruction of the program, `rebalance_hedge`, that any wallet can send. The program computes the size itself, opens the short in a second Phoenix account, separate from the one the borrower trades, and adds the short's margin to the borrower's debt. When the hedge is released, what comes back repays that debt. The program can pay the caller a fee on the notional traded (`rebalance_fee_bps`), which the pool lends and books on the borrower's debt.

A keeper is meant to send that instruction as each close approaches. Ours computes and simulates it and has no path to sign, so both hedge transactions of the launch were sent by hand.

The program reads an account's health three ways: one decides liquidation, one sizes the hedge, one limits new borrowing. The third gives no credit for a hedge beyond the floor its owner chose, so a hedge the program places on its own cannot be used to borrow more.

The paper's backtest runs from 2016 to 2026, with weights recalibrated every 1 January on earlier data. Against the same session weights without the hedge, the hedge cuts forced sales before a closed period from 1,158 to 78, and forced sales in all from 2,247 to 284. A flat weight matched to the same average borrowing capacity has 1,400, none of them before a close. The hedge costs a borrower who stays at the limit 6.91% of the loan a year.

The derivation, the calibration and the limits of the evidence are in the working paper, `paper/vigil-paper.pdf`.

## Why it is on Solana

- **The hedge is one transaction.** The program opens the short on Phoenix and adds the margin to the borrower's debt in the same transaction: 405,415 compute units of Solana's 1,400,000, and 318 bytes through the account's address lookup table (1,243 bytes without it, over the 1,232-byte limit) (`rebalance-hedge-nrLqsmF5…`).
- **Sell to repay is one transaction.** It releases the collateral, swaps it on Jupiter, repays and checks health in 649 bytes and 50 accounts, through two address lookup tables: the account's, of 37 addresses, and a second one the receipt lists. Everything lands or nothing does (`unwind-5Eg4CcwN…`).
- **The parts are on one chain.** The stock tokens, the USDC pool, Phoenix's perp program and Jupiter's routes are all on Solana, so the collateral, the loan, the trading account and the hedge sit under one program with no bridge.
- **The fees are small.** Each transaction the operator tool sent cost 5,000 lamports, with no priority fee, and the 13 transactions of the exit cost 65,000 lamports in all. The browser wallet added a priority fee of its own, and its transactions cost 80,000 to 155,000 lamports each.

## What happened on mainnet

Every line below has a receipt in `docs/receipts/`, and `docs/launch-facts.md` lists them in order. A claim that is not in that page is not backed.

| What                                   | Result                                                                                                                                                                                                        |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Deploy, 4 Dec                          | the bytes on chain equal the local build (`deploy-4fAngP3K…`)                                                                                                                                                 |
| Position                               | 12 USDC lent, 0.0262 TSLAx posted as collateral, 4 USDC borrowed into a Phoenix trader account                                                                                                                |
| Hedge opened by the program, Fri 4 Dec | a short on the TSLA perp, 0.565799 USDC of margin (`rebalance-hedge-nrLqsmF5…`)                                                                                                                               |
| Weekend gap                            | on Monday at 14:37 UTC the program priced TSLAx at 360.57, which is 12.5% under the TSLA perp's mark of Friday (412.03)                                                                                       |
| Hedge released, Mon 7 Dec              | 1.279487 USDC came back to the pool and off the debt, +0.713688 over the weekend; by our estimate about half of the collateral's fall, which is what a 50% hedge floor asks for (`rebalance-hedge-3BsRvoXL…`) |
| One liquidation by the bot             | repaid 1.2 USDC, seized 0.00338264 TSLAx worth 1.219679: a 1.64% bonus (`liquidate-bot-2FxFC69R…`)                                                                                                            |
| Sell to repay                          | 0.001 TSLAx sold through a live Jupiter route and 0.359073 USDC of the debt repaid in the same transaction, 649 bytes (`unwind-5Eg4CcwN…`)                                                                    |
| Exit                                   | the rest of the debt (1.729753 USDC) repaid from the trading account's cash (`repay-3GiTsh7d…`), collateral and cash back in the wallet, the lender got 12.002261 for 12 USDC                                 |

**Check it in two minutes.** Each link opens a transaction of the launch in a block explorer.

- [The program](https://solscan.io/account/BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY), deployed on 4 Dec.
- [The borrow](https://solscan.io/tx/5PnpVtnHiAeX2HmjpuPFTBKshoFJtt7wv8W6AswtQFRG5xCCGhYwqFqJzpCmHqbSkChMZ7wP2ZKKp7WoESrvJaEM): 4 USDC leave the pool for a Phoenix trader account that a program address owns.
- [The hedge, opened](https://solscan.io/tx/nrLqsmF5D3tCLhiawgGCvXpHeSNmi8Qbh9YgdtZwJAzYQwfQ18Tv9SWXs9FH7UtbJDX5YC8X5bkZEGwNvRTnWxN): in one transaction the program opens a short on the TSLA perp and adds its margin to the debt.
- [The hedge, released](https://solscan.io/tx/3BsRvoXLBh4EjSCXHf1mN4CVQ5vZBX4y6wbvzEZiygdRsCAaCKe3whPbgDB7QBENhwpghwWPmtKgAvwB1qr6WKA1): 1.279487 USDC come back to the pool.
- [The liquidation](https://solscan.io/tx/2FxFC69RyqsJ33sRhNbRuTmvjXz7SnnDMmaeKEDeCRo6iEis9u1QCjgMvLooVSppqtk4ap8nKqa2PTUTe4zpAHGq) and [the sell to repay](https://solscan.io/tx/5Eg4CcwNEqtjZHQkG4ng1wQsZosr9BC7kbbjDJVBpnhvWqw3mQzz5usjC2EfAACSU9LxiuEUjiohddHR4QTxBzGb).

`docs/receipts/README.md` says how to check any receipt against the chain without trusting this page.

**Addresses.** Everything is on Solana mainnet. Every address below is recorded in the receipts of `docs/receipts/`, and all of them were read again from the chain on 8 December 2026 (slot 479,029,727).

| What                              | Address                                                                                                                                                                                                                                                            |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Program                           | [`BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`](https://solscan.io/account/BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY)                                                                                                                                          |
| Its program-data account          | [`5Um6H6TAfGPHKEDfZEWXp61Wsvt6xLUES2w38TRUzjTz`](https://solscan.io/account/5Um6H6TAfGPHKEDfZEWXp61Wsvt6xLUES2w38TRUzjTz): the 713,016-byte binary, last deployed at slot 477,396,866                                                                              |
| Deploy transaction                | [`4fAngP3KaAZ1zh8qgKXpsC11eqQJ3197zmxRVyT1qAFukqE9yqZnxPY27H5fxABRHbjGqsmePqrtstScGkZRFa2x`](https://solscan.io/tx/4fAngP3KaAZ1zh8qgKXpsC11eqQJ3197zmxRVyT1qAFukqE9yqZnxPY27H5fxABRHbjGqsmePqrtstScGkZRFa2x)                                                       |
| Upgrade authority and pool admin  | [`XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM`](https://solscan.io/account/XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM), the one wallet that also played every role of the launch                                                                                  |
| Pool                              | [`BHLVYCjtUQ1JttnLtztv2oX5t9i1HifzfnHSuD5xsxsd`](https://solscan.io/account/BHLVYCjtUQ1JttnLtztv2oX5t9i1HifzfnHSuD5xsxsd)                                                                                                                                          |
| The pool's USDC vault             | [`CCk57j8qd4Pwx88p6XMLpD4qSDjyGsR7DwyPhC9veWAW`](https://solscan.io/account/CCk57j8qd4Pwx88p6XMLpD4qSDjyGsR7DwyPhC9veWAW)                                                                                                                                          |
| Market calendar                   | [`4MznYgGcjTrLCy1NCwUw9x4wNdeoaUMXneJ4YU4gyeoB`](https://solscan.io/account/4MznYgGcjTrLCy1NCwUw9x4wNdeoaUMXneJ4YU4gyeoB)                                                                                                                                          |
| TSLAx listing                     | [`2WRQnEWMoyhq5WoamPEezrVngk6brD8fWC2CyDyWnSXw`](https://solscan.io/account/2WRQnEWMoyhq5WoamPEezrVngk6brD8fWC2CyDyWnSXw), for the mint [`XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB`](https://solscan.io/account/XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB)    |
| Margin account of the launch      | [`9Xu3BZn4i5NJ8iujShpUctrVGNcwS4pteWsKXMpNmGjH`](https://solscan.io/account/9Xu3BZn4i5NJ8iujShpUctrVGNcwS4pteWsKXMpNmGjH)                                                                                                                                          |
| Its Phoenix trader accounts       | trading [`DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH`](https://solscan.io/account/DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH), hedge [`8jyybo8g6tpW7d7KYwGCyxWFHuSsPc9rsfjGd3R3kr2f`](https://solscan.io/account/8jyybo8g6tpW7d7KYwGCyxWFHuSsPc9rsfjGd3R3kr2f) |
| Phoenix's program                 | [`EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih`](https://solscan.io/account/EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih)                                                                                                                                          |
| Lookup table of the sell to repay | `Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt`, closed at the exit                                                                                                                                                                                                 |

**Who sent them.** The 34 receipts cover 35 transactions, because creating the lookup table took two. The operator tool (`tools/vigil-cli`) sent 24 and the liquidator bot sent the liquidation. The deploy went through `solana program deploy`. The two Phoenix registrations of 2 Dec, the two swaps, the sell to repay and the four lookup-table transactions went through the scripts in `scripts/g0-mainnet` and `scripts/mainnet`. During the launch the app and the keeper sent none.

**The app, after the exit.** A browser wallet signed eighteen transactions through the app, run locally against mainnet, in three sessions. None of these receipts is among the 34.

- Evening of 7 Dec: a lend and a redeem of 1 USDC (`docs/receipts/app-session-20261207/`).
- Later that evening: a lend, a deposit of 0.005 TSLAx, a borrow of 0.4 USDC into the trading account, a buy and a reduce-only sell of 0.001 TSLA on the Phoenix perp, a repay from the wallet, a withdrawal from the trading account and a redeem (`docs/receipts/app-session-20261207-full-flow/`).
- Morning of 8 Dec, on the rebuilt Borrow page: a lend, a deposit, a borrow, a buy and a reduce-only sell on the perp, a repay from the trading account, a repay from the wallet and a redeem (`docs/receipts/app-session-20261208/`).

**The keeper.** Its weekend simulation on the launch account (4 Dec 21:36 UTC to 7 Dec 10:36 UTC, 723 complete ticks) is in `docs/receipts/launch-keeper-weekend.json`. At 578 ticks its simulated `rebalance_hedge` call passed: the program would have resized the short or moved margin between the pool and the hedge account, and the journal does not record which. At 145 the program answered that there was nothing to rebalance. Nothing in it was signed.

## What is not proven

- **One wallet played every role**: lender, borrower, admin and liquidator. There is no second user and no independent liquidator.
- **Nothing ran on its own.** Both hedge transactions were sent by hand, the keeper simulates and cannot sign, and the liquidation was staged by lowering the weights for four and a half minutes. The weekend hedge existed because the owner had set a 50% hedge floor: at the published weights the program's own trigger fires before an earnings release and not before an ordinary weekend.
- **The sizes are tiny on purpose**: 12 USDC lent and about $11 of collateral. Nothing here says how it behaves at size.
- **The backtest is not a track record.** The rule's gain over a flat weight is not distinguishable at 95%, its rate rests on 5 bad-debt events in 11 years, and with no keeper it loses more than the flat weight.
- **The app was signed from the launch wallet, in a local build**, not from the hosted site, and no order sized by the leverage control has been signed.
- **The launch is over.** The program is still deployed and the pool still exists, but nobody is on the allowlist, so a page that reads mainnet shows an empty protocol.
- **The code has not been audited.**

`docs/limits.md` gives each of these in full, with the figures.

## What a borrower can do

The pool is allowlisted and the list is empty since the launch was exited: each of these needs the admin to allow the wallet first.

In the app:

- Deposit TSLAx as collateral, borrow USDC into the trading account, repay from the wallet or from the trading account, and withdraw trading cash.
- Trade on Phoenix from the trading account the pool funds (a market order the wallet signs; Vigil is not in the path).
- Size an order by leverage. The ticket reads the market's leverage tiers from Phoenix's on-chain accounts, shows the leverage of each position and of the account, and blocks an order whose initial margin would exceed the account's equity.

In the program, and not in the app today:

- Set a hedge floor: the share of the position the program must keep hedged. The launch set it at 50% with the operator tool.
- Withdraw collateral, with the operator tool.
- Sell some of the collateral to repay the debt in one transaction: release the shares from the escrow, swap them on Jupiter for at least a guaranteed amount of USDC, repay, then check that the collateral left still covers the debt left. Everything lands or nothing does (`docs/unwind.md`). The launch's sale ran through `scripts/g0-mainnet`. The app has the tab, but the sale needs an address lookup table for the account, and the launch's was closed at the exit.

Lenders deposit USDC and earn the interest borrowers pay, on a kinked rate curve. In the launch 10% of that interest went to the pool's reserve.

## Run it

The checks need Node 26, pnpm 12, Rust 1.100, the Solana CLI 4.4 (for `cargo build-sbf`) and uv with Python 3.11 or later. CI runs these checks on every push to `main` and on every pull request (`.github/workflows/ci.yml`).

```bash
pnpm install
pnpm run test                        # TypeScript: app, keeper, client, mainnet scripts

scripts/fetch-mainnet-programs.sh    # Phoenix's mainnet binaries, read-only, checked against pinned hashes
scripts/build-programs.sh            # the program, with cargo build-sbf
cargo test --workspace               # program and tools on LiteSVM, against those binaries

(cd risk && uv sync && uv run pytest)   # the risk model
pnpm --filter @vigil/app dev            # the app, on http://localhost:3000
```

The app reads mainnet through its own `/api/rpc`, which relays to the server's `RPC_URL` (the public endpoint when unset). Its pages open on a demo account: the book is fictional and labelled on screen, the weights, the session and the Phoenix mark are read from mainnet, and nothing is signed or sent. The header's Demo / Mainnet switch shows the chain instead, where the pool is empty since the exit of 7 December. Judge mode and the landing page list what the launch moved, with the amounts read from its receipts. A build with `NEXT_PUBLIC_DEMO_DATA=0` opens on mainnet, and the sessions signed from a browser wallet ran on mainnet. The hosted site, https://vigil-demo-six.vercel.app, can lag `main`: a build without the switch shows mainnet only.

## Layout

| Path                        | Content                                                                             |
| --------------------------- | ----------------------------------------------------------------------------------- |
| `programs/vigil`            | the Anchor program (mainnet `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`)         |
| `crates/phoenix-cpi`        | the pinned Phoenix interface                                                        |
| `tests`                     | the program's tests on LiteSVM, against Phoenix's mainnet binaries                  |
| `app`                       | Next.js app: clock, borrower, lender, risk and judge pages                          |
| `packages/client`           | TypeScript client, health reads, sell-to-repay                                      |
| `keeper`                    | keeper (simulation only) and `keeper/liquidator`, the bot that sent the liquidation |
| `tools/vigil-cli`           | operator tool; wrote 24 of the 34 receipts                                          |
| `scripts`                   | the build, the fixtures and the mainnet scripts of the launch                       |
| `risk`, `paper`, `evidence` | calibration, working paper, measurements                                            |
| `docs`                      | design documents, `launch-facts.md` and `docs/receipts/`                            |

`docs/receipts/README.md` gives the receipt schema and how to check one against the chain.

## License

MIT, see `LICENSE`.
