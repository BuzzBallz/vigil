#!/bin/bash
# Read-only night measurement of perp depth and oracles. Nothing is signed or sent.
# Every 30 minutes until about 10:10 UTC on 2026-12-02:
#   1. Phoenix perp SELL quotes ($1k / $10k / $100k, 10 equity markets) by simulateTransaction of prebuilt
#      Hawkeye view_order_quote transactions (sigVerify=false, replaceRecentBlockhash).
#   2. A decode of the PerpAssetMap entries for NVDA, SPY, TSLA (mark, index, flags), compared with the API.
#   3. Two minutes of index update cadence.
#   4. Every fourth pass: token exits on Jupiter (AMM and RFQ quotes), with the b_exit.py script of our first
#      read-only measurements of 1 Dec 2026 (kept outside this repository).
# Restarted at about 00:15 UTC on 2 Dec from the project folder (the session moved); the first five passes
# (21:40 to 23:40 UTC) ran from the previous location and their outputs were copied here.
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT="$ROOT/research/wave2/night-20261202"
PC="$ROOT/research/wave2/phoenix-control"
OP="$ROOT/research/wave2/onchain-prices"
BX="$ROOT/research/wave1/scripts/collateral"
END=$(date -u -j -f "%Y-%m-%d %H:%M:%S" "2026-12-02 10:10:00" +%s)
LOG="$OUT/log.txt"
i=0
while [ "$(date -u +%s)" -lt "$END" ]; do
  TS=$(date -u +%Y%m%dT%H%M%SZ)
  echo "[$TS] pass $i" >> "$LOG"
  (cd "$PC" && python3 run_sims.py sim_txs_post.json "$OUT/quotes_$TS.json" quote_ >> "$LOG" 2>&1) \
    || echo "[$TS] quotes failed" >> "$LOG"
  (cd "$OP" && python3 pam_decode.py snapshot NVDA SPY TSLA > "$OUT/pam_$TS.txt" 2>&1) \
    || echo "[$TS] pam snapshot failed" >> "$LOG"
  (cd "$OP" && python3 cadence.py 120 2 "$OUT/cadence_$TS.jsonl" >> "$LOG" 2>&1) \
    || echo "[$TS] cadence failed" >> "$LOG"
  if [ $((i % 4)) -eq 0 ]; then
    (cd "$BX" && python3 b_exit.py >> "$LOG" 2>&1) || echo "[$TS] token exits failed" >> "$LOG"
  fi
  i=$((i + 1))
  sleep 1500
done
echo "night run finished after $i passes; outputs in $OUT"
