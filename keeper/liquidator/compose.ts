/**
 * The liquidator's transactions, composed from facts. Pure: no network, no clock, no key.
 *
 * ```text
 * liquidate transaction                      rebalance_hedge transaction (hedge first, trim)
 * SetComputeUnitLimit                         SetComputeUnitLimit
 * SetComputeUnitPrice (when asked)            SetComputeUnitPrice (when asked)
 * CreateIdempotent (collateral account,       rebalance_hedge
 *   only when it does not exist)
 * liquidate(repay)
 * the exit's instructions (none for `hold`)
 * ```
 *
 * `liquidate` and `rebalance_hedge` are never put in one transaction. Without a lookup table a
 * lone `rebalance_hedge` does not fit 1,232 bytes, nor does `liquidate` with 7 or 8 positions
 * (measured in `keeper/test/liquidator-compose.test.ts`); `prepare` then compresses the message
 * with the configured table. Every transaction is compiled and measured before it is simulated;
 * one that does not fit is refused with a typed reason.
 */

import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  compressTransactionMessageUsingAddressLookupTables,
  createTransactionMessage,
  isSolanaError,
  SOLANA_ERROR__TRANSACTION__TOO_MANY_ACCOUNT_ADDRESSES,
  getCompiledTransactionMessageDecoder,
  getTransactionEncoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Blockhash, Instruction, Transaction } from "@solana/kit";
import {
  HAWKEYE_PROGRAM_ID,
  PHOENIX_GLOBAL_CONFIG,
  liquidateInstruction,
  rebalanceHedgeInstruction,
  setComputeUnitLimit,
} from "@vigil/client";
import type { CashPathAccounts, TraderLists } from "@vigil/client";

import { CompositionRefusal } from "./errors.ts";
import type { TableUse } from "./errors.ts";
import { NO_TABLE } from "./lookup.ts";
import type { TableStatus } from "./lookup.ts";
import { liquidateUnits, networkFeeLamports, rebalanceUnits } from "./plan.ts";

/** Solana's packet limit for a whole transaction, signatures included. */
export const MAX_TRANSACTION_BYTES = 1_232;
/** Agave's per-transaction account-lock limit (`docs/contracts/program-interface.md`). */
export const MAX_LOCKED_ACCOUNTS = 64;
/** `CreateIdempotent` on the collateral account, as `tools/vigil-cli` budgets it. */
export const CREATE_ACCOUNT_UNITS = 40_000;

const COMPUTE_BUDGET_PROGRAM = address("ComputeBudget111111111111111111111111111111");
const ASSOCIATED_TOKEN_PROGRAM = address("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
const SYSTEM_PROGRAM = address("11111111111111111111111111111111");

export interface Lifetime {
  readonly blockhash: Blockhash;
  readonly lastValidBlockHeight: bigint;
}

/** A lifetime for simulations only: the RPC replaces the blockhash (`replaceRecentBlockhash`). */
export const SIMULATION_LIFETIME: Lifetime = {
  blockhash: "11111111111111111111111111111111" as Blockhash,
  lastValidBlockHeight: 0n,
};

/** `SetComputeUnitPrice(microLamports)`: compute budget instruction 3, u64 little-endian. */
export function setComputeUnitPrice(microLamports: bigint): Instruction {
  const data = new Uint8Array(9);
  data[0] = 3;
  new DataView(data.buffer).setBigUint64(1, microLamports, true);
  return { programAddress: COMPUTE_BUDGET_PROGRAM, data };
}

/** The associated token program's `CreateIdempotent` (instruction 1): a no-op when it exists. */
export function createAssociatedTokenAccountIdempotent(accounts: {
  readonly payer: Address;
  readonly account: Address;
  readonly owner: Address;
  readonly mint: Address;
  readonly tokenProgram: Address;
}): Instruction {
  return {
    programAddress: ASSOCIATED_TOKEN_PROGRAM,
    accounts: [
      { address: accounts.payer, role: AccountRole.WRITABLE_SIGNER },
      { address: accounts.account, role: AccountRole.WRITABLE },
      { address: accounts.owner, role: AccountRole.READONLY },
      { address: accounts.mint, role: AccountRole.READONLY },
      { address: SYSTEM_PROGRAM, role: AccountRole.READONLY },
      { address: accounts.tokenProgram, role: AccountRole.READONLY },
    ],
    data: Uint8Array.of(1),
  };
}

export interface PositionPair {
  readonly asset: Address;
  readonly mint: Address;
}

/** Everything a `liquidate` transaction names. */
export interface LiquidateInputs {
  readonly liquidator: Address;
  readonly pool: Address;
  readonly usdcMint: Address;
  readonly usdcVault: Address;
  readonly perpAssetMap: Address;
  readonly calendar: Address;
  readonly marginAccount: Address;
  readonly hedgeTrader: Address;
  /** The position the liquidator takes. */
  readonly exit: {
    readonly asset: Address;
    readonly mint: Address;
    readonly tokenProgram: Address;
    readonly escrow: Address;
  };
  readonly liquidatorCollateral: Address;
  readonly liquidatorUsdc: Address;
  /** Prefix the idempotent creation of `liquidatorCollateral` (it does not exist yet). */
  readonly createCollateralAccount: boolean;
  /** One pair per position of the account, slot order. */
  readonly positions: readonly PositionPair[];
  readonly lists: TraderLists;
  readonly repay: bigint;
  readonly microLamportsPerUnit: bigint;
  /** Instructions of the exit adapter, after `liquidate` (none for `hold`). */
  readonly exitInstructions: readonly Instruction[];
}

/** An instruction list ready to compile, with the index of the instruction the bot reads. */
export interface InstructionPlan {
  readonly label: "liquidate" | "rebalance_hedge";
  readonly instructions: readonly Instruction[];
  readonly mainIndex: number;
  readonly computeUnitLimit: number;
  readonly microLamportsPerUnit: bigint;
}

function budget(units: number, microLamports: bigint): Instruction[] {
  return microLamports > 0n
    ? [setComputeUnitLimit(units), setComputeUnitPrice(microLamports)]
    : [setComputeUnitLimit(units)];
}

export function liquidatePlan(inputs: LiquidateInputs): InstructionPlan {
  if (inputs.repay <= 0n) {
    throw new CompositionRefusal("REPAY_ZERO", "liquidate needs a repayment above zero", {
      sizeBytes: 0,
      accountCount: 0,
    });
  }
  const units =
    liquidateUnits(inputs.positions.length) +
    (inputs.createCollateralAccount ? CREATE_ACCOUNT_UNITS : 0);
  const head = budget(units, inputs.microLamportsPerUnit);
  if (inputs.createCollateralAccount) {
    head.push(
      createAssociatedTokenAccountIdempotent({
        payer: inputs.liquidator,
        account: inputs.liquidatorCollateral,
        owner: inputs.liquidator,
        mint: inputs.exit.mint,
        tokenProgram: inputs.exit.tokenProgram,
      }),
    );
  }
  const liquidate = liquidateInstruction(
    {
      liquidator: inputs.liquidator,
      pool: inputs.pool,
      marginAccount: inputs.marginAccount,
      asset: inputs.exit.asset,
      mint: inputs.exit.mint,
      escrow: inputs.exit.escrow,
      collateralTokenProgram: inputs.exit.tokenProgram,
      liquidatorCollateral: inputs.liquidatorCollateral,
      liquidatorUsdc: inputs.liquidatorUsdc,
      usdcMint: inputs.usdcMint,
      usdcVault: inputs.usdcVault,
      perpAssetMap: inputs.perpAssetMap,
      phoenixGlobalConfig: PHOENIX_GLOBAL_CONFIG,
      calendar: inputs.calendar,
      hedgeTrader: inputs.hedgeTrader,
      hawkeyeProgram: HAWKEYE_PROGRAM_ID,
    },
    inputs.repay,
    inputs.positions,
    inputs.lists,
  );
  return {
    label: "liquidate",
    instructions: [...head, liquidate, ...inputs.exitInstructions],
    mainIndex: head.length,
    computeUnitLimit: units,
    microLamportsPerUnit: inputs.microLamportsPerUnit,
  };
}

/** Everything a `rebalance_hedge` transaction names (the caller is the liquidator). */
export interface RebalanceInputs {
  readonly caller: Address;
  readonly callerUsdc: Address;
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly asset: Address;
  readonly mint: Address;
  readonly hedgeAuthority: Address;
  readonly hedgeTrader: Address;
  readonly hedgePhusd: Address;
  readonly orderbook: Address;
  readonly splineCollection: Address;
  readonly cash: CashPathAccounts;
  readonly calendar: Address;
  /** One pair per non-empty position at the time of the call, slot order. */
  readonly positions: readonly PositionPair[];
  readonly lists: TraderLists;
  readonly microLamportsPerUnit: bigint;
}

export function rebalancePlan(inputs: RebalanceInputs): InstructionPlan {
  const units = rebalanceUnits(inputs.positions.length);
  const head = budget(units, inputs.microLamportsPerUnit);
  const rebalance = rebalanceHedgeInstruction(
    {
      caller: inputs.caller,
      pool: inputs.pool,
      marginAccount: inputs.marginAccount,
      asset: inputs.asset,
      mint: inputs.mint,
      hedgeAuthority: inputs.hedgeAuthority,
      hedgeTrader: inputs.hedgeTrader,
      hedgePhusd: inputs.hedgePhusd,
      orderbook: inputs.orderbook,
      splineCollection: inputs.splineCollection,
      callerUsdc: inputs.callerUsdc,
      cash: inputs.cash,
      calendar: inputs.calendar,
      hawkeyeProgram: HAWKEYE_PROGRAM_ID,
    },
    inputs.positions,
    inputs.lists,
  );
  return {
    label: "rebalance_hedge",
    instructions: [...head, rebalance],
    mainIndex: head.length,
    computeUnitLimit: units,
    microLamportsPerUnit: inputs.microLamportsPerUnit,
  };
}

/** A compiled, measured, unsigned transaction. */
export interface Prepared extends InstructionPlan {
  readonly feePayer: Address;
  readonly lifetime: Lifetime;
  readonly transaction: Transaction;
  readonly sizeBytes: number;
  /** Accounts the transaction locks: static keys plus looked-up ones. */
  readonly accountCount: number;
  readonly lookedUpAccounts: number;
  /** The table the message was compressed with; null when it fit without one. */
  readonly lookupTable: Address | null;
  /** Size of the same message without a table. */
  readonly sizeWithoutTable: number;
  /** Base fee (one signature) and priority fee, lamports. */
  readonly feeLamports: bigint;
}

export interface Measured {
  readonly sizeBytes: number;
  readonly accountCount: number;
  readonly lookedUpAccounts: number;
}

/** Bytes of the wire transaction (signatures included) and the accounts it locks. */
export function measure(transaction: Transaction): Measured {
  const message = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  const lookups = "addressTableLookups" in message ? (message.addressTableLookups ?? []) : [];
  const lookedUpAccounts = lookups.reduce(
    (sum, lookup) => sum + lookup.writableIndexes.length + lookup.readonlyIndexes.length,
    0,
  );
  return {
    sizeBytes: getTransactionEncoder().encode(transaction).length,
    accountCount: message.staticAccounts.length + lookedUpAccounts,
    lookedUpAccounts,
  };
}

const fits = (measured: Measured): boolean =>
  measured.sizeBytes <= MAX_TRANSACTION_BYTES && measured.accountCount <= MAX_LOCKED_ACCOUNTS;

function refuse(label: string, measured: Measured, why: string, table: TableUse): never {
  if (measured.accountCount > MAX_LOCKED_ACCOUNTS) {
    throw new CompositionRefusal(
      "TOO_MANY_ACCOUNTS",
      `${label}: ${String(measured.accountCount)} accounts, the limit is ${String(MAX_LOCKED_ACCOUNTS)}${why}`,
      measured,
      table,
    );
  }
  throw new CompositionRefusal(
    "TOO_LARGE",
    `${label}: ${String(measured.sizeBytes)} bytes, the limit is ${String(MAX_TRANSACTION_BYTES)}${why}`,
    measured,
    table,
  );
}

/**
 * Compile `plan` for `feePayer`. The message without a table is built first: when it fits
 * 1,232 bytes and 64 accounts it is used as it is. Otherwise a table is required: the message is
 * compressed with it (kit moves every non-signer account the table holds) and measured again.
 * A transaction that still does not fit, or that needs a table none is configured for, is refused
 * with a typed reason that says which.
 */
export function prepare(
  plan: InstructionPlan,
  feePayer: Address,
  lifetime: Lifetime,
  table: TableStatus = NO_TABLE,
): Prepared {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
    (m) => appendTransactionMessageInstructions(plan.instructions, m),
  );
  let plain: Transaction;
  try {
    plain = compileTransaction(message);
  } catch (error: unknown) {
    if (isSolanaError(error, SOLANA_ERROR__TRANSACTION__TOO_MANY_ACCOUNT_ADDRESSES)) {
      // Kit refuses to compile past the lock limit; a table would not help (it shrinks bytes).
      const count = error.context.actualCount;
      throw new CompositionRefusal(
        "TOO_MANY_ACCOUNTS",
        `${plan.label}: ${String(count)} accounts, the limit is ${String(MAX_LOCKED_ACCOUNTS)}; a lookup table shrinks bytes, not account locks`,
        { sizeBytes: 0, accountCount: count },
        table.kind === "ready" ? "not_covering" : table.kind,
      );
    }
    throw error;
  }
  const plainMeasured = measure(plain);
  const fee = (transaction: Transaction): bigint =>
    networkFeeLamports(
      Object.keys(transaction.signatures).length,
      plan.computeUnitLimit,
      plan.microLamportsPerUnit,
    );
  if (fits(plainMeasured)) {
    return {
      ...plan,
      feePayer,
      lifetime,
      transaction: plain,
      ...plainMeasured,
      lookupTable: null,
      sizeWithoutTable: plainMeasured.sizeBytes,
      feeLamports: fee(plain),
    };
  }
  if (table.kind === "none") {
    refuse(
      plan.label,
      plainMeasured,
      " without a lookup table, and none is configured (LIQUIDATOR_LOOKUP_TABLE)",
      "none",
    );
  }
  if (table.kind === "refused") {
    refuse(
      plan.label,
      plainMeasured,
      ` without a lookup table, and the table ${table.address} is not usable: ${table.reason}`,
      "refused",
    );
  }
  const compressed = compressTransactionMessageUsingAddressLookupTables(message, {
    [table.table.address]: [...table.table.addresses],
  });
  const transaction = compileTransaction(compressed);
  const measured = measure(transaction);
  if (!fits(measured)) {
    const looked = `${String(measured.lookedUpAccounts)} of ${String(measured.accountCount)} accounts looked up`;
    refuse(
      plan.label,
      measured,
      measured.accountCount > MAX_LOCKED_ACCOUNTS
        ? ` with the lookup table ${table.table.address} (${looked}): a table shrinks bytes, not account locks`
        : ` with the lookup table ${table.table.address} (${looked}): the table does not cover enough of this transaction's accounts`,
      "not_covering",
    );
  }
  return {
    ...plan,
    feePayer,
    lifetime,
    transaction,
    ...measured,
    lookupTable: measured.lookedUpAccounts > 0 ? table.table.address : null,
    sizeWithoutTable: plainMeasured.sizeBytes,
    feeLamports: fee(transaction),
  };
}
