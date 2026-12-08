# Claims ledger

Every claim the README makes, with what backs it. A claim with no row here is not made. Sources: `docs/launch-facts.md` (**LF**, with its section), the receipts in `docs/receipts/`, the paper, and the tests. Status: **mainnet** (receipt), **local chain** (LiteSVM against mainnet's Phoenix binaries), **simulated** (nothing signed), **measured** (read-only data), **stated** (a design decision or a reading, not a result).

| # | Claim | Evidence | Status |
|---|---|---|---|
| 1 | The program is on Solana mainnet and its bytes equal the local build | `deploy-4fAngP3K…`; LF 2 | mainnet |
| 2 | The program has not been upgraded since 4 Dec | LF 2 (program-data slot unchanged, read 7 Dec) | mainnet |
| 3 | 12 USDC were lent, 0.0262 TSLAx posted, 4 USDC borrowed into a Phoenix trader account | `lend-`, `deposit-`, `borrow-` receipts; LF 3 | mainnet |
| 4 | The program sized and opened the short on the TSLA perp on Friday 4 Dec, for the 50% floor the owner had set; a person sent the transaction | `rebalance-hedge-nrLqsmF5…`; LF 3, LF 6.3 | mainnet |
| 5 | The same call closed the short on Monday 7 Dec and returned 1.279487 USDC for 0.565799 of margin (+0.713688) | `rebalance-hedge-3BsRvoXL…`; LF 4 | mainnet |
| 6 | On Monday 7 Dec at 14:37 UTC the program priced TSLAx at 360.57, which is 12.5% under the TSLA perp's mark of Friday (412.03). The two are not the same price, and no file records the mark at the open of the cash session | `liquidate-bot-2FxFC69R…`; LF 4 | mainnet read |
| 7 | The hedge covered about half of the collateral's fall | LF 4, labelled inferred | stated |
| 8 | A liquidation was accepted, capped, and paid a 1.64% bonus (1.2 USDC repaid, 0.00338264 TSLAx seized, worth 1.219679) | `liquidate-bot-2FxFC69R…`; LF 4 | mainnet |
| 9 | The liquidation was staged: the admin lowered the weights for four and a half minutes | `set-weights-5kAhqnqg…`, `set-weights-2p2YZMTa…`; LF 6.2 | mainnet |
| 10 | Sell to repay ran once, on 0.001 TSLAx, through a live Jupiter route, in one transaction of 649 bytes; it repaid 0.359073 USDC of the debt and the rest (1.729753) was repaid from the trading account's cash | `unwind-5Eg4CcwN…`, `repay-3GiTsh7d…`; LF 3, LF 6.6 | mainnet |
| 11 | The account was left with no position and no debt (the margin account itself is still open), and the lender redeemed 12.002261 for 12 | `redeem-5nHrKYVU…`; LF 1 | mainnet |
| 12 | One wallet played the lender, borrower, admin and liquidator | LF 6.1 | mainnet |
| 13 | Every hedge transaction on mainnet was sent by hand; the keeper has never sent one | LF 6.3; `keeper/src` has no signing path | mainnet |
| 14 | The keeper simulated `rebalance_hedge` on the launch account for 61 hours (723 complete ticks, 578 simulations), nothing signed | `launch-keeper-weekend.json`, `keeper-weekend-journal.jsonl` | simulated |
| 15 | The hedge the program sizes by itself before a close, and its release at the next open, work | `tests/hedge.rs`, `docs/hedge.md` | local chain |
| 16 | A whole hedged account can exit through sell to repay | `tests/unwind.rs`, `docs/unwind.md` | local chain |
| 17 | A hedge the program places gives no new borrowing power | `tests/borrowing_measure.rs`, `docs/hedge.md` addendum | local chain |
| 18 | Over 50 read-only passes from Friday to Monday, 36 of them in the weekend band, no quote was refused; selling $100,000 of TSLA cost 9 bps at the median against the mark | `evidence/weekend-20261205`; LF 5 | measured (quotes, not fills) |
| 19 | The perp had depth and a live index on the night of 1 to 2 Dec | `evidence/night-20261202` | measured (one night) |
| 20 | Out of sample, the program's rule loses 0.0398% of loans a year, against 0.453% for a flat weight matched to its time-averaged borrowing capacity; that difference is not distinguishable at 95% [-1.021, +0.011], and the rule's rate rests on 5 bad-debt events in 11 years, 96% of the dollars in 2025 | `paper/vigil-paper.pdf`, `docs/backtest.md` | measured |
| 21 | Against session-aware weights without the hedge, the difference is -0.090% of loans a year [-0.160, -0.034], distinguishable at 95%; the bootstrap has 11 yearly blocks and no correction for multiplicity | `paper/vigil-paper.pdf` | measured |
| 22 | Jupiter's answer is untrusted: the transaction fails unless the owner still holds the shares and received the guaranteed USDC | `packages/client/test/sell-to-repay.test.ts`; `unwind-5Eg4CcwN…` landed through it | local chain, one mainnet run |
| 23 | The app reads mainnet through its own relay, which forwards six read-only methods, rebuilt from the request it checked, and refuses the rest | `app/test/rpc-relay.test.ts`, `app/test/rpc-route.test.ts` | local checks |
| 24 | Every step of the launch has a receipt with public chain data only: 34 receipts, of which the 24 written by the operator tool hold the simulation before signing and the state before and after | `docs/receipts/`; LF 3 | mainnet |
| 25 | The weight comes from five terms (the move while nothing can be done, the cost of the exit, the basis, the liquidation bonus, a model margin), and the margin is policy, not a measurement; on the token path the exit cost and the bonus enter as max(T, λ + 50 bps) | `paper/vigil-paper.pdf`, `docs/risk-calibration.md` | stated |
| 26 | The liquidator bot's profit line is an estimate: it sold nothing, and its fee uses a SOL price set by hand | LF 6.7 | stated |
| 27 | After the exit, a browser wallet signed eighteen transactions through the app, run locally against mainnet, in three sessions. On 7 Dec: a lend and a redeem of 1 USDC; then a lend, a deposit of 0.005 TSLAx, a borrow of 0.4 USDC into the trading account, a buy and a reduce-only sell of 0.001 TSLA on the Phoenix perp, a repay from the wallet, a withdrawal from the trading account and a redeem. On 8 Dec, on the rebuilt Borrow page: a lend, a deposit, a borrow, a buy and a reduce-only sell of the same sizes, a repay from the trading account, a repay of the rest from the wallet and a redeem | `docs/receipts/app-session-20261207/`, `docs/receipts/app-session-20261207-full-flow/`, `docs/receipts/app-session-20261208/`; LF 9 | mainnet |
| 28 | The hedge is one transaction of 318 bytes through the account's address lookup table (1,243 without it): the program opens the short and adds its margin to the borrower's debt. It used 405,415 compute units, and its release 420,202 | `rebalance-hedge-nrLqsmF5…`, `rebalance-hedge-3BsRvoXL…`; LF 3, 4 | mainnet |
| 29 | Each transaction the operator tool sent cost 5,000 lamports with no priority fee, and the 13 transactions of the exit cost 65,000 lamports in all; the browser wallet's transactions cost 80,000 to 155,000 lamports with the priority fee it added | LF 3, 4, 9 | mainnet |
| 30 | In the published table a TSLAx position under $10,000 backs new borrowing for 86.02% of its value on a weekday, 77.88% over a weekend and 46.08% across an earnings release | `risk/out/risk-params.json` (TSLAx, tier 0, initial level) | measured |
| 31 | In the backtest, against session-aware weights without the hedge, the hedge cuts forced sales before a closed period from 1,158 to 78 and forced sales in all from 2,247 to 284; a flat weight matched to the same average borrowing capacity has 1,400, none before a close. The hedge costs a borrower who stays at the limit 6.91% of the loan a year; session-aware weights without the hedge lose 0.130% of loans a year | `paper/vigil-paper.pdf`, `paper/generated/tab_backtest.tex`, `paper/generated/numbers.tex` | measured |
| 32 | Any wallet can send `rebalance_hedge`, and the hedge sits in a second Phoenix account, separate from the one the borrower trades | `docs/hedge.md`; `tests/g0_local.rs` (`only_the_owner_borrows_and_sets_the_floor_and_anyone_rebalances`) | local chain |
| 33 | The order ticket reads a market's leverage tiers from Phoenix's on-chain accounts, shows the leverage of each position and of the account, and blocks an order whose initial margin would exceed the account's equity. No order sized with it has been signed | `app/lib/leverage.ts`; `app/test/leverage.test.ts` (TSLA's tiers as read from mainnet on 6 Dec) | stated |
| 34 | Phoenix's collateral registry lists USDC and six crypto assets, each at one margin discount of 20% to 35%, and no tokenized stock. Kamino's xStocks market lends 55% against NVDAx and Jupiter Lend 65% | `evidence/phoenix-collateral-20261208` (read 8 Dec 2026); `docs/backtest.md`, regime A (read 1 Dec 2026) | read on a primary source |

## Claims this project does not make

- That the system is safe at size: the launch held about $11 of collateral.
- That an independent liquidator, or a second user, has used it.
- That an account went under on its own: the one liquidation was staged.
- That a second user signed in the app: the browser wallet was the launch wallet, which is also the admin, and the app was a local build, not the deployed site.
- That every step of the app was signed from a browser wallet: opening and linking the margin account (it existed already) and sell to repay (it cannot run since the lookup table was closed at the exit) were not. The app has no button to withdraw collateral, so the operator tool withdrew the 0.005 TSLAx after each session; every allow and revoke was the operator tool's.
- That the keeper sends transactions.
- Any yield or user count. The program has not been audited.
