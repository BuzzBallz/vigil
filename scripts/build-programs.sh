#!/usr/bin/env bash
# Build the two SBF programs the Rust suite loads: the Vigil program
# (target/deploy/vigil.so) and the test-only CPI forwarder of tests/unwind.rs
# (target/deploy/vigil_cpi_forwarder.so, never deployed).
#
# Usage: scripts/build-programs.sh
#
# Needs `cargo build-sbf` on PATH (the Solana CLI's; see CLAUDE.md for the
# PATH line). Exit codes: 0 both built; 1 a build failed; 2 cargo build-sbf missing.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if ! command -v cargo-build-sbf >/dev/null 2>&1; then
  echo "cargo-build-sbf not found on PATH" >&2
  exit 2
fi
for manifest in programs/vigil/Cargo.toml tests/cpi-forwarder/Cargo.toml; do
  echo "building $manifest"
  cargo build-sbf --manifest-path "$ROOT/$manifest" || exit 1
done
ls -l "$ROOT/target/deploy/vigil.so" "$ROOT/target/deploy/vigil_cpi_forwarder.so"
