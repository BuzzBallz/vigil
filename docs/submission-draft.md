# Submission form: draft text

The text to paste. The fields the form asks for may differ; the sentences do not change. The links are filled in once the repository is public and the videos are uploaded.

**Name**: Vigil

**One sentence**: A Solana lending pool that lends USDC against tokenized stocks, with a collateral weight that follows the market clock and a hedge on the Phoenix perp placed before the dark.

**Description**: Tokenized stocks trade all night, but the stocks they track do not. A lender with one flat weight lends too little on a weekday afternoon and too much before an earnings release. Vigil indexes the weight on the session, the position's size and a confidence level, and the program hedges a position with a short on the stock's perp before a lower-weight period, instead of selling it. The hedge protects the loan and gives no new borrowing power.

**What we proved on mainnet** (4 to 7 December 2026, tiny sizes, receipts for every step): the deploy, a lend, a deposit and a borrow; a short opened by the program on Friday and closed on Monday after TSLA opened about ten percent lower, and twelve and a half percent seven minutes later; one liquidation by the bot; one sell to repay through a live Jupiter route; the exit; and, after the exit, a browser wallet signed ten transactions through the app, run locally against mainnet: two lends and two redeems of 1 USDC, a deposit of 0.005 TSLAx, a borrow of 0.4 USDC into the trading account, a buy and a reduce-only sell of 0.001 TSLA on the Phoenix perp, a repay from the wallet and a withdrawal from the trading account.

**What we did not prove**: one wallet played every role; the liquidation was staged; every hedge was sent by hand and the keeper has never sent a transaction; in the app, the one browser wallet was the launch wallet, which is also the admin, on a local build and not the deployed site; opening the account, repay from the trading account and sell to repay were not signed from a browser wallet, and the app has no button to withdraw collateral.

**Links**: repository (public from the day of submission), `docs/launch-facts.md`, `docs/claims.md`, pitch video, technical video, working paper `paper/vigil-paper.pdf`. Check each from a logged-out browser before submitting.
