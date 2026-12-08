# The third browser-wallet session, 8 December 2026

On the morning of 8 December the owner ran the app again, a local build of `main` at `b104436` with the
rebuilt Borrow page, against mainnet without demo data, and signed the whole flow from the same browser
wallet (Phantom). Eleven transactions, from 08:42:37 to 09:21:34 UTC; eight were signed in the browser
wallet. These eleven receipts are apart from the 34 of the launch in the folder above.

| File | What | Written by |
|---|---|---|
| `allow-5DTfn6RJLp3k5eYY.json` | the wallet allowed | operator tool |
| `app-lend-2NsymAuL3FYwgQ4T.json` | 1 USDC lent, signed in the browser wallet through the app's Lend page | from chain data, after the fact |
| `app-deposit-3x9f1KmQjdgmVMkR.json` | 0.005 TSLAx deposited as collateral, signed the same way through the ticket of the Borrow page | from chain data, after the fact |
| `app-borrow-5z1zswY5Q2R88G4Y.json` | 0.4 USDC borrowed into the trading account, signed the same way | from chain data, after the fact |
| `app-trade-buy-eykS2hX9xjQSKSBa.json` | a Phoenix market order, buy 0.001 TSLA on the perp, signed by the wallet as the trading account's delegate (no Vigil instruction) | from chain data, after the fact |
| `app-trade-sell-3GMyJykiTkoo8vdX.json` | a reduce-only Phoenix market order, sell 0.001 TSLA, which closed the position, signed the same way | from chain data, after the fact |
| `app-repay-from-trade-3oun6rLzJSw5gXs4.json` | repay from the trading account: all its cash, 0.399572 USDC, went to the pool; the first such repay signed from a browser wallet | from chain data, after the fact |
| `app-repay-5PRW9uQe4hiRCn3M.json` | repay from the wallet: the rest of the debt, 0.00043 USDC | from chain data, after the fact |
| `app-redeem-2tGd4edJMAQtV8kE.json` | every share redeemed for 1.000000 USDC, signed through the Lend page | from chain data, after the fact |
| `withdraw-4SYK3xgWJ6nc2gbJ.json` | the 0.005 TSLAx of collateral withdrawn (the app has no button for it) | operator tool |
| `revoke-2GxTMNgsW7pyASid.json` | the wallet revoked | operator tool |

What they show and what they do not is in `docs/launch-facts.md`, section 9.
