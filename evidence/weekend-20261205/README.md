# Perp depth, band, funding and oracles over the weekend of 5 to 7 Dec 2026

Labels: **[E]** executed, **[I]** inferred, **[D]** decision.

**Status: run, with gaps [E].** 50 passes from Fri 4 Dec 16:29 UTC to Mon 7 Dec 05:44 UTC: 36 in the weekend band
(Fri 20:00 to Sun 20:00 ET), 12 in the night after the reopen, one in the open session and one after the close.
`analysis.txt` and `analysis.json` are the output of `analyze_weekend.py` on the files of this folder.

**It is not a pass every 30 minutes.** The laptop that ran `weekend_loop.sh` was offline for most of the weekend
(14 passes, 78 attempts that could not reach the endpoint: the `pass_*.error.json` files). The same reads were
moved to GitHub's runners on 4 Dec, and its scheduler started 10 runs where the cron lines ask for about 110. The
Sunday reopen is covered in full by one dispatched run that looped for 5 h 37: 25 passes, every 5 minutes from
00:30 to 01:45 UTC on 7 Dec (19:30 to 20:45 ET), none failed. Friday's start of the band (00:30 to 01:45 UTC on
5 Dec) has no pass: the first weekend pass is at 04:43 UTC. `run.log` is the laptop's log, `run.github.log` the
runners'. `account/` holds 114 readings of the guarded launch's own account over the same days.

**What the passes show [E], TSLA unless said otherwise:**

- **A weekend hedge can be opened and closed.** No quote was refused in any session. A sell costs, against the
  mark, 2 bps at the median and 33 at the worst for $1,000, 4 and 35 for $10,000, 9 and 39 for $100,000; a buy of
  $100,000 costs 9 and 40. The $100,000 orders filled in full on every pass on 11 of the 12 markets; NVDA had one
  weekend pass where one did not fill at all.
- **The band.** Every weekend pass was priced internally, band radius 500 bps. The mark moved 225 bps (median) and
  263 bps (worst) away from the last known index. After the reopen 8% of the passes were still internal.
- **The spread** stayed at 3.9 bps (worst 4.2 over the weekend, 6.6 in the night after).
- **Funding** as Hawkeye returns it (unit not documented) was level through the weekend and about twice as high in
  the night after the reopen (24,288 against 48,597 at the median).
- **The oracles keep writing over the weekend**, about 18 writes a minute for each, but they repeat: at most 13
  distinct spot values in a two-minute window against 67 after the reopen.

The band holds the weekend mark within 5% of Friday's index, and TSLA was about 10% under Friday's mark when
Monday's cash session opened, and 12.5% under seven minutes later (`docs/launch-facts.md`, section 4): the launch account's hedge, a short opened at 412.03, saw a mark between 409 and 415 through the weekend and returned 1.279 USDC for
0.566 USDC of margin when it was released at the open (`docs/receipts/rebalance-hedge-3BsRvoXL…`). A hedge's
result over a weekend is known at the reopen, not from the weekend's mark.

## Why

The night of 1 to 2 Dec (`evidence/night-20261202/`) showed that the perp keeps its depth and a live index
between 20:00 and 04:00 ET. The weekend is different: from Friday 20:00 to Sunday 20:00 ET Phoenix prices its
equity perps internally, inside a band around the last known index. This run measures what a weekend hedge meets:

- **the band**: whether each market is priced internally (`asset_flags` bit 2), the band radius, the last known
  index and its expiry, and how far the mark moves from that index;
- **depth both ways**: order quotes to **sell** (how a short hedge opens) and to **buy** (how it closes) at $1k,
  $10k and $100k on 12 perps, sized from the mark of the moment, and whether they are accepted, rejected (for
  instance outside the execution band) or filled in part;
- **funding**: Hawkeye's current funding rate of each market at each pass;
- **the oracles**: about two minutes of the NVDA, SPY and TSLA entries read every two seconds per pass, to see
  whether the five spot oracles keep writing over the weekend;
- **the transitions**: a pass every 5 minutes from 19:30 to 20:45 ET on Friday (the band starts) and on Sunday
  (the reopen), every 30 minutes otherwise.

The markets are the 11 perps of the 14 calibrated tokens (AAPL, ANT, CRCL, GOOGL, META, MU, NVDA, QQQ, SPCX, SPY,
TSLA), plus TLT for continuity with the night run [D].

## How

`weekend_run.sh` builds `tools/vigil-measure` and runs it. Every Phoenix call is a `simulateTransaction` with
signature verification off, or a `getAccountInfo`, on Solana's public mainnet endpoint. **Nothing is signed or
sent, and no key file is read.** Two public keys are passed:

- the fee payer of the simulations, which never signs and only has to hold SOL: the wallet that paid the
  registration of the two Phoenix trader accounts on 2 Dec;
- the Phoenix trader account the quotes and the funding view are taken for: the trade account registered on 2 Dec.
  A quote does not check the trader's margin.

Both are in `docs/receipts/`. The quotes are built with the Phoenix SDK's own builders (rise-public 930d600), and
the `PerpAssetMap` entries are decoded with `crates/phoenix-cpi`, the decoder the program uses.

Each pass writes `pass_<UTC>.json` and `cadence_<UTC>.jsonl`; progress goes to `run.log`. To analyse:

```
python3 -I analyze_weekend.py > analysis.txt
```

The analysis classifies each pass by session: `EXTENDED-post`, `WEEKEND` (Friday 20:00 to Sunday 20:00 ET),
`NIGHT`, `EXTENDED-pre`. It also writes `analysis.json`.

## Checked before the run [E]

- On Wed 2 Dec at 23:41 UTC (18:41 ET, a weekday post-close session), one pass on the 12 markets took 66 seconds:
  72 quotes, all accepted and filled in full, the highest at 190,579 compute units.
- For the same price, the tool sizes orders in the same number of lots as the night run did (unit test).
- The cost the tool computes matches the slippage Hawkeye reports against the same mark, to within Hawkeye's
  rounding.

## Limits known before the run

- **Quotes simulated, not executed**, as in the night run: no order is placed.
- **Funding is recorded as Hawkeye returns it.** The field is named `current_funding_rate_micro_bps`, but the
  SDK does not document its period, so the analysis reports it raw and only compares sessions [I].
- **The token-to-perp basis is not measured here.** The plan asked for it through the weekend; it needs a token price,
  which this run does not read.
- **One weekend.** It is the first weekend after the hackathon's start, and nothing makes it typical [I].
