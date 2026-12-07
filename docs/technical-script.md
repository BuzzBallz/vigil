# Technical video script (5 minutes, target 4:45)

For engineers who judge the entry. Each line is one scene of the second prompt in `docs/video-prompts.md`. Say a figure only if it is in `docs/claims.md`.

| Time | Scene | Line |
|---|---|---|
| 0:00 to 0:30 | The thesis | Vigil is one Solana program, a Phoenix perp as the hedge venue, a keeper that calculates, and an app. |
| 0:30 to 1:20 | Three measures of health | A hedge the program places can restore health, but cannot raise the borrowing limit. One measure judges maintenance, one sizes the hedge, one limits new borrowing. |
| 1:20 to 2:10 | The weight table | The weight comes from five terms: the move while nothing can be done, the cost of the exit, the basis, the liquidation bonus, and a model margin. The margin is policy, not a measurement. |
| 2:10 to 3:10 | Sell to repay | Jupiter's answer is untrusted. The guarantee is on chain: the transaction fails unless the owner still holds the shares and received the guaranteed USDC. It ran once on mainnet, on 0.001 TSLAx, in 649 bytes. |
| 3:10 to 4:00 | Receipts | Every step of the launch has a receipt with public chain data only. The 24 written by the operator tool hold the signature, the program hash, the simulation before signing, and the state before and after. |
| 4:00 to 4:45 | Proven and not proven | Proven: the deploy, a hedge opened and released by the program, one liquidation, one sell to repay, the exit. Not proven: independent users, an account going under on its own, a keeper that sends. The backtest difference with the flat weight is not distinguishable at 95%. This is what we proved, and what we did not. |

Hold the repository link on screen for the last five seconds.
