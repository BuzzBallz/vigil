# Submission form: draft text

The text to paste. The fields the form asks for may differ; the sentences do not change. The links are filled in once the repository is public and the videos are uploaded.

**Name**: Vigil

**One sentence**: A Solana lending pool that lends USDC against tokenized stocks, with a collateral weight that follows the market clock and a hedge on the Phoenix perp placed before the dark.

**Description**: Tokenized stocks trade all night, but the stocks they track do not. A lender with one flat weight lends too little on a weekday afternoon and too much before an earnings release. Vigil indexes the weight on the session, the position's size and a confidence level, and the program hedges a position with a short on the stock's perp before a lower-weight period, instead of selling it. The hedge protects the loan and gives no new borrowing power.

**What we proved on mainnet** (4 to 7 December 2026, tiny sizes, receipts for every step): the deploy, a lend, a deposit and a borrow; a short opened by the program on Friday and closed on Monday after TSLA opened about ten percent lower, and twelve and a half percent seven minutes later; one liquidation by the bot; one sell to repay through a live Jupiter route; and the exit.

**What we did not prove**: one wallet played every role; the liquidation was staged; every hedge was sent by hand and the keeper has never sent a transaction; in the app, a browser wallet signed a lend and a redeem of 1 USDC after the exit, and the borrower panels were not signed from a browser wallet.

**Links**: repository (public from the day of submission), `docs/launch-facts.md`, `docs/claims.md`, pitch video, technical video, working paper `paper/vigil-paper.pdf`. Check each from a logged-out browser before submitting.
