#!/bin/bash
# Read-only journal of the guarded launch's real account through the weekend of 5 to 7 Dec 2026.
# Every 30 minutes until Mon 7 Dec 09:30 UTC it saves what the operator tool reads on mainnet: the
# pool's books, the margin account, the trading and hedge accounts, the health figures, the
# buying-power clock under every session, and the TSLA entry of the market list. Nothing is signed
# or sent and no key file is read: `status`, `clock` and `markets` only read accounts and simulate
# view instructions. The tool's structured logs go to account/journal.log.
set -u

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
END=$(date -j -u -f '%Y-%m-%dT%H:%M:%SZ' '2026-12-07T09:30:00Z' +%s)
INTERVAL="${ACCOUNT_JOURNAL_INTERVAL_S:-1800}"

mkdir -p "$HERE/account"
cd "$ROOT" || exit 1
while [ "$(date -u +%s)" -lt "$END" ]; do
  STAMP=$(date -u +%Y%m%dT%H%M%SZ)
  {
    echo "# read at $STAMP"
    ./target/debug/vigil status
    ./target/debug/vigil clock
    ./target/debug/vigil markets | grep -E '^(=== markets|token|TSLAx)'
  } >"$HERE/account/account_$STAMP.txt" 2>>"$HERE/account/journal.log" || true
  sleep "$INTERVAL"
done
