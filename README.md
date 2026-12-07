# Vigil

Vigil is a Solana lending pool that lends USDC against tokenized stocks, with a collateral weight that follows the market clock. Before a period when the stock cannot trade (the night, a weekend, an earnings release), the program hedges the position with a short on the stock's Phoenix perp instead of selling it, and that hedge protects the loan without adding borrowing power.

The program is live on Solana mainnet as a guarded launch: one asset (TSLAx), one borrower, caps of 5.5 USDC of debt, 12 USDC lent. Everything below says whether it was proven on mainnet, on a local chain, or not at all.

## The problem

Tokenized stocks trade around the clock, but the stocks they track trade six and a half hours a weekday. A lender that takes them as collateral at one flat weight lends too little on a weekday afternoon and too much on the eve of an earnings release. Vigil indexes the weight on the session (open, extended hours, night, weekend, earnings window), the size of the position and a confidence level. When the next session has a lower weight, a keeper hedges the position before it starts, so the borrower is not sold out.

Three measures of health keep the hedge honest: one judges maintenance, one sizes the hedge, one limits new borrowing. A hedge the program places gives no new borrowing power.

The derivation, the calibration and the limits of the evidence are in the working paper, `paper/vigil-paper.pdf`.

## What a borrower can do

- Deposit TSLAx as collateral and borrow USDC (`borrow`).
- Set a hedge floor: the share of the position the program must keep hedged (`set-hedge-floor`).
- Trade on Phoenix from the trading account the pool funds (a market order the wallet signs; Vigil is not in the path).
- Sell some of the collateral to repay the debt in one transaction: release the shares, swap them on Jupiter, check that the wallet still holds them and received at least the guaranteed USDC, repay, check health. Everything lands or nothing does (`docs/unwind.md`).

Lenders deposit USDC and earn interest on a kinked rate curve (`lend`, `redeem`).

## What is proven, and where

| Claim                                                                                                                                                 | Evidence                                                                                   | Status                                                                                                                                          |
| ----------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| The program is deployed and the on-chain bytes equal the local build                                                                                  | `docs/receipts/deploy-4fAngP3KaAZ1zh8q.json`                                               | proven on mainnet                                                                                                                               |
| The pool, the calendar and the TSLAx listing were created; a lender deposited 12 USDC; a borrower deposited TSLAx and borrowed 4 USDC                 | `docs/receipts/` (`init-pool`, `init-calendar`, `list-asset`, `lend`, `deposit`, `borrow`) | proven on mainnet, 4 Dec                                                                                                                        |
| The program placed a hedge on the TSLA perp (`HedgeRebalanced`), and two Phoenix orders were sent from the trading account                            | `set-hedge-floor`, `rebalance-hedge`, `trade` receipts                                     | proven on mainnet, 4 Dec                                                                                                                        |
| Account health, the session clock and the hedge simulate correctly against live mainnet                                                               | the keeper's weekend simulation (Fri 21:36 UTC to Mon 10:36 UTC), the app's judge page     | simulated, nothing signed                                                                                                                       |
| Sell-to-repay is built in the app and the client, and its transaction simulates successfully on mainnet for a sale of 10% and of 100% of the position | `packages/client`, `app/lib/sell-to-repay.ts`                                              | simulated; **no landed transaction through a real Jupiter route**                                                                               |
| The program's rules (lending, health, hedge, liquidation, unwind)                                                                                     | Rust tests on LiteSVM with the real Phoenix binaries                                       | proven on a local chain                                                                                                                         |
| The rule loses 0.0398% of loans a year in the paper's out-of-sample backtest, against 0.453% for a flat weight matched to the same borrowing capacity | `paper/`, `docs/backtest.md`                                                               | measured; the difference with the flat weight is **not distinguishable at 95%**, the difference with session-aware weights without the hedge is |
| The Phoenix perp had depth and a live index at night (a $100k sale cost 13 to 21 bps against the mark, median per session)                            | `evidence/night-20261202`                                                                  | measured on one night, other nights not shown                                                                                                   |

## What is not proven

- No keeper sends transactions. The hedges of the launch were sent by hand with the operator tool (`tools/vigil-cli`, binary `vigil`); the keeper in `keeper/` calculates them and simulates them, and its journal is the record.
- Sell-to-repay has not landed on mainnet. A live Jupiter route cannot be replayed offline.
- The borrower flow in the app has not been signed from a real wallet.
- The app's wallet panels need a browser RPC provider; the public mainnet endpoint refuses browser requests.
- Prices and the order book at Monday's open were not seen before the rehearsal. The Monday sequence (release the weekend hedge, one liquidation, the exit) was rehearsed on a copy of the live state (`scripts/mainnet/MONDAY.md`, `tools/vigil-cli/tests/mainnet_monday.rs`); the rehearsal is not a receipt.
- The pool is guarded: the admin can pause, and the caps are small. That is a launch choice, not a claim of decentralization.

## Run it

```bash
pnpm install
pnpm run test              # TypeScript packages
cargo test --workspace     # program and tools, needs the Solana toolchain
pnpm --filter @vigil/app dev
```

Set `NEXT_PUBLIC_DEMO_DATA=1` to run the app with fictional data (labelled on screen). The judge page (`/judge`) reads the real launch account without a wallet.

A hosted demo with fictional data: https://vigil-demo-six.vercel.app

## Layout

| Path                        | Content                                                                     |
| --------------------------- | --------------------------------------------------------------------------- |
| `programs/vigil`            | the Anchor program (mainnet `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`) |
| `crates/phoenix-cpi`        | the pinned Phoenix interface                                                |
| `app`                       | Next.js app: borrower, lender, risk and judge pages                         |
| `packages/client`           | TypeScript client, health reads, sell-to-repay                              |
| `keeper`                    | keeper (simulation) and `keeper/liquidator`                                 |
| `tools/vigil-cli`           | operator tool; writes the receipts                                          |
| `risk`, `paper`, `evidence` | calibration, working paper, measurements                                    |
| `docs`                      | design documents and `docs/receipts/`                                       |

## Receipts

`docs/receipts/` holds one JSON file per transaction sent to a real cluster, with public chain data only (`docs/receipts/README.md` gives the schema and how to check one against the chain).
