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
 * `liquidate` and `rebalance_hedge` are never put in one transaction: without a lookup table the
 * two together do not fit 1,232 bytes (measured in `keeper/test/liquidator-compose.test.ts`).
 * Every transaction is compiled and measured before it is simulated; one that does not fit is
 * refused with a typed reason.
 */

import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createTransactionMessage,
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
import { liquidateUnits, networkFeeLamports, rebalanceUnits } from "./plan.ts";

/** Solana's packet limit for a whole transaction, signatures included. */
export const MAX_TRANSACTION_BYTES = 1_232;
/** Agave's per-transaction account-lock limit (`docs/contracts/program-interface.md`). */
export const MAX_LOCKED_ACCOUNTS = 64;
export interface TransactionLimits {
  readonly maxBytes: number;
  readonly maxAccounts: number;
}

/** The limits a transaction without a lookup table must respect on Solana today. */
export const SOLANA_LIMITS: TransactionLimits = {
  maxBytes: MAX_TRANSACTION_BYTES,
  maxAccounts: MAX_LOCKED_ACCOUNTS,
};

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
  readonly accountCount: number;
  /** Base fee (one signature) and priority fee, lamports. */
  readonly feeLamports: bigint;
}

/** Bytes and distinct accounts of a compiled transaction (no lookup table: all accounts static). */
export function measure(transaction: Transaction): { sizeBytes: number; accountCount: number } {
  const message = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  return {
    sizeBytes: getTransactionEncoder().encode(transaction).length,
    accountCount: message.staticAccounts.length,
  };
}

/** Compile `plan` for `feePayer`; refuse with a typed reason when it does not fit. */
export function prepare(
  plan: InstructionPlan,
  feePayer: Address,
  lifetime: Lifetime,
  limits: TransactionLimits = SOLANA_LIMITS,
): Prepared {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
    (m) => appendTransactionMessageInstructions(plan.instructions, m),
  );
  const transaction = compileTransaction(message);
  const measured = measure(transaction);
  if (measured.accountCount > limits.maxAccounts) {
    throw new CompositionRefusal(
      "TOO_MANY_ACCOUNTS",
      `${plan.label}: ${String(measured.accountCount)} accounts, the limit is ${String(limits.maxAccounts)}`,
      measured,
    );
  }
  if (measured.sizeBytes > limits.maxBytes) {
    throw new CompositionRefusal(
      "TOO_LARGE",
      `${plan.label}: ${String(measured.sizeBytes)} bytes, the limit is ${String(limits.maxBytes)} without a lookup table`,
      measured,
    );
  }
  return {
    ...plan,
    feePayer,
    lifetime,
    transaction,
    ...measured,
    feeLamports: networkFeeLamports(
      Object.keys(transaction.signatures).length,
      plan.computeUnitLimit,
      plan.microLamportsPerUnit,
    ),
  };
}
