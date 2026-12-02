# Perp depth, band, funding and oracles over the weekend of 5 to 7 Dec 2026 (plan items R02, R03)

Labels: **[E]** executed, **[I]** inferred, **[D]** decision.

**Status: not run yet.** The run is scheduled from Fri 4 Dec 20:30 UTC to Mon 7 Dec 09:30 UTC (15:30 ET Friday to
04:30 ET Monday). This folder holds the job and its analysis; the outputs will be added after the run.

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

- the fee payer of the simulations, which never signs and only has to hold SOL: the wallet that paid gate G0's
  registrations;
- the Phoenix trader account the quotes and the funding view are taken for: gate G0's trade account. A quote does
  not check the trader's margin.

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
- **The token-to-perp basis is not measured here.** R02 asks for it through the weekend; it needs a token price,
  which this run does not read.
- **One weekend.** It is the first weekend after the hackathon's start, and nothing makes it typical [I].
