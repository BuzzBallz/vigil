# Claims ledger

Every claim the README, the pitch and the technical video make, with what backs it. A claim with no row here is not made. Sources: `docs/launch-facts.md` (**LF**, with its section), the receipts in `docs/receipts/`, the paper, and the tests. Status: **mainnet** (receipt), **local chain** (LiteSVM against mainnet's Phoenix binaries), **simulated** (nothing signed), **measured** (read-only data), **stated** (a design decision or a reading, not a result).

| # | Claim | Evidence | Status |
|---|---|---|---|
| 1 | The program is on Solana mainnet and its bytes equal the local build | `deploy-4fAngP3K…`; LF 2 | mainnet |
| 2 | The program has not been upgraded since 4 Dec | LF 2 (program-data slot unchanged, read 7 Dec) | mainnet |
| 3 | 12 USDC were lent, 0.0262 TSLAx posted, 4 USDC borrowed into a Phoenix trader account | `lend-`, `deposit-`, `borrow-` receipts; LF 3 | mainnet |
| 4 | The program, not a person's order, opened the short on the TSLA perp on Friday 4 Dec | `rebalance-hedge-nrLqsmF5…`; LF 3 | mainnet |
| 5 | The same call closed the short on Monday 7 Dec and returned 1.279487 USDC for 0.565799 of margin (+0.713688) | `rebalance-hedge-3BsRvoXL…`; LF 4 | mainnet |
| 6 | TSLA was about 10% under Friday's mark when the cash session opened, and 12.5% under seven minutes later | LF 4 (the program priced TSLAx at 360.57, Friday's mark 412.03) | mainnet read |
| 7 | The hedge covered about half of the collateral's fall | LF 4, labelled inferred | stated |
| 8 | A liquidation was accepted, capped, and paid a 1.64% bonus (1.2 USDC repaid, 0.00338264 TSLAx seized) | `liquidate-bot-2FxFC69R…`; LF 4 | mainnet |
| 9 | The liquidation was staged: the admin lowered the weights for four and a half minutes | `set-weights-5kAhqnqg…`, `set-weights-2p2YZMTa…`; LF 6.2 | mainnet |
| 10 | Sell to repay ran once, on 0.001 TSLAx, through a live Jupiter route, in one transaction of 649 bytes | `unwind-5Eg4CcwN…`; LF 4 | mainnet |
| 11 | The account was left with no position and no debt (the margin account itself is still open), and the lender redeemed 12.002261 for 12 | `redeem-5nHrKYVU…`; LF 1 | mainnet |
| 12 | One wallet played the lender, borrower, admin and liquidator | LF 6.1 | mainnet |
| 13 | Every hedge transaction on mainnet was sent by hand; the keeper has never sent one | LF 6.3; `keeper/src` has no signing path | mainnet |
| 14 | The keeper simulated `rebalance_hedge` on the launch account for 61 hours (723 complete ticks, 578 simulations), nothing signed | `launch-keeper-weekend.json`, `keeper-weekend-journal.jsonl` | simulated |
| 15 | The hedge the program sizes by itself before a close, and its release at the next open, work | `tests/hedge.rs`, `docs/hedge.md` | local chain |
| 16 | A whole hedged account can exit through sell to repay | `tests/unwind.rs`, `docs/unwind.md` | local chain |
| 17 | A hedge the program places gives no new borrowing power | `tests/borrowing_measure.rs`, `docs/hedge.md` addendum | local chain |
| 18 | Over the 50 read-only weekend passes, no quote was refused; selling $100,000 of TSLA cost 9 bps at the median against the mark | `evidence/weekend-20261205`; LF 5 | measured (quotes, not fills) |
| 19 | The perp had depth and a live index on the night of 1 to 2 Dec | `evidence/night-20261202` | measured (one night) |
| 20 | Out of sample, the program's rule loses 0.0398% of loans a year, against 0.453% for a flat weight matched to the same borrowing capacity; that difference is not distinguishable at 95% | `paper/vigil-paper.pdf`, `docs/backtest.md` | measured |
| 21 | Against session-aware weights without the hedge, the difference is distinguishable | `paper/vigil-paper.pdf` | measured |
| 22 | Jupiter's answer is untrusted: the transaction fails unless the owner still holds the shares and received the guaranteed USDC | `packages/client/test/sell-to-repay.test.ts`; `unwind-5Eg4CcwN…` landed through it | local chain, one mainnet run |
| 23 | The app reads mainnet through its own relay and does not expose a provider key | `app/test/rpc-relay.test.ts` | local checks |

## Claims this project does not make

- That the system is safe at size: the launch held about $11 of collateral.
- That an independent liquidator, or a second user, has used it.
- That an account went under on its own: the one liquidation was staged.
- That the app's wallet panels were signed from a browser wallet against the launch account.
- That the keeper sends transactions.
- Any yield, user count or audit.
