# Mainnet Phoenix program dumps

Executable data of the five Phoenix programs as mainnet-beta ran them on **2026-12-03** (`solana program dump`).
Phoenix redeployed Eternal and Flight between the first dump of 2026-12-01 and 2026-12-03: their hashes
and Flight's size changed, and the whole suite was re-run on the new binaries that day (345 tests pass; of
everything the contract fixtures record, only eight compute-unit figures moved). Ember, Hawkeye and Flicker
are the binaries of 2026-12-01. The LiteSVM tests load these files and nothing else for the Phoenix side: they
refuse to run if a file is missing or if its SHA-256 differs from the value below (the same values are
compiled into `tests/src/fixtures.rs`).

| File | Program | Program id | Bytes | SHA-256 |
|---|---|---|---|---|
| `phoenix_eternal.so` | Phoenix "Eternal" (perp exchange) | `EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih` | 3,624,048 | `de072ffb995179fc20629f9eed1537ae43e02521edc0cba3d4c724d2409f4698` |
| `phoenix_ember_program.so` | Ember (USDC to PhUSD wrapper) | `EMBERpYNE6ehWmXymZZS2skiFmCa9V5dp14e1iduM5qy` | 91,480 | `cbf33bb02b0f6b30dcc8083e80ee7e3e9565647236b084074fc754aa6753ded0` |
| `phoenix_hawkeye.so` | Hawkeye (read-only views) | `RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj` | 798,520 | `20ce7b3580d8ead7000778c7f1622c9d1e4df0525e68b39bb34ff6822795dd84` |
| `phoenix_flight.so` | Flight (builder-code proxy) | `F1ightu9cujFYo34k9CabifLrJT8qzfDVM2Q7BqhJn2W` | 270,792 | `4346e812ddcd996c2d924a462099f73e27a61e0416ee181343b4621c47f27b08` |
| `phoenix_flicker.so` | Flicker (TWAP) | `FLickryJ5sBSyBRj7sSzMnsP93jvPxEqNKjvG49q9CEU` | 564,240 | `54dd251a33a678519163264249160ab6f3d7d0ef1b93ec576483aa364e4c4208` |

Last deploy slots read on 2026-12-01 (mainnet RPC), before the redeploys: Eternal 471,017,960;
Hawkeye 466,314,629; Ember 395,020,704; Flight 454,308,634. Flicker's was not recorded, and the slots of
the new Eternal and Flight were not read. Hashes of 2026-12-01, for the record: Eternal
`302004ae6d89b08f905ecda265d3fca77ed43ab30475396c150b3b70b91162f4`, Flight
`67a53143990b2af3f024c370e34b3faaa9f71ce7936d48574dc4a7881020e615` (162,400 bytes).

## Recreate

```bash
scripts/fetch-mainnet-programs.sh            # dumps to a temporary directory, verifies, then installs
scripts/fetch-mainnet-programs.sh --verify   # only re-hashes the files already here
```

The script only reads from an RPC endpoint (`SOLANA_RPC_URL`, default
`https://api.mainnet-beta.solana.com`). If Phoenix has redeployed a program since the dump date, its
hash differs and the script stops without touching the files here: the layouts pinned in
`crates/phoenix-cpi` were checked against these exact binaries, so a new binary means re-running the
whole suite on purpose, then updating this table and `tests/src/fixtures.rs` together.

## What is not here

Only the programs are mainnet artifacts. The exchange state the tests run on (global configuration,
markets, oracle prices, maker liquidity, the fake USDC mint) is created by the Phoenix SDK's LiteSVM
fixture (`phoenix-rise-litesvm-test`, rise-public commit `930d600`), not cloned from mainnet. The rehearsal on
a snapshot of mainnet's real state is separate: `tests/fixtures/mainnet-state/` and
`docs/mainnet-state-rehearsal.md`.
