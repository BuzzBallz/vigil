# Motion design prompts for the two videos

Paste one prompt into the motion design tool. Every figure comes from `README.md` and the receipts; change none of them without checking there first. Record the voice-over yourself and drop it on the timeline; the prompts give the lines.

## Shared style (put it at the top of both prompts)

16:9, 1920x1080, 30 fps. Dark background (near-black navy), one accent color for "hedged" (cyan), one for "danger" (amber), white text, a monospaced font for numbers and addresses. Flat vector shapes, no 3D, no stock footage, no emoji. Motion: 300 to 500 ms ease-out, numbers count up, lines draw themselves, one thing moves at a time. Every on-screen number stays at least 2 seconds. Subtitles burned in, bottom third.

## Prompt 1: pitch video, 3 minutes maximum (target 2:45)

Make a 2:45 motion design video for "Vigil", a Solana lending pool that lends USDC against tokenized stocks. Use the shared style. Scenes, with the voice-over line of each:

1. 0:00-0:20, the problem. A 24-hour dial. A stock chart is flat and greyed out from 16:00 to 09:30 and on the weekend, while a tokenized-stock chart keeps moving all night. Line: "Tokenized stocks trade all night. The stocks they track don't."
2. 0:20-0:45, the flat weight. A single bar labeled "one flat weight". On a weekday afternoon it is too low (a small loan, bar half empty). On the eve of an earnings release it is too high (the bar overflows, amber flash). Line: "A lender with one flat weight lends too little in the afternoon and too much before the dark."
3. 0:45-1:20, the idea. The dial's weight changes by session: open, night, weekend, earnings. Before a low-weight session starts, a short appears on a Phoenix perp (cyan bar under the position), and the position stays whole. Line: "Vigil's weight follows the clock. Before the dark, it hedges instead of selling."
4. 1:20-1:50, the guard. Three small gauges: maintenance, hedge size, new borrowing. The hedge raises the first two and not the third. Line: "The hedge protects the loan. It does not give new borrowing power."
5. 1:50-2:20, what is on mainnet. A list that ticks in: program deployed (bytes equal the local build), 12 USDC lent, TSLAx deposited, 4 USDC borrowed, the short opened by the program on Friday, the short closed on Monday (+0.713688 USDC after a gap of about 10% at the open, 12.5% seven minutes later), one liquidation by the bot (1.2 USDC repaid, 1.64% bonus), 0.001 TSLAx sold to repay through Jupiter in one transaction, the account left with no position and no debt, the lender back with 12.002261 for 12. Show the real transaction signatures shortened. Line: "It ran on Solana mainnet, from Friday to Monday, as a guarded launch: one asset, tiny sizes, every step with a receipt."
6. 2:20-2:45, honest limits, then the name. Three lines on screen: "One wallet played every role." "The liquidation was staged: the weights were lowered for four and a half minutes." "The keeper calculates the hedges; the operator sent them." End card: VIGIL, the repository link, the paper's title. Line: "We say what is proven and what is not, in the repository."

Do not show any figure that is not in this prompt. No claim of safety, yield or users.

## Prompt 2: technical video, 5 minutes (target 4:45)

Make a 4:45 motion design video for engineers who judge a hackathon entry. Use the shared style, with more diagrams and less text. Scenes, with the voice-over line of each:

1. 0:00-0:30, the thesis. The same dial as the pitch, then the architecture as four boxes: program, Phoenix perp, keeper, app. Line: "Vigil is one Solana program, a Phoenix perp as the hedge venue, a keeper that calculates, and an app."
2. 0:30-1:20, three measures of health. Three stacked bars for one position: maintenance, restoring (sizes the hedge), initial (limits borrowing). Show the hedged slice counting in the first two and being capped in the third. Line: "A hedge the program places can restore health, but cannot raise the borrowing limit."
3. 1:20-2:10, the weight table. A table of weights by session and size drawn row by row; highlight the five terms (the move while nothing can be done, exit cost, basis, liquidation bonus, a model-risk margin). Do not write "calibrated on out-of-sample data" anywhere: the calibration and the out-of-sample test use different periods. Line: "The weight comes from five terms: the move while nothing can be done, the cost of the exit, the basis, the liquidation bonus, and a model margin. The margin is policy, not a measurement."
4. 2:10-3:10, sell-to-repay. A transaction timeline: begin_unwind, Jupiter swap, revoke and close-authority reset, floors on shares, USDC and SOL, repay, end_unwind. A red cross appears when any floor fails and the whole timeline rewinds. Line: "Jupiter's answer is untrusted. The guarantee is on chain: the transaction fails unless the owner still holds the shares and received the guaranteed USDC."
5. 3:10-4:00, receipts. Scroll a receipt JSON; highlight signature, program hash, simulation before signing, state before and after. Cut to a block explorer view of the deploy transaction. Line: "Every step of the launch has a receipt with public chain data only. The 24 written by the operator tool hold the signature, the program hash, the simulation before signing, and the state before and after."
6. 4:00-4:45, proven and not proven. Two columns. Proven: deploy bytes equal, lend, deposit, borrow, a hedge opened and released by the program, one liquidation, one sell to repay on a live Jupiter route, the exit, ten transactions signed by a browser wallet in a local build of the app after the exit (two lends and two redeems, a deposit, a borrow into the trading account, a buy and a reduce-only sell on the Phoenix perp, a repay from the wallet, a withdrawal from the trading account), LiteSVM tests, the paper's backtest with its caveat (the difference with the flat weight is not distinguishable at 95%). Not proven: independent users or liquidators, an account going under on its own, a keeper that sends, a whole hedged account exited through the sale, a second user in the app (the browser wallet was the launch wallet and admin) or the deployed site, opening the margin account, repay from the trading account and sell to repay signed from a browser wallet, a button to withdraw collateral (the operator tool did it). Line: "This is what we proved, and what we did not."

Keep the final card on the repository link for 5 seconds.
