# G0, local half: receipt

G0 was the project's first check: that a program-derived address can own and fund a Phoenix trader
account. This page is its local half: the margin account and its Phoenix link, borrow and repay in
their first form, and the pinned Phoenix module. Run finished 2026-12-02 01:04 CET (00:04 UTC).

## Verdict

**G0 local: passed.** No fallback was needed.

A program of ours, written with Anchor 1.2.2 and compiled to SBF with `cargo build-sbf`, owns two Phoenix
trader accounts through PDAs and operates them by CPI. It was run on LiteSVM 0.16.0 against the five
Phoenix programs dumped from mainnet on 2026-12-01 (SHA-256 checked before every run). The scenario of
the check, steps a to g, passes with every step asserted, and so do the rejections it asks for.

What this does **not** establish is listed in "Still unproven" below. The two items that matter most:
Phoenix's onboarding of PDA authorities on the gated mainnet exchange was not touched, and the exchange
state under the mainnet binaries is the SDK's fixture, not mainnet state.

Labels: **[E]** executed in this run, **[R]** read on a source, **[I]** inferred.

## Rebuild and rerun

```bash
export PATH="$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
cd "$(git rev-parse --show-toplevel)"   # the repository root

scripts/fetch-mainnet-programs.sh --verify                    # offline: the five dumps match their pinned hashes
cargo build-sbf --manifest-path programs/vigil/Cargo.toml     # -> target/deploy/vigil.so
cargo test --workspace -- --nocapture                         # 34 tests; the "G0 |" lines are the tables below
```

`scripts/fetch-mainnet-programs.sh` without arguments re-dumps the five programs from mainnet
(read-only RPC) and installs them only if their hashes still match. It was run once in this session
with `--out` into a scratch directory, on 2026-12-01 at 23:44 UTC: all five mainnet programs still
hashed to the pinned values [E].

Order matters: the LiteSVM tests refuse to start if `target/deploy/vigil.so` is missing or older than
`programs/vigil/src` or `crates/phoenix-cpi/src`.

The program id `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY` is the public key of
`target/deploy/vigil-keypair.json`, which `cargo build-sbf` generated. It is a throwaway for this spike.
`cargo clean` deletes it, and the next build then generates a new keypair whose public key no longer
matches `declare_id!` (the tests still pass, because they load the program at `vigil::ID`, not from the
keypair). The secret key was never read or printed; only `solana-keygen pubkey` was used.
Since then the id stopped being a throwaway: the program was deployed at
`BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY` on mainnet on 4 Dec 2026 (`deploy-4fAngP3K…`,
`docs/launch-facts.md` section 2).

### Summary lines of the final run (own crates cleaned first)

`cargo clean -p phoenix-cpi -p vigil -p vigil-tests`, then the SBF artifacts of the two own crates and
`target/deploy/vigil.so` were removed by hand (the keypair was kept).

| Command | Summary line | Exit |
|---|---|---|
| `cargo fmt --all -- --check` | no output | 0 |
| `cargo build-sbf --manifest-path programs/vigil/Cargo.toml` | `Compiling phoenix-cpi v0.1.0`, `Compiling vigil v0.1.0`, `Finished release profile [optimized] target(s) in 2.04s` | 0 |
| `cargo test --workspace -- --nocapture`: `phoenix-cpi` `tests/pin_against_sdk.rs` | `test result: ok. 14 passed; 0 failed; 0 ignored` | 0 |
| same: `vigil` unit tests | `test result: ok. 8 passed; 0 failed; 0 ignored` | 0 |
| same: `vigil-tests` `fixture_guard.rs` | `test result: ok. 5 passed; 0 failed; 0 ignored` | 0 |
| same: `vigil-tests` `g0_local.rs` | `test result: ok. 5 passed; 0 failed; 0 ignored` | 0 |
| same: `vigil-tests` `probes.rs` | `test result: ok. 2 passed; 0 failed; 0 ignored` | 0 |
| `cargo clippy --workspace --all-targets` | 0 warnings | 0 |

Total: 34 passed, 0 failed, 0 ignored. The first SBF build of the session took 1 min 04 s wall time,
including the download of platform-tools.

Two checks that the suite can fail, both run once [E]:
- touching a program source without rebuilding makes every LiteSVM test panic with
  `target/deploy/vigil.so is older than programs/vigil/src: rebuild with ...`;
- removing the swap-protection check from `validate_trader_header` and rebuilding makes
  `link_phoenix_rejects_unsafe_trader_accounts` fail (`hedge: swap-protection bit cleared should fail but
  succeeded`) and the unit test `a_cleared_swap_protection_bit_is_rejected` fail. `g0_scenario` still
  passed under that mutation, because the trade account is also re-checked after the CPI. The check was
  restored and the suite re-run green.

## Scenario: step, result, compute units

`tests/g0_local.rs::g0_scenario`, one LiteSVM instance, market BTC of the fixture. CU is the figure the
runtime logs for the outermost invocation of the named program, with no compute-budget instruction.

| Step | What is sent | Signer | Result [E] | CU |
|---|---|---|---|---|
| setup | `vigil init_pool` | admin | ok; pool PDA owns a USDC account and a PhUSD transit account | 31,531 |
| setup | `vigil open_margin_account` | user | ok; trade authority PDA owns a PhUSD account | 30,164 |
| a | Phoenix `RegisterTrader` for the trade PDA, top level | registrar (neither authority) | ok; authority = PDA, `pref = 2` although 0 was passed, no delegate, flags `0x3e` | 13,052 |
| a | Phoenix `RegisterTrader` for the hedge PDA, top level | registrar | ok; same | 13,052 |
| b | `link_phoenix` with another user's trader account | user | rejected, `TraderAddressMismatch` (6009) | n/a |
| b | `link_phoenix`, trade account with a foreign authority field | user | rejected, `TraderAuthorityMismatch` (6011) | n/a |
| b | `link_phoenix`, trade account with the swap-protection bit cleared | user | rejected, `PositionAuthoritySwapEnabled` (6016) | n/a |
| b | `vigil link_phoenix` on the untouched accounts | user | ok; wallet is position authority of the trade account, hedge account has none | 24,889 |
| c | `vigil fund_trade(5,000 USDC)` | admin | ok; pool −5,000 USDC, trade collateral +5,000, transit accounts back to 0 | 47,778 |
| c | Phoenix `PlaceMarketOrder` bid 100 lots on the trade account, top level, no Vigil | user as delegate | ok; long 100 lots, filled in full | 41,434 |
| c | `vigil move_to_hedge` inside the fixture's deposit cooldown | admin | rejected by Phoenix, 37123 (fixture only, see defects) | n/a |
| d | Phoenix `WithdrawFunds` to the wallet's own PhUSD account | user | rejected, `IncorrectAuthority` | n/a |
| d | Phoenix `WithdrawFunds` to the authority's PhUSD account | user | rejected, `IncorrectAuthority` | n/a |
| d | Phoenix `TransferCollateral` to the wallet's own trader account | user | rejected, `IncorrectAuthority` | n/a |
| d | Phoenix `TransferCollateral` to a third party's trader account | user | rejected, `IncorrectAuthority` | n/a |
| d | Phoenix `TransferCollateral` to the hedge account | user | rejected, `IncorrectAuthority` | n/a |
| d | Phoenix `DelegateTrader` to an outsider | user | rejected, `IncorrectAuthority` | n/a |
| d | Phoenix `UpdateTraderPreferenceBits` opening position-authority swaps | user | rejected, `IncorrectAuthority` | n/a |
| e | `vigil move_to_hedge(1,000 USDC)` | admin | ok; trade −1,000, hedge +1,000 | 43,163 |
| e | `vigil hedge_order` ask 50 lots, limit 99,000 | admin | ok; hedge account short 50 lots, filled by CPI | 66,280 |
| e | Phoenix `PlaceMarketOrder` on the hedge account, top level | user | rejected, `IncorrectAuthority`; position and collateral unchanged | n/a |
| f | Phoenix `PlaceMarketOrder` reduce-only ask 100 lots on the trade account | user as delegate | ok; trade account flat | not recorded |
| f | `vigil revoke_delegate` | admin | ok; position authority = trade PDA | 17,532 |
| f | Phoenix `PlaceMarketOrder` on the trade account | user | rejected, `IncorrectAuthority` | n/a |
| f | `vigil link_phoenix` again | user | rejected, `AlreadyLinked` (6006) | n/a |
| g | `vigil hedge_order` bid 50 lots, reduce-only, limit 101,000 | admin | ok; hedge account flat | 69,141 |
| g | `vigil defund(3,989.30 USDC)` (all the trade account holds) | admin | ok; pool +3,989.30 USDC, trade collateral 0 | 70,249 |

The positive controls of step d are steps e, f and g: the same three Phoenix instructions (transfer,
delegate, withdraw) succeed on the same account when the authority PDA signs through Vigil.

Reconciliation at the end of step g, in USDC atoms [E]:

```
pool at start                         10,000,000,000
pool at end                            8,989,300,000
left in the hedge trader account         994,650,000
left in the trade trader account                   0
cost of the wallet's round trip           10,700,000   = 10.00 spread + 0.70 taker fees on 0.01 BTC
cost of the hedge round trip               5,350,000   =  5.00 spread + 0.35 taker fees on 0.005 BTC
Phoenix withdrawal fee                             0   (fixture)
sum of the five lines below "start"   10,000,000,000
```

Ember's vault holds exactly `funded − defunded` more USDC than before; the pool and margin-account
counters read `usdc_funded = 5,000,000,000`, `usdc_defunded = 3,989,300,000`. The 994.65 USDC in the
hedge account stay there: this first instruction set has no instruction that brings hedge collateral back (see open
questions).

Other tests in the same file [E]:
- `link_phoenix_rejects_unsafe_trader_accounts`: 23 rejections (unregistered accounts; a stranger's
  account in either slot; trade and hedge swapped; then for each of the two slots: not owned by Phoenix,
  wrong discriminant, wrong authority, `key` field not the address, subaccount index 1, flags `0x6`,
  `max_positions = 1`, swap bit cleared; hedge already delegated; trade delegated to a stranger; link
  signed by an outsider), then the same accounts link, then a second link is refused.
- `only_the_pool_admin_can_operate_the_phoenix_accounts`: the owner signing in the admin's place is
  refused on `fund_trade`, `move_to_hedge`, `hedge_order`, `revoke_delegate`, `defund` (`NotPoolAdmin`);
  substituted accounts are refused; zero amount and an order without a limit price are refused; a second
  `init_pool` for the same mint is refused.
- `defund_returns_exactly_what_phoenix_releases`: more than the collateral is refused by Phoenix
  (20484), a partial then a full defund reconcile, an empty account yields nothing.
- `init_pool_refuses_accounts_that_are_not_phoenix`: a vault that is not Phoenix's vault PDA, a vault
  of another mint, a perp asset map or withdraw queue not owned by Phoenix.

## Framework and artifact

| Item | Value |
|---|---|
| Framework | **Anchor 1.2.2** (`anchor-lang = "=1.2.2"`, `anchor-spl = "=1.2.2"` with features `solana-v3`, `token`, `token_2022`). No Pinocchio fallback |
| Build | `cargo build-sbf` directly; the `anchor` CLI is not installed and was not needed |
| `.so` | `target/deploy/vigil.so`, **395,456 bytes**, SHA-256 `685b75763cfd206519d8b6ccbc505bbffad9a5ab783cae061d36346637de88c8` |
| SBPF version | v3 (`e_flags = 0x3`, the default of cargo-build-sbf 4.5.0). The mainnet dumps of Eternal, Hawkeye, Flight and Flicker are also v3, Ember is v0 [E, ELF headers] |
| Build warnings | none from rustc; no stack-frame warning. cargo-build-sbf notes that `crate-type = ["cdylib", "lib"]` precludes LTO |
| Rent to deploy | about 2.755 SOL (2,753,577,840 lamports for program data + 1,141,440 for the program account) **[I]**, computed from the usual 6,960 lamports per byte, not queried |

Toolchain: rustc 1.100.0 (0ef1bc386 2026-11-09), cargo 1.100.0, cargo-build-sbf 4.5.0 with
platform-tools v1.57 (its rustc reports 1.95.0-dev, ae660768a 2026-08-17), solana-cli 4.4.2 (Agave),
LiteSVM 0.16.0, Phoenix SDK rise-public `930d600` (Rust v0.14.0) as a host-only git dependency.

Downloads made by this run: platform-tools v1.57 into `~/.cache/solana` (first use of
`cargo build-sbf` on this machine); crates from crates.io (`anchor-spl` 1.2.2 and its dependencies were
not yet cached); a git fetch of `rise-public` by cargo. No tool was installed.

No `rust-toolchain.toml` was written: the host toolchain is installed under the name `stable`, and
pinning `1.100.0` by number would make rustup download a second copy.

## What was built

- `crates/phoenix-cpi`: constants, discriminators, data encoders and `AccountMeta` builders for
  RegisterTrader, DelegateTrader, DepositFunds, WithdrawFunds, Ember deposit and withdraw,
  PlaceMarketOrder (IOC packet, ReduceOnly flag), CancelAll, TransferCollateral; the trader PDA; the
  trader header decoder. Runtime dependencies: `solana-pubkey` and `solana-instruction` only. The SDK is
  a dev-dependency used by 14 pin tests, each with a positive control.
- `programs/vigil`: PDAs `pool = ["pool", usdc_mint]`, `trade = ["trade", pool, owner]`,
  `hedge = ["hedge", pool, owner]`, plus `margin = ["margin", pool, owner]`,
  `["pool_usdc", pool]`, `["pool_phusd", pool]`, `["trade_phusd", margin]`. Eight instructions:
  `init_pool`, `open_margin_account`, `link_phoenix`, `fund_trade`, `move_to_hedge`, `hedge_order`,
  `revoke_delegate`, `defund`. `#[error_code]` errors, checked arithmetic, no `unwrap` or `expect`.
- `tests`: the LiteSVM world, the dump guard, two probes of Ember and Phoenix, the scenario.

### Token accounts: who must own what [E, `tests/probes.rs`]

The open question was whether the token accounts must belong to the authority PDA. Measured on the mainnet
binaries:

| Program | Rule | Error when broken |
|---|---|---|
| Ember | **both** token accounts (USDC and PhUSD) must be owned by Ember's signer | 6024 input, 6025 output "token account owner mismatch" |
| Phoenix `DepositFunds`, `WithdrawFunds` | the PhUSD token account must be owned by the trader authority | 269 `AccountTokenOwnerMismatch` |
| both | the accounts need **not** be associated token accounts | n/a (plain and seed-derived accounts accepted) |

So "pool USDC → Ember → Phoenix deposit" cannot be two CPIs. `fund_trade` is three:
Ember deposit signed by the pool PDA (pool USDC account → pool PhUSD transit account), SPL
`transfer_checked` to the trade authority's PhUSD account, Phoenix `DepositFunds` signed by the trade
authority PDA. `defund` is the mirror. Per user this costs one token account (PhUSD of the trade
authority); the hedge authority needs none, since it is funded by `TransferCollateral`. Both handlers
check that Ember converted one to one and that the transit accounts end at their starting balance.

## Decisions that changed during the build, and silences of the design

"The design" below is our own working design document for Vigil; "our notes" are our notes on Phoenix account control (read-only tests on mainnet, 1 Dec 2026). Neither is
in this repository; each item quotes what it needs.

1. **The design's funding steps and our notes** say PDA-owned accounts "work" and describe Pool USDC → Ember →
   `PhoenixDeposit`. They are silent on Ember's ownership rule. It forces the transit hop above [E].
2. **The design's link step, "`max_positions` in range"**: no range is given. Built: 32 to 128, the
   bounds of Phoenix's onboarding API as quoted in our notes [R]. To confirm or change.
3. **The design's link step, "capabilities active"**: which ones is not said. Built: market, risk-increase,
   deposit and withdraw (mask `0x3c`); the limit-order bit and the HOT bit are not required. An account
   with mainnet's not-activated flags `0x6` is refused [E, forged bytes].
4. **The design's accounts**: no seeds are given for `MarginAccount` or for any token account. Built as listed above.
5. **The design's link step** does not say whether `link_phoenix` can run twice. Built one-shot: after
   `revoke_delegate` the owner cannot delegate to itself again. The real re-delegation rule belongs to
   the health engine.
6. **The design's Phoenix path** gives no authorisation rule for the raw operations. Without a health engine, any caller of
   `fund_trade` could empty the pool, so all five PDA-signing instructions are restricted to the pool
   admin (the signer of `init_pool`). `init_pool` itself is first come, first served for a given USDC
   mint: on mainnet it must run in the deploy runbook before anyone else can call it. To decide.
7. **The design's risk "pre-registered accounts with hostile settings"**: confirmed and narrowed. Preference
   bits passed to `RegisterTrader` cannot clear the swap protection, Phoenix sets it regardless [E];
   what a stranger can still choose is `max_positions` and the sweep bit [R, SDK builder; not executed
   here].
8. **Our notes' instruction table, RegisterTrader row**: it lists `u32 pref_bits` as free. The SDK builder masks the caller's
   value down to bit 0 before encoding (asking for 3 encodes 1) [E, pin test]. `phoenix-cpi` encodes
   what it is given.
9. **Our notes' instruction table**: the table shows one global trader index and one active trader buffer account. The SDK
   takes a list for each (a header plus overflow arenas). Mainnet has one of each today [E]. Vigil's
   instructions hard-wire the two headers; if Phoenix adds an arena, every instruction that touches
   Phoenix needs extra accounts. `phoenix-cpi` already accepts lists; the program does not.
10. **Our notes, cooldown test**: the deposit cooldown is described for transfers to another authority. On
    the fixture it also blocks `WithdrawFunds` in the same window (37123) [E]. Mainnet's value is 0, so
    this only shapes the tests (they warp 151 slots). If Phoenix ever raises it, `sweep` and a hedge
    right after a borrow are blocked for that long [I].
11. **Our notes' instruction table**: the script that printed it derives its "usdc_mint" label from
    `EPjFWdd5AufqSSqeM2qrxzR8T5gQ1eUGJpQX7oJqkJN`, which is not the USDC mint. Only the label
    `AUTHORITY_PDA_usdc_ata` is affected, no layout.
12. **Our notes' instruction table**: the trader header's `key` field is not described. It equals the account's own address
    [E]; `link_phoenix` checks it.
13. **The design's defund step**: the $0.50 withdrawal fee. The fixture charges 0, so the case "less arrives than
    was requested" was not exercised. `defund` unwraps what actually arrives rather than the requested
    amount; whether Phoenix takes the fee from the payout or from the remaining collateral is unknown.
14. **The design's budget for G0** ("about $10 of USDC and 0.1 SOL"): the budget omits the program's deploy
    rent, about 2.755 SOL for this binary [I], recoverable on close.
15. **The design's list of risks**: "the SBF build is unproven" can be struck: it builds, and no
    Anchor CLI is needed. Without the CLI no IDL is produced, which the TypeScript client depends on.

## Still unproven

As written on 2 Dec. Since then [E]: two Phoenix trader accounts were registered on mainnet for
program-derived addresses in the night of 2 to 3 Dec (`g0-mainnet-trade-2wfNdnb2…`,
`g0-mainnet-hedge-2Qk29Yu6…`); `link_phoenix`, which checks their capability bits, accepted them on
4 Dec (`link-phoenix-EaQoxn6V…`); both then traded on the TSLA perp; and a later binary (713,016
bytes) was deployed on mainnet on 4 Dec (`docs/launch-facts.md`, sections 2 and 3).

- **Mainnet gating.** `send-register-ixs` for a PDA authority, and for a second authority with the
  same payer or user, was not called. Nothing here says Phoenix will activate our PDAs.
- **The fixture exchange is not gated.** A fresh registration shows flags `0x3e` here against `0x6` on
  mainnet [E here; our notes for mainnet]. The activation step between `RegisterTrader` and `link_phoenix`
  does not exist in this run; the capability check was exercised with forged bytes only.
- **The state is the SDK fixture.** Markets are BTC, ETH and SOL with a deterministic maker; there is
  no equity perp, no internal-pricing regime, no price band, no funding accrual over time, no
  withdrawal fee, and the withdraw throttle and queue were not reached. `defund` refuses a withdrawal
  that Phoenix queues instead of paying (`NothingWithdrawn`); that path was not triggered.
- **Compute units on mainnet state.** Phoenix's own cost is higher there (a delegated market order
  was 164k in our notes, 41k here). Vigil's overhead is about 10k to 30k CU per instruction, measured
  against the same Phoenix and Ember instructions sent directly [E here and in our notes]; part of it is the
  CPI charge on account sizes. Read on mainnet on 2026-12-01 (slot 476,359,8xx) [E]: the perp
  asset map (1,622,064 B), withdraw queue (213,136 B), global config (2,560 B) and NVDA orderbook
  (1,185,216 B) have the fixture's sizes; the global trader index is 28,704 B against 4,320, the active
  trader buffer 89,592 B against 6,168, the NVDA spline collection 10,800 B against 1,448. That adds
  roughly 0.5k CU per CPI **[I]**. A `hedge_order` on mainnet would then sit near 190k CU **[I]**,
  against the 200k default: clients must set a compute-unit limit.
- **Deployment.** The `.so` was loaded into LiteSVM only. No deploy, no rent query.
- **Layouts pinned but not executed here:** `CancelAll`, and the permission-account variants of
  `DepositFunds` and `TransferCollateral`. They match the SDK byte for byte; no Vigil instruction uses
  them yet.
- **Defensive errors never triggered:** `UnexpectedEmberAmount`, `NothingWithdrawn`,
  `TransitBalanceNotRestored`, `DelegationNotApplied`, `MathOverflow`. They guard against Ember or
  Phoenix behaving differently from today; nothing in LiteSVM can make them fire. `NotLinked` is
  unreachable in practice: before the link the recorded trader address is the default key, so the
  address constraint fails first (`MarginAccountMismatch`) [E].
- **No IDL, no audit, no review** by anyone but the author of this run.

## Open questions for the design

1. Is the admin restriction acceptable until the health engine exists, and who calls `init_pool` on
   mainnet (defect 6)? Since then: `borrow` and `rebalance_hedge` replaced the admin-only instructions
   (`docs/health.md`, `docs/hedge.md`),
   and on mainnet `init_pool` was sent by the launch wallet on 4 Dec (`init-pool-2GZ5Ht31…`).
2. `max_positions` range and required capabilities (defects 2 and 3).
3. Hedge collateral has no way back in this first instruction set. Proposal: `move_from_hedge`
   (`TransferCollateral` hedge → trade, signed by the hedge PDA), to become part of `sweep`.
4. Overflow arenas (defect 9): accept them as remaining accounts now, or wait until Phoenix adds one?
5. Repository layout. This run wrote no `.gitignore` and ran no git command. At 01:06 CET a `vigil/`
   directory appeared at the repository root, holding `.git`, `.gitignore` and `risk/` (moved from the
   root); it was not created by this run and was left untouched. Its `.gitignore` ignores `target/`
   (3.4 GB, and the place of `target/deploy/vigil-keypair.json`), `*-keypair.json` and
   `tests/fixtures/phoenix-mainnet/*.so`. If that file ends up governing this tree, a fresh clone has
   no dumps: run `scripts/fetch-mainnet-programs.sh` (network, read-only) before the tests, which
   otherwise stop with the path of the missing file and the name of the script.
