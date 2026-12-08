# Vigil: hackathon submission

Vigil lends USDC against tokenized stocks on Solana, with a collateral weight that follows the market clock. Before a period when the stock cannot trade, the program hedges the position with a short on the stock's Phoenix perp instead of selling it, and that hedge protects the loan without adding borrowing power.

## What to look at, in ten minutes

1. `README.md`: what happened on mainnet and what is not proven.
2. `docs/launch-facts.md`: the guarded launch of 4 to 7 December, receipt by receipt. Open any signature in a block explorer; `docs/receipts/README.md` says how to check a receipt against the chain.
3. `docs/claims.md`: every claim the pitch makes, with its evidence and its status.
4. The three transactions that matter most: the short opened by the program (`rebalance-hedge-nrLqsmF5…`), its release (`rebalance-hedge-3BsRvoXL…`), and the sell to repay (`unwind-5Eg4CcwN…`).
5. `paper/vigil-paper.pdf`: the derivation of the weight and the backtest, with its caveats.
6. `docs/dx-journal.md`: what got in the way.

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

Not proven, and said so: one wallet played every role; the liquidation was staged by lowering the weights for four and a half minutes; every hedge was sent by hand, the keeper has never sent a transaction, and the hedge the program sizes by itself before a close ran on LiteSVM only; the sizes are tiny (about $11 of collateral); sell to repay ran once on 0.001 TSLAx and repaid part of the debt, the rest came from the trading account's cash; in the app, the one browser wallet was the launch wallet, which is also the admin, on a local build and not the deployed site; opening the account and sell to repay were not signed from a browser wallet, and the app has no button to withdraw collateral.

The launch is over. The program is deployed and the pool exists, but nobody is on the allowlist, so a page that reads mainnet shows an empty protocol.

## Run it

```bash
pnpm install
pnpm run test
cargo test --workspace
pnpm --filter @vigil/app dev
```

`NEXT_PUBLIC_DEMO_DATA=1` runs the app with fictional data, labelled on screen.
