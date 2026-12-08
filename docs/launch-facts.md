# The guarded launch on mainnet, 2 to 7 Dec 2026: the facts

One page of what happened on mainnet, with the receipt behind each line. It is the source for
every sentence the README, the videos and the submission say about mainnet: a claim that is not
here, or that says more than a line here, is not backed.

Labels: **[E]** executed and recorded in a receipt or read on chain, **[I]** inferred, **[D]** a
decision. Amounts are USDC unless said otherwise; times are UTC (Paris is UTC+1).

## 1. In four sentences [E]

Vigil's program has been on mainnet since 4 Dec 2026 and has not been upgraded since. From 4 to
7 Dec it ran one real position end to end: 12 USDC lent to the pool, 0.0262 TSLAx posted as
collateral, 4 USDC borrowed into a Phoenix trader account, a short opened by the program on the
TSLA perp on Friday and held over the weekend. On Monday, seven minutes after the cash session opened, the
program priced TSLAx 12.5% under the perp's mark of Friday. The hedge, released at the open, returned 1.279487 to the
pool for 0.565799 of margin, the account was then liquidated once (on weights lowered for the
demonstration), sold 0.001 TSLAx to repay part of its debt in one transaction, repaid the rest from
its cash, and was left with no position and no debt (the margin account itself is still open). The
lender got 12.002261 back for 12, and the launch is now exited: nothing is lent, borrowed or
escrowed.

## 2. What is on chain

| | |
|---|---|
| Cluster | mainnet-beta |
| Program | `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY` |
| Program-data account | `5Um6H6TAfGPHKEDfZEWXp61Wsvt6xLUES2w38TRUzjTz`; upgrade authority: the wallet below (read again 8 Dec, slot 479,029,727) [E] |
| Deploy transaction | `4fAngP3KaAZ1zh8qgKXpsC11eqQJ3197zmxRVyT1qAFukqE9yqZnxPY27H5fxABRHbjGqsmePqrtstScGkZRFa2x` (`deploy-4fAngP3K…`) |
| Deployed | 4 Dec 2026, 13:50 UTC, slot 477,396,866; the program-data account still reports that slot as its last deploy (read 7 Dec, slot 478,627,918) [E] |
| Binary | 713,016 bytes, SHA-256 `82aa7a9d89fbebbd573eaacbfb80e07ab8fa42729a1c3f65b6badc4f9de98e13`, equal to the local build. The receipts written by the operator tool (24 of the 34) record a second hash of the same binary, `fb46a57ed02a9c94be8622469533bd9d87e7b71649ece4b2fd289f12bfb78ae3`, taken with its trailing zero bytes removed and checked against the chain before each simulation; the deploy receipt gives both (`binary.sha256OnChain`, `binary.sha256TrailingZerosRemoved`) [E] |
| Admin, lender, borrower and liquidator | one wallet, `XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM` (section 6 says what that limits) |
| Pool | `BHLVYCjtUQ1JttnLtztv2oX5t9i1HifzfnHSuD5xsxsd`, guarded (allowlist) |
| Pool USDC vault | `CCk57j8qd4Pwx88p6XMLpD4qSDjyGsR7DwyPhC9veWAW` |
| Market calendar | `4MznYgGcjTrLCy1NCwUw9x4wNdeoaUMXneJ4YU4gyeoB` |
| TSLAx listing | `2WRQnEWMoyhq5WoamPEezrVngk6brD8fWC2CyDyWnSXw` |
| Margin account | `9Xu3BZn4i5NJ8iujShpUctrVGNcwS4pteWsKXMpNmGjH` |
| Phoenix trader accounts | trading `DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH`, hedge `8jyybo8g6tpW7d7KYwGCyxWFHuSsPc9rsfjGd3R3kr2f`, both owned by program addresses |
| Collateral | TSLAx, mint `XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB`, hedged on Phoenix's TSLA perp |
| Phoenix's program | `EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih` |
| Lookup table | `Ai4j6EfF5EDHQmHhtVahBqhwho2Y67NZjDnmZYRBmQrt`, created 4 Dec (`lookup-table-8f4MYFFq…`), closed at the exit of 7 Dec |

Caps set by the program for this launch [E, `set-lending-5MvQeQmd…`, `list-asset-2ewuHbxK…`]:
12 USDC lent in all, 5.5 USDC of debt in all and per account, 50% utilisation, 0.03 TSLAx escrowed,
10% of the interest to the reserve. Rate curve: 2% a year at rest, +10% up to 80% utilisation,
+60% above.

## 3. The receipts, in order

34 receipts in `docs/receipts/`, 35 transactions (creating the lookup table took two), not counting
the write transactions that loaded the binary before the deploy, which the deploy receipt does not
list. The folder also holds the keeper's weekend simulation journal, which sent nothing. The name is
the command and the first 16 characters of the signature.

28 of the 34 record the simulation run before signing; the deploy, the two swaps and the three
lookup-table receipts record none. The 24 written by the operator tool also record the state
before and after. Every transaction was signed with the wallet owner's key and started by the
owner: by hand for all but the liquidation, which the bot signed and sent.

### 2 Dec: the two Phoenix trader accounts (the first mainnet check)

| UTC | Receipt | What it shows |
|---|---|---|
| 23:02 | `g0-mainnet-trade-2wfNdnb2…` | a Phoenix trader account registered for an address the program derives; 27,889,040 lamports of rent and fee |
| 23:02 | `g0-mainnet-hedge-2Qk29Yu6…` | the same for the hedge account |

### 4 Dec: deploy, set-up, the position, the hedge

| UTC | Receipt | What it shows |
|---|---|---|
| 13:50 | `deploy-4fAngP3K…` | the binary on chain equals the local build, byte for byte |
| 14:08 | `init-pool-2GZ5Ht31…` | the pool exists, guarded |
| 14:11 | `set-lending-5MvQeQmd…` | the caps and the rate curve above |
| 14:11 | `init-calendar-3Loxero7…` | the market calendar to 31 Dec 2027: 11 closures, 2 early closes |
| 14:12 | `list-asset-2ewuHbxK…` | TSLAx listed against the TSLA perp, capped at 0.03 |
| 14:12 | `set-weights-2R5PiXci…` | risk parameters version 2, hash `9f3b8e79…7549` |
| 14:12 | `allow-5dY8JSwf…` | the wallet on the allowlist |
| 14:19 | `open-account-3383QLea…`, `link-phoenix-EaQoxn6V…` | the margin account, linked to its two trader accounts |
| 14:28 | `swap-3jdFab4U…` | 0.378 SOL sold for 24.794819 USDC (the launch's funds) |
| 14:28 | `swap-2n95UZuR…` | 11 USDC bought 0.02619886 TSLAx: 419.87 a share |
| 14:30 | `lend-3uHprfXE…` | 12 USDC lent to the pool |
| 14:31 | `deposit-473qGb7f…` | 0.02619886 TSLAx in escrow |
| 15:02 | `lookup-table-8f4MYFFq…` | the address lookup table, 37 addresses, 6,949,440 lamports of rent |
| 15:02 | `borrow-5PnpVtnH…` | 4 USDC borrowed, paid into the Phoenix trading account, never to the wallet |
| 15:59 | `trade-SQKbiBDq…` | the wallet, as delegate, buys 2 lots of the TSLA perp on the borrowed margin |
| 15:59 | `set-hedge-floor-29AgZ4Nr…` | the owner asks for at least 50% of the collateral hedged |
| 16:05 | `rebalance-hedge-nrLqsmF5…` | **the program opens the short**: 0.565799 of pool money becomes the hedge's margin, the debt goes from 4 to 4.565799; 318 bytes, 405,415 compute units |
| 16:09 | `trade-5VvdnhS8…` | the 2 lots sold back, reduce-only |

### 7 Dec: the release, one liquidation, the exit

13 transactions from 14:31:46 to 14:43:24, 65,000 lamports of fees in all.

| UTC | Receipt | What it shows |
|---|---|---|
| 14:31 | `set-hedge-floor-3p9RnkWr…` | the floor back to zero |
| 14:32 | `rebalance-hedge-3BsRvoXL…` | **the program closes the short**: 1.279487 comes back to the pool and off the debt (4.568310 to 3.288824); 318 bytes, 420,202 compute units |
| 14:33 | `set-weights-5kAhqnqg…` | the admin lowers TSLAx's weights (version 3, hash `2afc8df9…6890`) so that the account is below maintenance |
| 14:37 | `liquidate-bot-2FxFC69R…` | **the liquidator bot repays 1.2 and seizes 0.00338264 TSLAx**, worth 1.219679 at the program's price of 360.57: a 1.64% bonus. Debt 3.288825 to 2.088826, maintenance margin −0.454869 to +0.379227 |
| 14:38 | `set-weights-2p2YZMTa…` | the weights restored (version 4, hash `f83edbee…0d1c`): the file differs from version 2 by its version number only |
| 14:39 | `unwind-5Eg4CcwN…` | **sell to repay**: 0.001 TSLAx leaves the escrow, is sold through Jupiter and repays 0.359073 of debt in the same transaction; 0.001989 over the guaranteed minimum goes to the owner. 649 bytes, 50 accounts, 277,885 compute units |
| 14:40 | `lookup-table-deactivate-ipDkxS7a…` | the table deactivated |
| 14:40 | `repay-3GiTsh7d…` | the rest of the debt (1.739753 asked, 1.729753 owed) repaid from the Phoenix trading account |
| 14:41 | `withdraw-cash-2roi2DfT…` | 2.269085 of the trading account's cash to the wallet |
| 14:41 | `withdraw-2bK8T2qk…` | 0.02181622 TSLAx back from escrow |
| 14:41 | `redeem-5nHrKYVU…` | **the lender redeems everything**: 12.002261 for 12 |
| 14:43 | `revoke-2zkKf2qV…` | the allowlist entry closed, its rent back |
| 14:43 | `lookup-table-close-55iPjzaJ…` | the table closed, its 6,949,440 lamports back |

## 4. The numbers a sentence may quote [E]

- **The weekend gap.** The hedge was opened on Fri 4 Dec at 16:05 with the TSLA perp marked at
  412.03 (reading of 16:10). Over the weekend the mark stayed between 409 and 415, and it was
  still 410.77 on Mon 7 Dec at 01:45. On Mon 7 Dec at 14:37 the program
  priced TSLAx at 360.57 (the liquidation's price): 12.5% under Friday's mark. The two are not the same
  price: Friday's is the perp's mark, Monday's is the index the program reads. No file here records the
  mark at the open of the cash session.
- **What the hedge did.** 0.565799 of margin on Friday, 1.279487 back on Monday: **+0.713688**.
  Over the same days the collateral (0.02619886 TSLAx) lost about 1.35 of value, so the hedge
  covered about half of the fall, which is what a 50% floor asks for [I: the collateral is valued
  at the liquidation's price, five minutes after the release].
- **The lender.** 12 in, 12.002261 out after 3 days and 11 minutes; 0.000251 of interest (10%)
  went to the reserve, and 0.000253 is what the pool's vault held after the exit (0.000257 at the reading of 8 Dec in
  section 8, after the app sessions).
- **The liquidation.** Repay 1.2 of a cap of 1.243284, seize tokens worth 1.219679: bonus 1.64%.
  One transaction, 288,477 compute units, sent by the bot in `keeper/liquidator/`.
- **Sell to repay.** One transaction of 649 bytes: 0.361062 obtained for 0.001 TSLAx (361.06 a
  share), 0.359073 to the debt, 0.001989 to the owner. The route Jupiter returned was one pool it
  labels `Hadron`.
- **Costs.** 5,000 lamports for each transaction the operator tool sent, no priority fee (the deploy
  paid 10,030 and each of the two Phoenix registrations 10,000; the app sessions' fees are in section 9). The hedge transactions use 405,415
  and 420,202 compute units of Solana's 1,400,000.
- **The owner's result over the launch.** In USDC: 13.794819 before lending, 14.868154 at the end
  (+1.073335: the hedge's 0.713688, the 0.361062 sale, the lender's interest, less the borrower's
  interest and the trades' cost). In TSLAx: 0.02519886 left of 0.02619886, bought at 419.87 and
  worth about 360 on Monday. All in, about −0.85: the fall of TSLA on the half the floor left
  unhedged [I]. Without the hedge it would have been about −1.57 [I].

## 5. The weekend's measurements [E]

`evidence/weekend-20261205/` (its README has the gaps): 50 read-only passes on Phoenix's 12 stock
perps from Fri 4 Dec 16:29 to Mon 7 Dec 05:44, 36 of them in the weekend band.

- No quote was refused in any session. Selling TSLA against the mark cost 2 bps at the median and
  33 at the worst for $1,000, 4 and 35 for $10,000, 9 and 39 for $100,000.
- $100,000 orders filled in full on every pass on 11 of the 12 markets (NVDA: one weekend pass
  unfilled).
- Every weekend pass was priced on Phoenix's internal band, radius 500 bps; the mark moved 225 bps
  (median) and 263 bps (worst) from the last known index.
- **Not measured:** the first hours of the band on Friday night (first weekend pass Sat 04:43),
  and a pass every 30 minutes (the schedule ran 10 times of about 110).

## 6. What these receipts do not show

Say these as they are; each has been checked.

1. **One wallet played every role.** The lender, the borrower, the admin and the liquidator are
   the same wallet. The receipts show the mechanism running on mainnet with real funds, not an
   independent liquidator competing for a position, and not a second user.
2. **The liquidation was staged.** The account was healthy at the market's price; the admin
   lowered the collateral's weights (version 3) for four and a half minutes so that the program
   would allow one liquidation, then restored them (version 4). The receipt shows that the program
   accepts a correct liquidation, caps it and pays the bonus. It does not show an account going
   under on its own.
3. **Every hedge transaction was sent by hand.** `rebalance_hedge` is permissionless and the
   program decides the size, but on mainnet a person sent it both times. The keeper in
   `keeper/src` computes and simulates the same call and has no path to sign or send: it has never
   sent a transaction. The two hedge receipts are one open, on a Friday in the cash session because
   the owner asked for a 50% floor, and one release on the Monday. The hedge the program sizes by
   itself as a close approaches, and its release at the next open, are tested on LiteSVM against
   mainnet's Phoenix binaries (`docs/hedge.md`); they have not run on mainnet.
4. **The sizes are tiny on purpose.** 12 USDC lent, about $11 of collateral, caps enforced by the
   program. Nothing here is evidence about depth at size; section 5 is the read-only evidence for
   that, and it is quotes, not fills.
5. **The launch is over.** It ran from 4 to 7 Dec and was exited. The program is still deployed
   and the pool still exists, but nobody is on the allowlist: a new position needs the admin to
   allow a wallet first.
6. **Sell to repay ran once, on 0.001 TSLAx**, with a live route; the rest of the debt was repaid
   from the trading account's cash. An exit of a whole hedged account through the sale is tested
   on LiteSVM against mainnet's Phoenix binaries (`docs/unwind.md`), not on mainnet.
7. **The bot's profit line is an estimate.** It values the seized tokens at the program's price and
   subtracts a configured sale cost; it sold nothing. Its network fee was priced with SOL at $150,
   set by hand; the swap of 4 Dec got about $65.6 a SOL, so the fee is overstated.

## 7. Found on the day

- **The liquidation cap moves with the price.** `liquidate --repay cap` reads the cap and then
  repays exactly that amount; one second later the cap was 12 atoms lower (1,229,222 against
  1,229,210) and the simulation was refused with error 6117 (`LiquidationAboveCap`). Nothing was
  sent. On the day the repay was fixed at 1.2, under the cap. Since commit `865019f` the tool and
  the bot repay the cap less 50 bps by default (`--cap-margin-bps`, `LIQUIDATOR_CAP_MARGIN_BPS`),
  with a test that moves the price between the probe and the send.
- **The route named in the simulation was not the route executed.** The dry run a few minutes
  before quoted Meteora's DLMM; the quote signed was a `Hadron` pool. The transaction asks only
  for a minimum out, so the venue does not matter to the program, but a sentence must not name
  Meteora. (The message of commit `3720dfd` does; this page is the correction.)

## 8. The state today, for the app [E]

Read on 8 Dec at 09:31 UTC, after the three sessions of section 9 (the pool, the allowlist entry, the
margin account and the trader accounts with the operator tool's `status`; the wallet's balances over
the public RPC):

- pool: no shares, no debt, 0.000257 in the vault (0.000251 of it is the reserve), risk parameters
  **version 4**,
  hash `f83edbee6c19bac57a4ec9c4c258b70bb1bd1b73de8136440ee09caba5230d1c`;
- margin account: still open and linked, no position, no debt; both Phoenix trader accounts empty,
  no perp entry;
- allowlist: empty; lookup table `Ai4j6EfF…`: closed, so any saved configuration that names it
  must drop it;
- wallet: 14.867334 USDC, 0.02519886 TSLAx, 0.014643579 SOL.

A page that reads mainnet shows an empty protocol. To show the launch, show the receipts.

## 9. After the exit: a browser wallet signed in the app [E]

After the exit, the owner ran the app locally against mainnet, without demo data, and signed from a
browser wallet (Phantom), in three sessions: two on the evening of 7 Dec and one on the morning of
8 Dec, on the rebuilt Borrow page. Across the three, the browser wallet signed eighteen transactions.
On 7 Dec: first a lend and a redeem of 1 USDC; then a lend, a deposit of 0.005 TSLAx, a borrow of
0.4 USDC into the trading account, a buy and a reduce-only sell of 0.001 TSLA on the Phoenix perp, a
repay from the wallet, a withdrawal from the trading account and a redeem. On 8 Dec: a lend, a
deposit, a borrow, a buy and a reduce-only sell of the same sizes, a repay from the trading account,
a repay of the rest from the wallet and a redeem. None of these receipts is counted in the 34 of
section 3.

### First session: the Lend panel

Four transactions; their receipts are in `docs/receipts/app-session-20261207/`.

| Time (UTC) | Step | Sent by | Signature |
|---|---|---|---|
| 19:07:55 | allow the wallet | operator tool | `4rxHWyM3…` |
| 19:08:24 | lend 1 USDC | browser wallet, through the app's Lend panel | `3iXiYGfV…` |
| 19:08:40 | revoke the wallet | operator tool | `26y3RD3y…` |
| 19:24:36 | redeem every share, 0.999999 USDC back | browser wallet, through the app's Lend panel | `55TG2Fvk…` |

- **What it shows.** The app builds a transaction the deployed program accepts and simulates it, and
  a browser wallet signs and sends it. The redeem ran with nobody on the allowlist: the program does
  not gate redeeming.
- **What it does not show.** A second user: it is the launch wallet, which is also the admin. The
  borrower panels: none was signed in this session (the second session signed most of them).
- **Cost.** 170,000 lamports of fees (two of 5,000 and two of 80,000: the wallet added a priority
  fee, the app sets none) and one atom of USDC kept by the pool's rounding.
- **Found on the day.** After the lend the panel read the chain before the confirmation and still
  showed 0 shares, so the redeem could not be typed without a reload. Fixed in commit `acc3cac`: the
  panels wait for the confirmation before they read again. The two app receipts were written from
  chain data after the fact: the app writes none.

### Second session: the borrower's pages

From 19:56:28 to 20:00:50, with the app built from `main` at `3606a99`. Twelve transactions, all
accepted; eight were signed in the browser wallet. Their receipts are in
`docs/receipts/app-session-20261207-full-flow/`; the eight app receipts were written from chain
data after the fact.

| Time (UTC) | Step | Sent by | Signature |
|---|---|---|---|
| 19:56:28 | allow the wallet | operator tool | `4LKqwthu…` |
| 19:57:17 | lend 1 USDC | browser wallet, through the app's Lend panel | `5ULSCJ3g…` |
| 19:57:34 | deposit 0.005 TSLAx as collateral | browser wallet, through the app's Borrow page | `29EuNDT9…` |
| 19:58:00 | borrow 0.4 USDC into the trading account | browser wallet, through the app's Borrow page | `2GWyFHmY…` |
| 19:58:39 | Phoenix market order: buy 0.001 TSLA on the perp | browser wallet, through the app's trade ticket, as the trading account's delegate | `2MXVM2KH…` |
| 19:59:07 | Phoenix market order: sell 0.001 TSLA, reduce only (closes the position) | browser wallet, through the app's trade ticket, as the trading account's delegate | `3itd95BG…` |
| 19:59:51 | repay from the wallet: 0.5 typed, the program capped it at the debt and took 0.400001 | browser wallet, through the app's Borrow page | `2fn4h4Wb…` |
| 20:00:11 | withdraw 0.39 USDC from the trading account | browser wallet, through the app's Borrow page | `Pbeytpqx…` |
| 20:00:27 | redeem every share, 1.000000 USDC back | browser wallet, through the app's Lend panel | `4RxJaW96…` |
| 20:00:40 | withdraw the rest of the trading account's cash, 0.009612 | operator tool (`withdraw-cash all`) | `2mqQC4L9…` |
| 20:00:46 | withdraw the 0.005 TSLAx of collateral | operator tool: the app has no button for it | `HkHudy2h…` |
| 20:00:50 | revoke the wallet | operator tool | `5ssDgTPX…` |

- **What it shows.** The deployed program accepts the borrower's transactions as the app builds
  them, signed and sent by a browser wallet: a deposit, a borrow into the Phoenix trading account,
  a repay from the wallet (capped by the program at the debt) and a withdrawal from the trading
  account. The trade ticket places Phoenix market orders that the wallet signs directly as the
  trading account's delegate; those two transactions hold no Vigil instruction. The position the
  buy opened was closed by the reduce-only sell, and every amount came back: nothing lent, borrowed
  or escrowed, no perp position, nobody on the allowlist.
- **What it does not show.** A second user: it is the launch wallet, which is also the admin. The
  deployed site: the app was a local build. Not signed from a browser wallet in either session:
  opening and linking the margin account (it existed already), repay from the trading account, and
  sell to repay (it cannot run since the lookup table was closed at the exit). The app has no button
  to withdraw collateral, so the operator tool withdrew the 0.005 TSLAx and the last 0.009612 of
  trading cash; the allow and the revoke were the operator tool's. (The third session, below, signed
  the repay from the trading account.)
- **Cost.** 1,034,455 lamports of fees: four of 5,000 (operator tool), three of 80,000 (lend,
  deposit, redeem), four of 155,000 and one of 154,455 (borrow, the two orders, repay, withdrawal).
  The app sets no compute budget on the lend, deposit and redeem, and only a compute-unit limit of
  400,000 on the borrower's cash panel and the trade ticket; the unit price (375,000 micro-lamports,
  373,637 on the withdrawal) was added by the wallet, so the priority fee above 5,000 lamports is the
  wallet's. USDC: 0.000389 lost net, 0.000388 of it on the Phoenix round trip (0.4 went into the
  trading account, 0.399612 came out) and one atom of interest on the debt. The allowlist entry's
  rent (1,021,080 lamports) was locked by the allow and came back at the revoke.
- **Found on the day.** The borrower page shows no debt, trading cash, health or perp position, and
  each panel is replaced by a "Reading your account…" line at every refresh.

### Third session: the rebuilt Borrow page

On 8 Dec, from 08:42:37 to 08:49:28 UTC, with the app built from `main` at `b104436`: the Borrow page
is now one desk (an account strip, the Phoenix perp position with its entry, mark and PnL, the
collateral in escrow, one ticket for deposits, cash and orders, and a list of the session's steps).
Eleven transactions, all accepted; eight were signed in the browser wallet. Their receipts are in
`docs/receipts/app-session-20261208/`; the eight app receipts were written from chain data after the
fact.

| Time (UTC) | Step | Sent by | Signature |
|---|---|---|---|
| 08:42:37 | allow the wallet | operator tool | `5DTfn6RJ…` |
| 08:44:33 | lend 1 USDC | browser wallet, through the app's Lend page | `2NsymAuL…` |
| 08:45:10 | deposit 0.005 TSLAx as collateral | browser wallet, through the ticket of the app's Borrow page | `3x9f1KmQ…` |
| 08:45:58 | borrow 0.4 USDC into the trading account | browser wallet, through the ticket of the app's Borrow page | `5z1zswY5…` |
| 08:46:26 | Phoenix market order: buy 0.001 TSLA on the perp | browser wallet, through the ticket, as the trading account's delegate | `eykS2hX9…` |
| 08:47:30 | Phoenix market order: sell 0.001 TSLA, reduce only (closes the position) | browser wallet, through the ticket, as the trading account's delegate | `3GMyJyki…` |
| 08:48:08 | repay from the trading account: all its cash, 0.399572 USDC | browser wallet, through the ticket of the app's Borrow page | `3oun6rLz…` |
| 08:49:12 | repay the rest of the debt from the wallet, 0.00043 USDC | browser wallet, through the ticket of the app's Borrow page | `5PRW9uQe…` |
| 08:49:28 | redeem every share, 1.000000 USDC back | browser wallet, through the app's Lend page | `2tGd4edJ…` |
| 09:21:31 | withdraw the 0.005 TSLAx of collateral | operator tool: the app has no button for it | `4SYK3xgW…` |
| 09:21:34 | revoke the wallet | operator tool | `2GxTMNgs…` |

- **What it shows.** The rebuilt page builds the same transactions and the deployed program accepts
  them. One step is new: the repay from the trading account, which moves USDC from the Phoenix trading
  account straight to the pool, was signed from a browser wallet for the first time. As on 7 Dec, the
  two orders are Phoenix market orders the wallet signs directly as the trading account's delegate,
  with no Vigil instruction. Every amount came back: nothing lent, borrowed or escrowed, no perp
  position, nobody on the allowlist.
- **What it does not show.** A second user: it is the launch wallet, which is also the admin. The
  deployed site: the app was a local build. Not signed from a browser wallet in any of the three
  sessions: opening and linking the margin account (it existed already) and sell to repay (it cannot
  run since the lookup table was closed at the exit). The app still has no button to withdraw
  collateral, so the operator tool withdrew the 0.005 TSLAx; the allow and the revoke were the
  operator tool's. This session has no withdrawal from the trading account: the second one has.
- **Cost.** 1,030,000 lamports of fees: three of 5,000 (operator tool), three of 80,000 (lend,
  deposit, redeem) and five of 155,000 (borrow, the two orders, the two repays), the priority fee
  above 5,000 lamports being the wallet's, as on 7 Dec. USDC: 0.00043 lost net, 0.000428 of it on the
  Phoenix round trip (0.4 went into the trading account, 0.399572 came out) and two atoms of interest
  on the debt. The allowlist entry's rent (1,021,080 lamports) was locked by the allow and came back
  at the revoke.
- **Found on the day.** The amount fields refuse a comma as the decimal separator ("0,005"), and the
  position line shows the entry, the mark, the notional and the PnL but no leverage. Both were fixed
  later that day (commits `e3a42a8`, `52b858d`, `b091be7`): the fields accept a comma, each position
  and the account show their leverage, and the ticket can size an order by leverage from Phoenix's
  on-chain tiers. No transaction has been signed through the app since, so none of it is in a
  receipt.
