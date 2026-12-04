#!/bin/bash
# Best-effort version of weekend_run.sh, for a machine that cannot stay online all weekend.
#
# weekend_run.sh starts one long process that stops at the first failed pass, so a lost connection
# or a closed lid ends the whole run. This loop starts one pass and one oracle-cadence window at a
# time, every 30 minutes (every 5 minutes around the band's start and the Sunday reopen), from
# Fri 4 Dec 20:30 UTC to Mon 7 Dec 09:30 UTC. A pass that fails is logged and the loop goes on, so
# the run resumes by itself when the machine is awake and online again. It does not keep the Mac
# awake. Coverage is therefore whatever the machine's uptime allows: run.log says which passes
# failed, and the gaps between pass files are the hours it was offline.
#
# Read-only, as weekend_run.sh: simulations and account reads on the public endpoint, no key.
set -u

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
PAYER="XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM"
TRADER="DFN4Cyo25is9bhnZLtpMmqksUgVzexsab3hdemd4KwjH"

utc() { date -j -u -f '%Y-%m-%dT%H:%M:%SZ' "$1" +%s; }
START=$(utc 2026-12-04T20:30:00Z)
END=$(utc 2026-12-07T09:30:00Z)
DENSE_1_FROM=$(utc 2026-12-05T00:30:00Z)
DENSE_1_TO=$(utc 2026-12-05T01:45:00Z)
DENSE_2_FROM=$(utc 2026-12-07T00:30:00Z)
DENSE_2_TO=$(utc 2026-12-07T01:45:00Z)

note() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) $1" >>"$HERE/run.log"; }

cd "$ROOT" || exit 1
note "INFO  [loop] started; passes from 2026-12-04T20:30:00Z to 2026-12-07T09:30:00Z"
due=$START
while :; do
  now=$(date -u +%s)
  [ "$now" -ge "$END" ] && break
  if [ "$now" -ge "$due" ]; then
    ./target/release/vigil-measure pass --out "$HERE" --payer "$PAYER" --trader "$TRADER" 2>>"$HERE/run.log" ||
      note "WARN  [loop] pass failed (offline or throttled): the loop goes on"
    ./target/release/vigil-measure cadence --out "$HERE" 2>>"$HERE/run.log" ||
      note "WARN  [loop] cadence window failed (offline or throttled): the loop goes on"
    interval=1800
    if { [ "$now" -ge "$DENSE_1_FROM" ] && [ "$now" -lt "$DENSE_1_TO" ]; } ||
      { [ "$now" -ge "$DENSE_2_FROM" ] && [ "$now" -lt "$DENSE_2_TO" ]; }; then
      interval=300
    fi
    due=$((now + interval))
  fi
  # Short sleeps against the wall clock: after the machine wakes, the next pass is at most a
  # minute away instead of waiting out a timer that stopped while it slept.
  sleep 60
done
note "INFO  [loop] ended"
