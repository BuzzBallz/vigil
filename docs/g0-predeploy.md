# Pre-deploy changes after the first local check: receipt

G0 was the project's first check: that a program-derived address can own and fund a Phoenix trader
account. Its local half is `docs/g0-local.md`.

Run finished 2026-12-02 09:13 CET (08:13 UTC). Builds on `docs/g0-local.md` (the dated receipt of the
check, unchanged). Implements the decisions we took on 2 Dec after that run that were not built yet. Nothing was
deployed, signed or sent to any cluster.

**Since then [E].** A later binary (713,016 bytes) was deployed on mainnet on 4 Dec 2026 with the
launch wallet as upgrade authority (`deploy-4fAngP3K…`), and that wallet created the pool there the
same day (`init-pool-2GZ5Ht31…`), through the upgrade-authority check of item 1. Source:
`docs/launch-facts.md`, sections 2 and 3.

Labels: **[E]** executed in this run, **[I]** inferred.

## What changed

1. **`init_pool` is reserved to the program's upgrade authority.** The handler reads the program
   account (`address = vigil::ID`, must belong to the upgradeable loader and name the ProgramData
   passed) and the ProgramData (loader-owned, `ProgramData` state, upgrade authority
   `Some(signer)`). Two new errors: 6024 `NotUpgradeAuthority`, 6025 `ProgramDataMismatch`. It is
   Anchor's `Program<Vigil>` + `Account<ProgramData>` pattern done by hand: that pattern was built
   first and linked bincode into the binary, +53,824 bytes at opt-level 3 (471,904 against 418,080),
   0.37 SOL of deploy rent [E]. The check is a pure function with unit tests
   (`check_upgrade_authority`).
2. **`move_from_hedge(amount)`**: `TransferCollateral` hedge → trade signed by the hedge PDA,
   admin-only. Event `MovedFromHedge`. The scenario now ends with the hedge account and the trading
   account both at 0 and the pool reconciled to the atom.
3. **GTI and ATB through remaining accounts** in `fund_trade`, `move_to_hedge`, `move_from_hedge`,
   `hedge_order`, `defund` (`link_phoenix` and `revoke_delegate` call `DelegateTrader`, which takes
   neither). Order: GTI header, GTI arenas, ATB header, ATB arenas. Vigil checks the first account is
   the pinned GTI header, the ATB list starts at the pinned ATB header, every account is owned by
   Phoenix and writable (errors 6026 to 6029), and passes the lists through in order; Phoenix checks
   the arenas. The fixed `global_trader_index` / `active_trader_buffer` accounts left the account
   structs. `crates/phoenix-cpi` was not changed: it already took lists.
4. **Profile `opt-level = "z"`** (see the table). `overflow-checks = true` kept.
5. **IDL without the CLI**: `docs/contracts/vigil.idl.json`, built by `tests/idl.rs` through
   `anchor-lang-idl`'s `IdlBuilder` (the library the CLI calls), which runs
   `cargo test __anchor_private_print_idl --features idl-build` on the program. The test fails when
   the committed file is stale and checks the IDL against the code.
6. **`docs/contracts/program-interface.md`**: the interface for the TypeScript client.

Harness: LiteSVM's `add_program` already loads under the upgradeable loader with a ProgramData
account; `World::set_vigil_upgrade_authority` writes the authority into it (as
`solana program set-upgrade-authority` would) and reads it back with Anchor's own `ProgramData`
decoder. `World::add_empty_overflow_arenas(n)` forges `n` empty overflow arenas after each header
(superblock `num_arenas` raised, arena PDAs `[name, i u16 LE]` owned by Phoenix holding a 32-byte arena
header), checks that the SDK decoders accept the forged lists and refuse the header alone, and makes
every client builder pass them.

## Rebuild and rerun

```bash
export PATH="$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
cd "$(git rev-parse --show-toplevel)"

cargo fmt --all -- --check
cargo build-sbf --manifest-path programs/vigil/Cargo.toml          # -> target/deploy/vigil.so
cargo test --workspace -- --nocapture                              # "G0 |", "PREDEPLOY |", "IDL |" lines
cargo clippy --workspace --all-targets

VIGIL_UPDATE_IDL=1 cargo test -p vigil-tests --test idl            # rewrite docs/contracts/vigil.idl.json
```

`tests/idl.rs` runs a nested cargo build in `target/idl-build` (about 10 s the first time). It removes
`RUSTUP_TOOLCHAIN` from its environment first: rustup's proxy sets it, and anchor-lang-idl 0.1.4 then
tries `rustup toolchain install` and passes a malformed `+{toolchain}` argument to cargo [E: the
first attempt failed on it].

### Summary lines of the final run [E]

| Command | Summary line | Exit |
|---|---|---|
| `cargo fmt --all -- --check` | no output | 0 |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | `Compiling phoenix-cpi v0.1.0`, `Compiling vigil v0.1.0`, `Finished release profile [optimized] target(s) in 1.22s` | 0 |
| `cargo test --workspace -- --nocapture`: `phoenix-cpi` `pin_against_sdk.rs` | `test result: ok. 14 passed; 0 failed; 0 ignored` | 0 |
| same: `vigil` unit tests | `test result: ok. 17 passed; 0 failed; 0 ignored` | 0 |
| same: `fixture_guard.rs` | `test result: ok. 5 passed; 0 failed; 0 ignored` | 0 |
| same: `g0_local.rs` | `test result: ok. 5 passed; 0 failed; 0 ignored` | 0 |
| same: `idl.rs` | `test result: ok. 1 passed; 0 failed; 0 ignored` | 0 |
| same: `pda_vectors.rs` | `test result: ok. 3 passed; 0 failed; 0 ignored` | 0 |
| same: `predeploy.rs` | `test result: ok. 6 passed; 0 failed; 0 ignored` | 0 |
| same: `probes.rs` | `test result: ok. 2 passed; 0 failed; 0 ignored` | 0 |
| `cargo clippy --workspace --all-targets` | 0 warnings (after touching every source file) | 0 |
| `pnpm run test` (root, TypeScript untouched) | `Test Files 14 passed (14)`, `Tests 457 passed (457)` | 0 |

Total Rust: 53 passed, 0 failed, 0 ignored. `target/deploy/vigil.so`: **324,984 bytes**, SHA-256
`b08736934e3d418229e0b179318759a816615b4e8494d723efc90a1e11b57b2e`, identical to the "z" variant
built separately below. `target/deploy/vigil-keypair.json` was kept; its public key is still
`BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`.

Checks that the new tests can fail [E]:
- the upgrade-authority check turned into a no-op (`.ok()` instead of `?`) and rebuilt:
  `init_pool_is_reserved_to_the_upgrade_authority` fails; restored, rebuilt, passes (same size);
- `docs/contracts/vigil.idl.json` with one error name altered: `idl.rs` fails with "is stale";
  restored, passes;
- every arena test carries a negative control on the same state: with arenas registered, the
  headers alone are refused by Phoenix (`InvalidAccountData`), as are arenas out of order and a
  missing arena.

## What the tests establish [E]

- `init_pool`: refused for everyone while the program has no upgrade authority (6024); refused for
  the owner and an outsider when the admin is the authority (6024); refused with a forged
  loader-owned ProgramData, a forged system-owned one, another program's genuine ProgramData, and a
  forged one signed by the real authority (6025); refused with Phoenix in the program slot (6025);
  accepted for the authority. After the authority is handed over, the former one is refused and the
  new one accepted on a second mint. A second `init_pool` on the same mint fails for the authority
  as well.
- `move_from_hedge`: refused before the link (6004), for the owner or an outsider in the admin slot
  (6002), for zero (6000), for more than the hedge holds and on an empty hedge (Phoenix 20484), with
  the two trader accounts swapped (6004); the owner's own `TransferCollateral` out of the hedge
  account is refused by Phoenix (`IncorrectAuthority`). Positive: everything moves back, no fee, then
  the whole funding leaves through `defund` and the pool is back at its start.
- A `TransferCollateral` does not start Phoenix's deposit cooldown: the destination's
  `last_deposit_slot` is unchanged, and `move_from_hedge` works in the same slot as `move_to_hedge`.
- Trader index lists: on each of the five instructions, eight malformed lists are refused with the
  expected Vigil error and a Phoenix-owned non-arena account in the GTI list is refused by Phoenix;
  then the same five succeed. With 1 and 2 forged overflow arenas per list, all five succeed.

Scenario reconciliation at the end of step g, USDC atoms (`g0_scenario`):

```
pool at start                         10,000,000,000
pool at end                            9,983,950,000
left in the hedge trader account                   0
left in the trade trader account                   0
cost of the wallet's round trip           10,700,000
cost of the hedge round trip               5,350,000
Phoenix withdrawal fee                             0   (fixture)
sum of the five lines below "start"   10,000,000,000
```

## Size, rent and compute units

Each variant was built from the same sources with its own `CARGO_TARGET_DIR` and `--sbf-out-dir` in a
scratch directory; the committed profile was not touched while measuring. Command pattern:

```bash
CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_TARGET_DIR=<scratch>/target-z \
  cargo build-sbf --manifest-path programs/vigil/Cargo.toml --sbf-out-dir <scratch>/out-z
VIGIL_SO=<scratch>/out-z/vigil.so cargo test -p vigil-tests --test g0_local -- --nocapture
```

Rent is (bytes + 173) × 6,960 lamports [I: the formula, not queried].

| Variant | Bytes | Rent (SOL) | Result |
|---|---|---|---|
| First local run, opt-level 3 (before this task) | 395,456 | 2.754 | reference |
| Anchor `Program`/`ProgramData` pattern, opt-level 3 | 471,904 | 3.286 | replaced by the manual check |
| opt-level 3 | 418,080 | 2.911 | |
| opt-level "s" | 352,368 | 2.454 | |
| **opt-level "z" (committed)** | **324,984** | **2.263** | |
| opt-level 3, `no-log-ix-name` | 416,864 | 2.903 | −1,216 B; not adopted |
| opt-level "z", `no-log-ix-name` | 324,264 | 2.258 | −720 B; not adopted |
| opt-level 3, `crate-type = ["cdylib"]`, `lto = "fat"` | n/a | | link fails (below) |
| opt-level "z", `crate-type = ["cdylib"]`, `lto = "fat"` | n/a | | link fails |
| opt-level 3, `crate-type = ["cdylib"]`, `lto = "thin"` | 473,496 | 3.297 | larger |
| opt-level 3, `crate-type = ["cdylib"]`, no LTO | 420,816 | 2.930 | larger |
| opt-level 3, `crate-type = ["cdylib", "rlib"]` | 418,080 | 2.911 | same binary; same LTO warning |
| `cargo build-sbf --lto` (3 or "z") | n/a | | `error: lto can only be run for executables, cdylibs and static library outputs` (in `solana-zk-sdk`) |
| anchor-spl without `token_2022` | n/a | | does not compile: Anchor's `init` + `token::` codegen references `anchor_spl::token_2022` and `token_interface` |

Fat LTO with `cdylib` alone fails at link time on platform-tools v1.57:
`rust-lld: error: …libspl_token_confidential_transfer_proof_extraction-….rlib(…cgu.0.rcgu.o) is
incompatible with …vigil.vigil.…-cgu.0.rcgu.o`. Not pursued further.

Compute units of every Vigil instruction in `g0_scenario` (whole Vigil invocation, CPIs included):

| Instruction (scenario step) | opt-level 3 | "s" | "z" | z − 3 |
|---|---|---|---|---|
| `init_pool` | 32,239 | 39,312 | 45,900 | +13,661 |
| `open_margin_account` | 30,164 | 35,609 | 40,526 | +10,362 |
| `link_phoenix` (b) | 24,889 | 28,505 | 31,835 | +6,946 |
| `fund_trade` (c) | 48,629 | 54,642 | 62,726 | +14,097 |
| `move_to_hedge` (e) | 43,744 | 46,757 | 50,619 | +6,875 |
| `hedge_order`, open short (e) | 66,826 | 70,345 | 74,813 | +7,987 |
| `revoke_delegate` (f) | 17,532 | 20,174 | 22,770 | +5,238 |
| `hedge_order`, reduce-only close (g) | 69,687 | 73,208 | 77,674 | +7,987 |
| `move_from_hedge` (g) | 36,510 | 39,523 | 43,425 | +6,915 |
| `defund` (g) | 71,247 | 77,506 | 86,470 | +15,223 |

`no-log-ix-name` saves 103 to 116 CU per instruction at either level. Thin LTO saves 715 to 1,948 CU
at opt-level 3 for +55,416 bytes.

Same flow in `tests/predeploy.rs`, headers only against 1 and 2 overflow arenas per list, "z":

| Instruction | headers only | 1 arena per list | 2 arenas per list |
|---|---|---|---|
| `fund_trade` | 62,726 | 65,058 | 67,423 |
| `move_to_hedge` | 43,406 | 46,321 | 49,239 |
| `hedge_order` | 74,158 | 77,134 | 80,126 |
| `move_from_hedge` | 50,671 | 53,586 | 56,504 |
| `defund` | 86,447 | 89,424 | 92,410 |

At opt-level 3 the headers-only figures are 48,629 / 36,531 / 66,171 / 43,756 / 71,224.

**Profile set: `opt-level = "z"`.** It saves 93,096 bytes against opt-level 3, 0.648 SOL of rent
locked for as long as the program is deployed (22%), and the saving grows with the program (the full
program may be about twice this size [I]). It costs 5.2k to 15.2k CU per instruction. On mainnet the
CU budget of a hedge order is dominated by Phoenix (159k to 164k for the market order alone [E, our read-only mainnet
measurements of 1 to 2 Dec 2026]), so "z" moves `hedge_order` from about 190k to about 198k [I], far from the 1.4M transaction cap,
and every client sets an explicit limit anyway. Priority fees scale with CU, but at a tiny-funds
guarded deploy they are negligible next to 0.65 SOL. "s" sits in between (2.454 SOL, +2.6k to +7.1k CU against opt-level 3);
if CU ever binds, it is the first fallback. `lto = "fat"` stays in the profile but is inert (cargo
does not apply it to a `cdylib` + `lib` crate), which keeps the measured binary unchanged.

## Tests changed, and why

- `g0_local.rs::Setup::new` and `init_pool_refuses_accounts_that_are_not_phoenix` write the admin
  into the ProgramData as upgrade authority before `init_pool`: by decision, nobody else may call it.
- `g0_scenario`, step g: after the hedge closes, `move_from_hedge` returns all its collateral, and
  `defund` withdraws the trading account's whole collateral (trade + hedge). The receipt row
  "left in hedge account" is now 0 (was 994,650,000), pool end 9,983,950,000 (was 8,989,300,000).
  Decision of 2 Dec: the hedge collateral must come back. All earlier assertions are kept; one was
  added (the trading account's `last_deposit_slot` is unchanged by the transfer).
- `only_the_pool_admin_can_operate_the_phoenix_accounts`: `move_from_hedge` added to the
  admin-only list; the second `init_pool` is now also attempted by the upgrade authority itself (the
  outsider attempt is kept, but it now fails earlier, on the authority check).
- `tests/src/client.rs`: builders append the GTI and ATB lists as remaining accounts and pass
  `program` and `program_data` to `init_pool`; `World::direct_market_order` uses the world's lists.

## Decisions of 2 Dec: what turned out different

- "`cargo build-sbf` warns that the `lib` crate type next to `cdylib` prevents LTO": true, but no LTO
  build is a win. Without `lib`, fat LTO does not link and thin LTO is 55 KB larger; the tests also
  need `lib` to use the program's types. The size win comes from `opt-level`, not LTO.
- "compute units at z are not measured yet": measured above. The CU figures quoted in the decisions (24.9k,
  47.8k, 43.2k, 66k to 69k, 70.2k) are opt-level 3 figures of the first local run's binary; with the committed
  profile they are 31.8k, 62.7k, 50.6k, 74.8k to 77.7k, 86.5k.
- The decisions give 310,416 bytes at "z" for that binary; this task's binary is 324,984 at "z" (+14.6 KB
  for `move_from_hedge`, the authority check and the list handling).
- Nothing in those decisions proved impossible.

## Still unproven

- **Mainnet arenas.** Overflow arenas were forged on the fixture (empty arenas, `num_active_arenas`
  unchanged). The mainnet binary accepted them and refused incomplete or reordered lists, but a real
  arena added by Phoenix's admin, holding nodes, was not exercised. Phoenix's instruction for adding
  an arena is not in the SDK.
- **Real upgrade authority on mainnet.** The ProgramData layout was taken from LiteSVM's loader and
  read back by Anchor's decoder; a ProgramData written by a real `solana program deploy` was not read.
  If the program is ever deployed `--final`, no pool can be created afterwards. **Since 4 Dec:** the
  check read a real ProgramData on mainnet and accepted the upgrade authority's `init_pool`
  (`init-pool-2GZ5Ht31…`).
- **Compute units on mainnet state** and the recommended limits in the interface document: [I].
  **Since 4 Dec:** the receipts of the launch record mainnet's figures for one position
  (`docs/launch-facts.md`, section 3).
- **IDL consumers.** The IDL was built and checked against the Rust types; it was not loaded by
  `@coral-xyz/anchor` in TypeScript.
- Everything listed under "Still unproven" in `docs/g0-local.md` still is (mainnet gating, fixture
  state, withdrawal fee, queued withdrawals, deploy). **Since then:** mainnet gating and the deploy
  are settled (see the note at the top of that list); the others still stand.
