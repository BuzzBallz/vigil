# Developer experience journal

What got in the way while building Vigil on Solana and Phoenix, in the order it cost us time, with where it is recorded. Each entry says what we did.

| What happened | What we did | Where |
|---|---|---|
| `rebalance_hedge` with its compute budget is 1,243 bytes as a legacy transaction, 11 over Solana's 1,232-byte packet limit. LiteSVM does not check the limit, so the tests passed and an endpoint refused it. | Sent it as a version 0 transaction through an address lookup table: 318 bytes. The operator tool switches to v0 only above the limit. | `docs/hedge.md` addendum, `docs/operator.md` |
| A lookup table cannot be closed right after it is deactivated: the close was refused at +151 slots, at +512, and accepted at +513. | Wrote the 513 into the Monday runbook. | `scripts/mainnet/MONDAY.md` |
| The public mainnet RPC answers `getBlockTime` for a fresh slot with -32004 (block not available), so every keeper tick that read the time first was lost: 9 of 24 ticks in the first run. | Read `unix_timestamp` from the Clock sysvar instead: one request, the time the program itself sees. | PR 16, `keeper/src/chain.ts` |
| The public RPC answers 403 to browser requests and 429 under bursts. The site's wallet panels failed with `SolanaError #8100002`, which decodes to `statusCode=403`. | The browser calls the app's own `/api/rpc`; the server relays to `RPC_URL`. | `app/app/api/rpc/route.ts` |
| Phoenix refuses an order with `OracleMarkPriceUnavailable` when its oracle or mark is stale for a moment, often for 30 seconds around the open. | Retry after 30 seconds; written into the runbook's table of refusals. | `scripts/mainnet/MONDAY.md` section 4 |
| Phoenix's weekend markets price inside a band around the last index, so a rehearsal on a copy of the live state needs the after-hours bits cleared. | Listed the six interventions of the rehearsal. | `scripts/mainnet/MONDAY.md` section 6 |
| `liquidate --repay cap` read the program's cap and then repaid exactly that; one second later the cap was 12 atoms lower and the simulation failed with 6117. | The tool and the bot now repay the cap less 50 bps by default, with a test that moves the price between the probe and the send. | `launch-facts.md` section 7, commit `865019f` |
| The dry run quoted one Jupiter pool and the transaction signed a different one (`Hadron`). | The program asks only for a minimum out, so the venue does not matter; no sentence names a venue. | `launch-facts.md` section 7 |
| Jupiter's swap instruction ignores trailing bytes, so the terms read from its data can be forged. | Put the guarantees in the transaction itself: self-transfers of the shares and the USDC that fail unless the balances are at least what was read before. | `packages/client/src/sell-to-repay.ts` |
| A transaction message has one writable flag per account, so an account the sale's own instructions write is writable inside the swap too. | Checked writable token accounts over the whole transaction, and refused any swap account of Vigil or Phoenix. | `checkTokenWrites`, `checkSwapAccounts` |
| `fetchSysvarClock` is not exported by the version of `@solana/kit` we use. | Read the Clock account directly and decoded the timestamp at offset 32. | `keeper/src/chain.ts` |
| The wallet could not be tested end to end offline: a live Jupiter route cannot be replayed. | Rehearsed everything else on a snapshot of the live state, with a stand-in swap, and sent the real sale once at 0.001 TSLAx. | `docs/mainnet-state-rehearsal.md` |
