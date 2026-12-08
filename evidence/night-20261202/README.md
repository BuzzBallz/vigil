# Perp depth and oracles at night, 1 to 2 Dec 2026

Labels: **[E]** executed, **[I]** inferred.

## What was measured

A read-only job (`night_run.sh`) ran every 30 minutes from **Tue 1 Dec 16:40 ET to Wed 2 Dec 05:05 ET** (21:40 to
10:05 UTC) against Solana mainnet through the public RPC endpoint. It signed and sent nothing. It made 26 passes,
and 25 of them returned data [E]. Each pass wrote three files, named by the pass's UTC time:

| File | Content |
|---|---|
| `quotes_<TS>.json` | 30 simulated **sells** on ten Phoenix equity perps (AAPL, CRCL, GOOGL, META, MU, NVDA, QQQ, SPY, TLT, TSLA) at $1k, $10k and $100k. Each one is a `simulateTransaction` (`sigVerify` false, `replaceRecentBlockhash`) of a prebuilt transaction calling Hawkeye's `view_order_quote` against the live book. The file stores the return data: base lots requested and filled, quote amount filled in USDC atoms, fee, and the compute units used. The `slippage_bps` field is measured against a reference price built at 15:55 ET on 1 Dec, and the analysis does not use it. |
| `pam_<TS>.json` | The `PerpAssetMap` entries of NVDA, SPY and TSLA, read with `getAccountInfo` and decoded: mark, five spot oracles, best bid and ask, flags, and the band fields. |
| `cadence_<TS>.jsonl` | Two minutes of the same three entries, read every two seconds (60 rows): the slot of each of the five oracle writes, the mark, bid, ask and flags. |

`analyze_night.py` reads the quotes and cadence files in this folder. It writes `analysis.json` (one record per
pass) and prints the tables saved in `analysis.txt`. It classifies each pass by the exit clock's session:
`EXTENDED-post` 16:00–20:00 ET, `NIGHT` 20:00–04:00 ET, `EXTENDED-pre` 04:00–09:30 ET. The night had 7 post-close
passes, 16 night passes and 2 pre-market passes.

## Results [E]

- **Cost of a $100k sale versus the mark**, median per session, for NVDA / SPY / TSLA, in bps:
  - after the close: 20 / 14 / 21;
  - early night: 14 / 13 / 14;
  - late night: 13 / 13 / 15;
  - pre-market: 14 / 14 / 15.

  The worst night pass cost 25 bps (NVDA).
- **Extra cost of $100k over $1k**, median per session: 12 to 18 bps on nine of the ten markets and 52 to 54 bps
  on CRCL, the same after the close, in the night and before the open. Every $100k quote filled in full.
- **Oracles**: each of the five spot oracles kept writing about 18 times a minute all night. The lowest rate over
  two minutes was 17.2. The third-freshest write, which the index needs, was never more than 22 slots old. The
  index moved through the night: over the 16 night passes NVDA ranged from $152.93 to $156.39. `asset_flags`
  stayed 1 on all three markets.
- The highest compute cost of a $100k quote was 203,098 units.

The perp therefore had depth and a live index between 20:00 and 04:00 ET on this night [E]. That this holds on
other nights is not shown here [I].

## Limits

- **One quiet weekday night.** The weekend, when Phoenix's after-hours band applies, is not covered here. It was
  measured later, from Fri 4 Dec to Mon 7 Dec, with gaps: `evidence/weekend-20261205/`.
- **Sells only**: the side a short hedge opens with. Buying back to close was not quoted.
- **$100k at most.**
- **Quotes simulated, not executed.** No order was placed, so there is no queue, no latency and no fill risk. A
  real order could meet a different book.
- Mark and oracle data cover **three markets** (NVDA, SPY, TSLA); price impact covers all ten.

## Gaps and changes

- The pass of 09:11 UTC (04:11 ET) failed, because name resolution failed on the measuring computer. It has no
  quotes and no snapshot. Its cadence file is kept and holds 60 error rows.
- Next to each decoded entry, the job also stored Phoenix's HTTP API view of the same market (`api_market`,
  `api_mark_price`). Those fields are removed from the `pam_*.json` files here, so that only data read from the
  chain is published. The decoded fields are as the job wrote them.
- `night_run.sh` is the job as it ran, with the paths of the working tree it ran in. The helpers it calls are not
  in this folder: `run_sims.py` with its prebuilt transactions, `pam_decode.py` and `cadence.py`. The token-exit
  step it ran on every fourth pass (Jupiter quotes) is not covered by this folder either.
- `analyze_night.py` differs from the version that first produced these tables in two lines of the "book and
  oracles" block:
  - `|mark − index|` used to be the absolute value of the signed median and of the signed maximum; it is now the
    median and the maximum of the absolute values.
  - The worst oracle write rate used to be the maximum; it is now the minimum.

  `analysis.json` is unchanged byte for byte. In `analysis.txt` six rows change, and no cost does.

## Reproduce

```
python3 -I analyze_night.py > analysis.txt
```

Python 3, standard library only. The command rewrites `analysis.json` and `analysis.txt` from the files in this
folder.
