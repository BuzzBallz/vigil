# Vigil

Vigil is a Solana lending pool that lends USDC against tokenized stocks, with a collateral weight that follows the market clock. Before a period when the stock cannot trade (the night, a weekend, an earnings release), the program hedges the position with a short on the stock's Phoenix perp instead of selling it, and that hedge protects the loan without adding borrowing power.

The program has been on Solana mainnet since 4 December 2026. A guarded launch ran one real position from 4 to 7 December: it was opened, hedged over the weekend, partly liquidated, sold to repay, and left with no position and no debt. The sizes were tiny on purpose, and one wallet played every role (see below).

## The problem

Tokenized stocks trade around the clock, but the stocks they track trade six and a half hours a weekday. A lender that takes them as collateral at one flat weight lends too little on a weekday afternoon and too much on the eve of an earnings release. Vigil indexes the weight on the session (open, extended hours, night, weekend, earnings window), the size of the position and a confidence level. When the next session has a lower weight, a keeper can ask the program to hedge the position before it starts, so the borrower is not sold out.

Three measures of health keep the hedge honest: one judges maintenance, one sizes the hedge, one limits new borrowing. A hedge the program places gives no new borrowing power.

The derivation, the calibration and the limits of the evidence are in the working paper, `paper/vigil-paper.pdf`.

## What happened on mainnet

Every line below has a receipt in `docs/receipts/`, and `docs/launch-facts.md` lists them in order. A claim that is not in that page is not backed.

| What                                   | Result                                                                                                                                                                                       |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Deploy, 4 Dec                          | the bytes on chain equal the local build (`deploy-4fAngP3K…`)                                                                                                                                |
| Position                               | 12 USDC lent, 0.0262 TSLAx posted as collateral, 4 USDC borrowed into a Phoenix trader account                                                                                               |
| Hedge opened by the program, Fri 4 Dec | a short on the TSLA perp, 0.565799 USDC of margin (`rebalance-hedge-nrLqsmF5…`)                                                                                                              |
| Weekend gap                            | TSLA was about 10% under Friday's mark when the cash session opened on Monday, and 12.5% under seven minutes later                                                                           |
| Hedge released, Mon 7 Dec              | 1.279487 USDC came back to the pool, +0.713688 over the weekend; by our estimate about half of the collateral's fall, which is what a 50% hedge floor asks for (`rebalance-hedge-3BsRvoXL…`) |
| One liquidation by the bot             | repaid 1.2 USDC, seized 0.00338264 TSLAx worth 1.219679: a 1.64% bonus (`liquidate-bot-2FxFC69R…`)                                                                                           |
| Sell to repay                          | 0.001 TSLAx sold through a live Jupiter route and 0.359073 USDC of the debt repaid in the same transaction, 649 bytes (`unwind-5Eg4CcwN…`)                                                   |
| Exit                                   | the rest of the debt (1.729753 USDC) repaid from the trading account's cash (`repay-3GiTsh7d…`), collateral and cash back in the wallet, the lender got 12.002261 for 12 USDC                |

The operator tool (`tools/vigil-cli`) sent 24 of the 34 receipted transactions and the liquidator bot sent the liquidation. The deploy went through `solana program deploy`; the two Phoenix registrations of 2 Dec, the two swaps, the sell to repay and the three lookup-table transactions went through the scripts in `scripts/g0-mainnet` and `scripts/mainnet`. During the launch the app and the keeper sent none. After the exit, a browser wallet signed eighteen transactions through the app, run locally against mainnet, in three sessions. On the evening of 7 Dec: a lend and a redeem of 1 USDC (`docs/receipts/app-session-20261207/`), then a lend, a deposit of 0.005 TSLAx, a borrow of 0.4 USDC into the trading account, a buy and a reduce-only sell of 0.001 TSLA on the Phoenix perp, a repay from the wallet, a withdrawal from the trading account and a redeem (`docs/receipts/app-session-20261207-full-flow/`). On the morning of 8 Dec, on the rebuilt Borrow page: the same flow, with a repay from the trading account and a repay from the wallet (`docs/receipts/app-session-20261208/`). None of these receipts is among the 34. The keeper's weekend simulation on the launch account (4 Dec 21:36 UTC to 7 Dec 10:36 UTC, 723 complete ticks, 578 `rebalance_hedge` simulations) is in `docs/receipts/launch-keeper-weekend.json`; nothing in it was signed.

## What is not proven

- **One wallet played every role**: lender, borrower, admin and liquidator. The receipts show the mechanism running with real funds, not an independent liquidator and not a second user.
- **The liquidation was staged.** The account was healthy; the admin lowered the collateral's weights for four and a half minutes so the program would allow one liquidation, then restored them. It shows the program accepts a correct liquidation, caps it and pays the bonus. It does not show an account going under on its own.
- **Both hedge transactions were sent by hand.** The keeper in `keeper/src` computes and simulates the same call and has no path to sign or send. The hedge the program sizes by itself as a close approaches, and its release at the next open, are tested on LiteSVM against mainnet's Phoenix binaries (`docs/hedge.md`), not on mainnet.
- **The sizes are tiny on purpose**: 12 USDC lent, about $11 of collateral, caps enforced by the program. Nothing here says how it behaves at size.
- **Sell to repay ran once, on 0.001 TSLAx.** It repaid 0.359073 USDC of a debt of 2.088826; the rest was repaid from the trading account's cash. Exiting a whole hedged account through the sale is tested on LiteSVM, not on mainnet.
- **The liquidator bot's profit line is an estimate.** It values the seized tokens at the program's price less a configured sale cost, and it sold nothing; its network fee is priced with a SOL price set by hand.
- **The launch is over.** The program is still deployed and the pool still exists, but nobody is on the allowlist. A page that reads mainnet now shows an empty protocol.
- **The app was signed from one browser wallet, the launch wallet, in a local build.** Eighteen transactions after the exit, in three sessions: three lends and three redeems of 1 USDC, two deposits, two borrows, two buys and two reduce-only sells on the perp, two repays from the wallet, one repay from the trading account and one withdrawal from the trading account. The wallet is also the admin, so this is not a second user, and the deployed site was not the one used. Not signed from a browser wallet: opening and linking the margin account (it existed already) and sell to repay (it cannot run since the lookup table was closed at the exit). The app has no button to withdraw collateral, so the operator tool withdrew the 0.005 TSLAx after each session; every allow and revoke was the operator tool's too.
- **The paper's backtest**: out of sample, the program's rule loses 0.0398% of loans a year against 0.453% for a flat weight matched to the same borrowing capacity. That difference is not distinguishable at 95%. The difference with session-aware weights without the hedge is.
- **Depth**: 50 read-only passes on Phoenix's stock perps from Friday to Monday, 36 of them in the weekend band (`evidence/weekend-20261205`), show no refused quote and a median cost of 9 bps for a $100,000 sale of TSLA. They are quotes, not fills, and the schedule missed many passes (the README of that folder has the gaps).

## What a borrower can do

The pool is allowlisted and the list is empty since the launch was exited: each of these needs the admin to allow the wallet first.

- Deposit TSLAx as collateral and borrow USDC.
- Set a hedge floor: the share of the position the program must keep hedged.
- Trade on Phoenix from the trading account the pool funds (a market order the wallet signs; Vigil is not in the path).
- Sell some of the collateral to repay the debt in one transaction: release the shares, swap them on Jupiter, check that the wallet still holds them and received at least the guaranteed USDC, repay, check health. Everything lands or nothing does (`docs/unwind.md`).

Lenders deposit USDC and earn interest on a kinked rate curve.

## Run it

```bash
pnpm install
pnpm run test              # TypeScript packages
cargo test --workspace     # program and tools, needs the Solana toolchain
pnpm --filter @vigil/app dev
```

The app reads mainnet through its own `/api/rpc`, which relays to the server's `RPC_URL` (the public endpoint when unset). Set `NEXT_PUBLIC_DEMO_DATA=1` to run it with fictional data, labelled on screen. The hosted site, https://vigil-demo-six.vercel.app, reads mainnet: it shows an empty protocol and the launch figures.

## Layout

| Path                        | Content                                                                             |
| --------------------------- | ----------------------------------------------------------------------------------- |
| `programs/vigil`            | the Anchor program (mainnet `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`)         |
| `crates/phoenix-cpi`        | the pinned Phoenix interface                                                        |
| `app`                       | Next.js app: borrower, lender, risk and judge pages                                 |
| `packages/client`           | TypeScript client, health reads, sell-to-repay                                      |
| `keeper`                    | keeper (simulation only) and `keeper/liquidator`, the bot that sent the liquidation |
| `tools/vigil-cli`           | operator tool; wrote 24 of the 34 receipts                                          |
| `risk`, `paper`, `evidence` | calibration, working paper, measurements                                            |
| `docs`                      | design documents, `launch-facts.md` and `docs/receipts/`                            |

`docs/receipts/README.md` gives the receipt schema and how to check one against the chain.
