# Receipts

One JSON file per transaction sent to a real cluster, committed with the change it records.
`docs/launch-facts.md` lists the 34 files in order with what each shows. The writers:

- `scripts/g0-mainnet` (G0, the project's first check, that a program-derived address can own and
  fund a Phoenix trader account: registering the two Phoenix trader accounts):
  `g0-mainnet-<trade|hedge>-<first 16 characters of the signature>.json`, schema
  `vigil.g0-mainnet.register-receipt/1`, described in `scripts/g0-mainnet/RUNBOOK.md` section 9 and
  `scripts/g0-mainnet/src/receipt.ts`.
- `vigil`, the operator tool (`tools/vigil-cli`): `<command>-<first 16 characters of the
  signature>.json`, schema `vigil.operator-receipt/1`, described below.

- the deploy itself, sent with `solana program deploy`: `deploy-<first 16 characters of the signature>.json`,
  schema `vigil.deploy-receipt/1`, written from read-only calls after the fact: the program and ProgramData
  accounts, the upgrade authority, the SHA-256 of the on-chain bytes against the local binary, the deploy
  transaction, the buffer's history and the wallet's lamports before and after.
- `scripts/mainnet/swap.mjs` (a Jupiter swap that funds the launch): `swap-<first 16 characters>.json`, schema
  `vigil.swap-receipt/1`: `asked` (`from`, `to`, `amount`, `slippageBps`), `quote` as Jupiter returned it,
  `transaction` (`signature`, `slot`, `wireBytes`), `balancesBefore` and `balancesAfter` (lamports, USDC, the
  stock token), `unproven`.
- `scripts/g0-mainnet/src/unwind/lut-flow.ts` (the address lookup table): `lookup-table-<first 16
  characters>.json`, schema `vigil.lookup-table-receipt/1`, for the creation (`table`, `addresses`,
  `lamportsInTable`, the two `transactions`), then `lookup-table-<deactivate|close>-<first 16 characters>.json`,
  schema `vigil.lookup-table-release-receipt/1` (`action`, `tableLamportsBefore`, `transaction`,
  `deactivationSlotAfter`, null once the table is closed).
- `scripts/g0-mainnet/src/unwind/unwind-flow.ts` (sell to repay, `unwind_collateral` around a Jupiter swap):
  `unwind-<first 16 characters>.json`, schema `vigil.unwind-receipt/1`: `mint`, `amount` (raw units leaving the
  escrow), `debtBefore`, `guaranteedMinimum` and `repayRequested` (USDC atoms), `fullExit`, `lookupTables`,
  `accounts` (`locked`, `sizeBytes`), `quote` as Jupiter returned it (the `routePlan` names the pool that was
  signed for), `transaction`, `simulationBeforeSigning.unitsConsumed`, `after` (`positions`, `debtShares`,
  `ownerUsdc`).
- `keeper/liquidator` (the liquidator bot): `liquidate-bot-<first 16 characters>.json`, schema
  `vigil.liquidator-receipt/1`, described in `docs/liquidator.md`.

A receipt is written only after the transaction is confirmed, and never overwrites a file. It holds
public chain data only: **no key, no keypair path, no RPC URL** (a URL can carry an API key). If the
file cannot be written, the tool prints the JSON instead; save it here by hand under the name it
would have used.

## `vigil.operator-receipt/1`

| Field | Type | Meaning |
|---|---|---|
| `schema` | string | `vigil.operator-receipt/1` |
| `writtenAt` | string | UTC ISO 8601, when the receipt was written |
| `cluster` | string | `mainnet-beta` (or `localnet`) as configured |
| `genesisHash` | string | the endpoint's genesis hash, checked against the configured cluster before simulating |
| `programId` | string | the Vigil program id (`declare_id!`) |
| `programSha256` | string | SHA-256 of the deployed binary, trailing zero bytes removed, checked equal to `VIGIL_PROGRAM_SHA256` before simulating |
| `command` | string | the tool's command (`init-pool`, `lend`, `rebalance-hedge`, `sweep`, ...) |
| `arguments` | object | the command's arguments as the tool understood them; amounts in atoms (USDC atoms, raw token units) as strings |
| `signer` | string | the only signer and fee payer |
| `outcome` | string | `success`, or `failed` when the transaction landed with an error (the tool then also exits 1) |
| `transaction.signature` | string | base58 |
| `transaction.slot` | number | slot of the confirmed transaction |
| `transaction.error` | string or null | the transaction error, null on success |
| `transaction.computeUnitsConsumed` | number or null | from the confirmed transaction's metadata |
| `transaction.computeUnitLimit` | number | the `SetComputeUnitLimit` the tool set (the interface document's recommended limit) |
| `transaction.version` | string | `legacy`, or `v0` when the legacy transaction was above the 1,232-byte packet limit and went through the lookup table (since 2026-12-03) |
| `transaction.wireBytes` | number | the transaction's size on the wire, at most 1,232 |
| `transaction.wireLimit` | number | 1,232, Solana's packet limit |
| `transaction.accounts` | number | every account the transaction locks, static and looked up |
| `transaction.lookupTable` | object or null | null for a legacy transaction; for v0: `address` (`VIGIL_LOOKUP_TABLE`), `staticAccounts`, `lookedUpAccounts`, `legacyWireBytes` (the legacy size that made the table necessary) |
| `transaction.feeLamports` | string or null | fee paid |
| `transaction.instructions` | array | every instruction as sent, the compute budget first: `program`, `name` (Vigil's from the IDL), `accounts` (`pubkey`, `label`, `writable`, `signer`), `dataHex` |
| `transaction.events` | array | every `Program data:` line: `name` (from the IDL's event discriminators, `unknown` otherwise) and `data` (base64, Anchor event = 8-byte discriminator then Borsh fields) |
| `simulationBeforeSigning` | object | `slot`, `unitsConsumed`, `balanceChanges` (`label`, `account`, `unit`, `before`, `after`, `delta`: the signer's SOL, the signer's and the pool's USDC, the token accounts the command moves) |
| `balancesAfter` | array | the same accounts re-read after confirmation (`label`, `account`, `after`) |
| `state.before`, `state.after` | object | the accounts the command changes, read before simulating and after confirmation, keyed by label: `{ "account": <address>, "state": <summary or null if absent> }` |

State summaries (large integers as strings):

| Kind | Fields |
|---|---|
| pool | `admin`, `pendingAdmin`, `guarded`, `depositsPaused`, `borrowingPaused`, `riskParamsVersion`, `riskParamsHash`, `usdcFunded`, `usdcDefunded`, `lending` (rate curve, reserve factor, the three caps, ceiling, sweep slippage), `ledger` (`cash`, `totalShares`, `totalDebtShares`, `borrowIndex`, `reserveScaled`, `lastAccrualTs`) |
| margin account | `owner`, `linked`, `layoutVersion`, `positions` (`slot`, `mint`, `amount`, `hedgeFloorBps`), `debtShares`, `recovery`, `usdcFunded`, `usdcDefunded` |
| asset | `mint`, `tokenProgram`, `decimals`, `perp`, `status`, `capRaw`, `totalEscrowedRaw`, `paramsVersion`, two weight cells, `hedge`, `guards`, `lastMultiplier`, `corporateActionUntil` |
| lender position | `owner`, `shares` |
| allowlist entry | `exists`, `lamports` |
| calendar | `firstDay`, `lastDay`, `closures`, `earlyCloses`, `revision` |
| token account | `amount` |
| Phoenix trader account | `authority`, `positionAuthority`, `quoteLotCollateral`, `capabilityFlags`, `lastDepositSlot`, `hot`, `perpEntries` (`entries`, `open`) |

## Checking a receipt against the chain

The receipt is a record, not a proof: check it independently of the run that wrote it.

```bash
cargo run -p vigil-cli -- status
```

compares the pool and the signer's accounts with `state.after`. The signature opens in any block
explorer; its instructions, signer and events must be the receipt's.

Three folders hold the receipts of the sessions after the exit, when a browser wallet signed through
the app; they are not among the 34, and each has its own README:

- `app-session-20261207/`: four receipts, a lend and a redeem of 1 USDC, framed by an allow and a revoke;
- `app-session-20261207-full-flow/`: twelve receipts, a lend, a deposit, a borrow, a buy and a
  reduce-only sell on the Phoenix perp, a repay, a withdrawal from the trading account and a redeem
  signed from the browser wallet, and four operator-tool transactions around them (allow, the last
  trading cash, the collateral, revoke);
- `app-session-20261208/`: eleven receipts of the morning of 8 Dec, on the rebuilt Borrow page: a
  lend, a deposit, a borrow, a buy and a reduce-only sell on the Phoenix perp, a repay from the
  trading account, a repay from the wallet and a redeem signed from the browser wallet, and three
  operator-tool transactions around them (allow, the collateral, revoke).
