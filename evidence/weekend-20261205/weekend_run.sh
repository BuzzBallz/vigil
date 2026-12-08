#!/bin/bash
# Read-only weekend measurement of perp depth, band, funding and oracles. Nothing is signed or sent, and no
# key file is read:
# every Phoenix call is a simulateTransaction with sigVerify off, or a getAccountInfo, on the public endpoint.
#
# Waits until Fri 4 Dec 20:30 UTC (15:30 ET, half an hour before the close), then runs a pass every 30 minutes
# until Mon 7 Dec 09:30 UTC (04:30 ET), and every 5 minutes around the two transitions: Fri 19:30-20:45 ET (the
# band starts) and Sun 19:30-20:45 ET (the reopen). Outputs and run.log land in this folder. caffeinate keeps the
# Mac awake while it runs (it also keeps it awake while waiting for the start).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
export PATH="$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

# Fee payer of the simulations: it never signs, it only has to exist and hold SOL. This is the wallet that paid
# registration of the two Phoenix trader accounts on 2 Dec (docs/receipts/).
PAYER="XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM"
# Phoenix trader account the quotes and the funding view are taken for: the trade account registered on 2 Dec
# (docs/receipts/).
# A quote does not check the trader's margin.
TRADER="DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH"

cd "$ROOT"
cargo build --release -p vigil-measure
exec caffeinate -i ./target/release/vigil-measure run \
  --out "$HERE" --payer "$PAYER" --trader "$TRADER" \
  --start 2026-12-04T20:30:00Z --until 2026-12-07T09:30:00Z --interval 1800 \
  --dense 2026-12-05T00:30:00Z/2026-12-05T01:45:00Z \
  --dense 2026-12-07T00:30:00Z/2026-12-07T01:45:00Z \
  --dense-interval 300 \
  2>> "$HERE/run.log"
