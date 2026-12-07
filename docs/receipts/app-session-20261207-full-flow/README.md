# The second browser-wallet session of 7 December 2026

Half an hour after the first session (`../app-session-20261207/`), the owner ran the app again, a local
build of `main` at `3606a99`, against mainnet without demo data, and signed from the same browser wallet
(Phantom) through the borrower's pages as well as the Lend panel. Twelve transactions, from 19:56:28 to
20:00:50 UTC; eight were signed in the browser wallet. These twelve receipts are apart from the 34 of the
launch in the folder above.

| File | What | Written by |
|---|---|---|
| `allow-4LKqwthuqEREccps.json` | the wallet allowed | operator tool |
| `app-lend-5ULSCJ3gkDHuuTZX.json` | 1 USDC lent, signed in the browser wallet through the app's Lend panel | from chain data, after the fact |
| `app-deposit-29EuNDT9juJ5w6KS.json` | 0.005 TSLAx deposited as collateral, signed the same way through the Borrow page | from chain data, after the fact |
| `app-borrow-2GWyFHmYrRPrEvF4.json` | 0.4 USDC borrowed into the trading account, signed the same way | from chain data, after the fact |
| `app-trade-buy-2MXVM2KHPi9A5HrM.json` | a Phoenix market order, buy 0.001 TSLA on the perp, signed by the wallet as the trading account's delegate (no Vigil instruction) | from chain data, after the fact |
| `app-trade-sell-3itd95BGTs93dAKq.json` | a reduce-only Phoenix market order, sell 0.001 TSLA, which closed the position, signed the same way | from chain data, after the fact |
| `app-repay-2fn4h4WbKARRojfg.json` | repay from the wallet: 0.5 typed, the program capped it at the debt and took 0.400001 USDC | from chain data, after the fact |
| `app-withdraw-from-trade-PbeytpqxJTqmdgcZ.json` | 0.39 USDC withdrawn from the trading account to the wallet, signed the same way | from chain data, after the fact |
| `app-redeem-4RxJaW96A7FLRhVq.json` | every share redeemed for 1.000000 USDC, signed through the Lend panel | from chain data, after the fact |
| `withdraw-cash-2mqQC4L94MB7Uvqx.json` | the rest of the trading account's cash (0.009612 USDC) withdrawn | operator tool |
| `withdraw-HkHudy2hCFUcsAsy.json` | the 0.005 TSLAx of collateral withdrawn (the app has no button for it) | operator tool |
| `revoke-5ssDgTPX6PFGWdCv.json` | the wallet revoked | operator tool |

What they show and what they do not is in `docs/launch-facts.md`, section 9.
