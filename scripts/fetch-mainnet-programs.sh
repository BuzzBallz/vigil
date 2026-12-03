#!/usr/bin/env bash
# Recreate tests/fixtures/phoenix-mainnet/*.so from mainnet-beta and verify their SHA-256.
#
# Read-only: `solana program dump` issues getAccountInfo calls and nothing else. No keypair is
# needed or read, no transaction is built.
#
# Usage:
#   scripts/fetch-mainnet-programs.sh            dump to a temp dir, verify, install into fixtures
#   scripts/fetch-mainnet-programs.sh --verify   verify the files already in fixtures (offline)
#   scripts/fetch-mainnet-programs.sh --out DIR  dump and verify into DIR, leave fixtures alone
#
# Environment:
#   SOLANA_RPC_URL   RPC endpoint (default https://api.mainnet-beta.solana.com)
#
# Exit codes: 0 all five files present with the pinned hashes; 1 a dump failed or a hash differs;
# 2 bad usage or a missing tool.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FIXTURES="$ROOT/tests/fixtures/phoenix-mainnet"
RPC_URL="${SOLANA_RPC_URL:-https://api.mainnet-beta.solana.com}"

# file | program id | sha256 (dump of 2026-12-03: Eternal and Flight were redeployed after the dump of
# 2026-12-01, the other three are unchanged since). Keep in sync with
# tests/fixtures/phoenix-mainnet/MANIFEST.md and tests/src/fixtures.rs.
PROGRAMS=(
  "phoenix_eternal.so|EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih|de072ffb995179fc20629f9eed1537ae43e02521edc0cba3d4c724d2409f4698"
  "phoenix_ember_program.so|EMBERpYNE6ehWmXymZZS2skiFmCa9V5dp14e1iduM5qy|cbf33bb02b0f6b30dcc8083e80ee7e3e9565647236b084074fc754aa6753ded0"
  "phoenix_hawkeye.so|RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj|20ce7b3580d8ead7000778c7f1622c9d1e4df0525e68b39bb34ff6822795dd84"
  "phoenix_flight.so|F1ightu9cujFYo34k9CabifLrJT8qzfDVM2Q7BqhJn2W|4346e812ddcd996c2d924a462099f73e27a61e0416ee181343b4621c47f27b08"
  "phoenix_flicker.so|FLickryJ5sBSyBRj7sSzMnsP93jvPxEqNKjvG49q9CEU|54dd251a33a678519163264249160ab6f3d7d0ef1b93ec576483aa364e4c4208"
)

log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >&2; }

sha256_of() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    log "ERROR neither shasum nor sha256sum is available"
    exit 2
  fi
}

# verify_dir DIR: 0 when every file is present with its pinned hash.
verify_dir() {
  local dir="$1" failed=0 entry file program expected actual
  for entry in "${PROGRAMS[@]}"; do
    IFS='|' read -r file program expected <<<"$entry"
    if [[ ! -f "$dir/$file" ]]; then
      log "ERROR missing $dir/$file (program $program)"
      failed=1
      continue
    fi
    actual="$(sha256_of "$dir/$file")"
    if [[ "$actual" != "$expected" ]]; then
      log "ERROR hash mismatch for $file (program $program)"
      log "      expected $expected"
      log "      actual   $actual"
      failed=1
    else
      log "OK    $file $actual"
    fi
  done
  return "$failed"
}

dump_into() {
  local dir="$1" entry file program expected
  command -v solana >/dev/null 2>&1 || { log "ERROR the solana CLI is not on PATH"; exit 2; }
  mkdir -p "$dir"
  for entry in "${PROGRAMS[@]}"; do
    IFS='|' read -r file program expected <<<"$entry"
    log "DUMP  $program -> $dir/$file"
    solana program dump --url "$RPC_URL" "$program" "$dir/$file" >&2
  done
}

MODE="install"
OUT_DIR=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --verify) MODE="verify"; shift ;;
    --out)
      [[ $# -ge 2 ]] || { log "ERROR --out needs a directory"; exit 2; }
      MODE="out"; OUT_DIR="$2"; shift 2 ;;
    -h|--help) sed -n '2,16p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) log "ERROR unknown argument: $1"; exit 2 ;;
  esac
done

case "$MODE" in
  verify)
    if verify_dir "$FIXTURES"; then
      log "DONE  fixtures match the pinned hashes"
    else
      log "FAIL  fixtures do not match; run this script without --verify to re-dump"
      exit 1
    fi
    ;;
  out)
    dump_into "$OUT_DIR"
    if verify_dir "$OUT_DIR"; then
      log "DONE  $OUT_DIR matches the pinned hashes"
    else
      log "FAIL  a mainnet program differs from the 2026-12-03 dump (redeployed?) or a dump failed"
      exit 1
    fi
    ;;
  install)
    TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/vigil-phoenix-dump.XXXXXX")"
    trap 'rm -rf "$TMP_DIR"' EXIT
    dump_into "$TMP_DIR"
    if ! verify_dir "$TMP_DIR"; then
      log "FAIL  a mainnet program differs from the 2026-12-03 dump (redeployed?) or a dump failed"
      log "      fixtures left untouched; see tests/fixtures/phoenix-mainnet/MANIFEST.md"
      exit 1
    fi
    mkdir -p "$FIXTURES"
    for entry in "${PROGRAMS[@]}"; do
      IFS='|' read -r file _ _ <<<"$entry"
      cp "$TMP_DIR/$file" "$FIXTURES/$file"
    done
    log "DONE  installed five verified dumps into $FIXTURES"
    ;;
esac
