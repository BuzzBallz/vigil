# Vigil: hackathon submission

Vigil lets a holder of tokenized stocks use them as margin for Phoenix perps on Solana without selling them. A pool lends USDC against the stocks at a weight that follows the market clock. When a lower weight would leave an account short, the program hedges the collateral with a short on the stock's Phoenix perp instead of selling it. At the published weights that happens before an earnings release, and before an ordinary weekend only when the owner has asked for a hedge floor. A hedge the program places on its own adds no borrowing power.

Phoenix settles in USDC, and its collateral registry lists six crypto assets and no tokenized stock (read on 8 December 2026, `evidence/phoenix-collateral-20261208`). Solana's lending markets take stock tokens at one flat weight, whatever the hour.

## What to look at, in ten minutes

1. `README.md`: what happened on mainnet and what is not proven. `docs/limits.md` gives the limits in full.
2. `docs/launch-facts.md`: the guarded launch of 4 to 7 December, receipt by receipt. Open any signature in a block explorer; `docs/receipts/README.md` says how to check a receipt against the chain.
3. `docs/claims.md`: every claim the pitch makes, with its evidence and its status.
4. The three transactions that matter most: the short opened by the program (`rebalance-hedge-nrLqsmF5…`), its release (`rebalance-hedge-3BsRvoXL…`), and the sell to repay (`unwind-5Eg4CcwN…`).
5. `paper/vigil-paper.pdf`: the derivation of the weight and the backtest, with its caveats.
6. `docs/dx-journal.md`: what got in the way.

The program is [`BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`](https://solscan.io/account/BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY) on Solana mainnet. The README's address table gives every other account of the launch: the pool, its vault, the calendar, the listing, the margin account and its two Phoenix trader accounts.

## What was built

| Part | Where |
|---|---|
| The program: pool, health, hedge, liquidation, unwind | `programs/vigil` |
| The Phoenix interface, pinned | `crates/phoenix-cpi` |
| The app: borrower, lender, risk and judge pages | `app` |
| The client and sell-to-repay | `packages/client` |
| The keeper (simulation only) and the liquidator bot | `keeper`, `keeper/liquidator` |
| The operator tool, which wrote 24 of the 34 receipts | `tools/vigil-cli` |
| Calibration, paper, measurements | `risk`, `paper`, `evidence` |

## What is proven, and what is not

Proven on mainnet, with receipts: the deploy, a lend, a deposit and a borrow, a hedge opened and released by the program, one liquidation by the bot, one sell to repay through a live Jupiter route, and the exit; after the exit, a browser wallet signed eighteen transactions through the app, run locally against mainnet, in three sessions: three lends and three redeems of 1 USDC, two deposits of 0.005 TSLAx, two borrows of 0.4 USDC into the trading account, two buys and two reduce-only sells of 0.001 TSLA on the Phoenix perp, two repays from the wallet, one repay from the trading account and one withdrawal from the trading account.

Not proven, and said so: one wallet played every role; the liquidation was staged by lowering the weights for four and a half minutes; every hedge was sent by hand, the keeper has never sent a transaction, and the hedge the program sizes by itself before a close ran on LiteSVM only; the weekend hedge of the launch came from the owner's 50% floor, because at the published weights the program's own trigger fires before an earnings release and not before an ordinary weekend; the sizes are tiny (about $11 of collateral); sell to repay ran once on 0.001 TSLAx and repaid part of the debt, the rest came from the trading account's cash; in the app, the one browser wallet was the launch wallet, which is also the admin, on a local build and not the deployed site; opening the account and sell to repay were not signed from a browser wallet, and the app has no button to withdraw collateral; the leverage read-out and the leverage control of the order ticket were added on 8 Dec after the last signed session, and no order sized with them has been signed; the code has not been audited.

The launch is over. The program is deployed and the pool exists, but nobody is on the allowlist, so a page that reads mainnet shows an empty protocol.

## Run it

The checks need Node 26, pnpm 12, Rust 1.100, the Solana CLI 4.4 (for `cargo build-sbf`) and uv with Python 3.11 or later. CI runs them on every push to `main` and on every pull request (`.github/workflows/ci.yml`).

```bash
pnpm install
pnpm run test                        # TypeScript: app, keeper, client, mainnet scripts

scripts/fetch-mainnet-programs.sh    # Phoenix's mainnet binaries, read-only, checked against pinned hashes
scripts/build-programs.sh            # the program, with cargo build-sbf
cargo test --workspace               # program and tools on LiteSVM, against those binaries

(cd risk && uv sync && uv run pytest)   # the risk model
pnpm --filter @vigil/app dev            # the app, on http://localhost:3000
```

The app pages open on a demo account: fictional, labelled on screen, nothing signed. The header's Demo / Mainnet switch shows the chain, and `NEXT_PUBLIC_DEMO_DATA=0` makes a build open on mainnet.
